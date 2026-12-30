#include <pthread.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vulkan.h>
#include <libavutil/log.h>

#include "chain.h"

#define SKWD_H264_SPS_LIMIT 32
#define SKWD_H264_REFERENCE_LIMIT 32
#define SKWD_H264_FRAME_BITS_BASE 4
#define SKWD_TABLE_START 8

typedef enum {
    SKWD_WARN_SPS = 1,
    SKWD_WARN_MAPPING = 2,
    SKWD_WARN_LAYOUT = 4,
    SKWD_WARN_INSTALL = 8,
} SkwdWarning;

typedef struct {
    uint64_t handle;
    uint8_t frame_bits[SKWD_H264_SPS_LIMIT];
} SkwdParameters;

typedef struct {
    uint64_t handle;
    uint64_t parameters;
} SkwdBinding;

typedef struct {
    uint64_t handle;
    VkDeviceSize size;
    VkDeviceMemory memory;
    VkDeviceSize offset;
    int cleared;
} SkwdBufferMemory;

typedef struct {
    uint64_t handle;
    VkDevice device;
    uint8_t *host;
    VkDeviceSize offset;
    VkDeviceSize size;
} SkwdMapping;

typedef struct {
    uint64_t handle;
    VkBuffer buffer;
    VkDeviceSize offset;
    VkDeviceSize range;
} SkwdClear;

typedef struct {
    StdVideoDecodeH264PictureInfo *picture;
    uint16_t frame_num;
    uint32_t count;
    StdVideoDecodeH264ReferenceInfo *references[SKWD_H264_REFERENCE_LIMIT + 1];
    uint16_t frame_nums[SKWD_H264_REFERENCE_LIMIT + 1];
} SkwdShift;

typedef struct {
    void *entries;
    size_t count;
    size_t capacity;
    size_t size;
} SkwdTable;

typedef struct {
    PFN_vkGetDeviceProcAddr device_proc;
    PFN_vkCreateVideoSessionParametersKHR create_parameters;
    PFN_vkUpdateVideoSessionParametersKHR update_parameters;
    PFN_vkDestroyVideoSessionParametersKHR destroy_parameters;
    PFN_vkCmdBeginVideoCodingKHR begin_coding;
    PFN_vkCmdEndVideoCodingKHR end_coding;
    PFN_vkCmdDecodeVideoKHR decode;
    PFN_vkBeginCommandBuffer begin_commands;
    PFN_vkCreateBuffer create_buffer;
    PFN_vkBindBufferMemory bind_buffer;
    PFN_vkDestroyBuffer destroy_buffer;
    PFN_vkMapMemory map_memory;
    PFN_vkUnmapMemory unmap_memory;
    PFN_vkFreeMemory free_memory;
    PFN_vkFlushMappedMemoryRanges flush;
} SkwdVulkan;

static struct {
    pthread_mutex_t lock;
    PFN_vkGetInstanceProcAddr instance_proc;
    SkwdVulkan vulkan;
    VkDeviceSize atom;
    unsigned warned;
    SkwdTable parameters;
    SkwdTable bindings;
    SkwdTable buffers;
    SkwdTable mappings;
    SkwdTable clears;
} skwd_guard = {
    .lock = PTHREAD_MUTEX_INITIALIZER,
    .parameters = { .size = sizeof(SkwdParameters) },
    .bindings = { .size = sizeof(SkwdBinding) },
    .buffers = { .size = sizeof(SkwdBufferMemory) },
    .mappings = { .size = sizeof(SkwdMapping) },
    .clears = { .size = sizeof(SkwdClear) },
};

uint32_t skwd_h264_frame_num(uint32_t frame_num, uint32_t current, uint32_t frame_bits) {
    uint32_t mask = (1u << frame_bits) - 1;
    return (frame_num + mask - current) & mask;
}

static void *table_find(SkwdTable *table, uint64_t handle) {
    for (size_t idx = 0; idx < table->count; ++idx) {
        uint64_t *entry = (uint64_t *)((uint8_t *)table->entries + idx * table->size);
        if (*entry == handle) {
            return entry;
        }
    }
    return NULL;
}

static void *table_put(SkwdTable *table, uint64_t handle) {
    uint64_t *entry = table_find(table, handle);
    if (entry) {
        return entry;
    }
    if (table->count == table->capacity) {
        size_t capacity = table->capacity ? table->capacity * 2 : SKWD_TABLE_START;
        void *grown = realloc(table->entries, capacity * table->size);
        if (!grown) {
            return NULL;
        }
        table->entries = grown;
        table->capacity = capacity;
    }
    entry = (uint64_t *)((uint8_t *)table->entries + table->count++ * table->size);
    memset(entry, 0, table->size);
    *entry = handle;
    return entry;
}

static void table_drop(SkwdTable *table, uint64_t handle) {
    uint8_t *entry = table_find(table, handle);
    if (!entry) {
        return;
    }
    memmove(entry, (uint8_t *)table->entries + --table->count * table->size, table->size);
    if (!table->count) {
        free(table->entries);
        table->entries = NULL;
        table->capacity = 0;
    }
}

static void warn_once(SkwdWarning warning, const char *message) {
    if (skwd_guard.warned & warning) {
        return;
    }
    skwd_guard.warned |= warning;
    av_log(NULL, AV_LOG_WARNING, "skwd: NVIDIA H.264 decode left unchanged: %s\n", message);
}

static void add_sps(uint8_t *frame_bits, const VkVideoDecodeH264SessionParametersAddInfoKHR *added) {
    for (uint32_t idx = 0; added && idx < added->stdSPSCount; ++idx) {
        const StdVideoH264SequenceParameterSet *sps = &added->pStdSPSs[idx];
        if (sps->seq_parameter_set_id < SKWD_H264_SPS_LIMIT) {
            frame_bits[sps->seq_parameter_set_id] =
                sps->log2_max_frame_num_minus4 + SKWD_H264_FRAME_BITS_BASE;
        }
    }
}

static uint32_t frame_bits_for(VkCommandBuffer command, const VkVideoDecodeInfoKHR *info,
                               uint8_t sps_id) {
#ifdef VK_KHR_video_maintenance2
    const VkVideoDecodeH264InlineSessionParametersInfoKHR *inline_sps = skwd_chain_find(
        info->pNext, VK_STRUCTURE_TYPE_VIDEO_DECODE_H264_INLINE_SESSION_PARAMETERS_INFO_KHR);
    if (inline_sps && inline_sps->pStdSPS) {
        return inline_sps->pStdSPS->log2_max_frame_num_minus4 + SKWD_H264_FRAME_BITS_BASE;
    }
#else
    (void)info;
#endif
    const SkwdBinding *binding =
        table_find(&skwd_guard.bindings, (uint64_t)(uintptr_t)command);
    const SkwdParameters *parameters =
        binding ? table_find(&skwd_guard.parameters, binding->parameters) : NULL;
    return parameters && sps_id < SKWD_H264_SPS_LIMIT ? parameters->frame_bits[sps_id] : 0;
}

static uint8_t *host_bytes(VkBuffer buffer, VkDeviceSize offset, VkDeviceSize length,
                           const SkwdMapping **mapped, VkDeviceSize *at) {
    const SkwdBufferMemory *bound = table_find(&skwd_guard.buffers, (uint64_t)buffer);
    const SkwdMapping *mapping = bound ? table_find(&skwd_guard.mappings, (uint64_t)bound->memory) : NULL;
    VkDeviceSize start = bound ? bound->offset + offset : 0;
    if (!mapping || start < mapping->offset || mapping->offset % skwd_guard.atom ||
        (mapping->size != VK_WHOLE_SIZE && start - mapping->offset + length > mapping->size)) {
        warn_once(SKWD_WARN_MAPPING, "no host mapping for the bitstream buffer");
        return NULL;
    }
    *mapped = mapping;
    *at = start;
    return mapping->host + (start - mapping->offset);
}

static void zero_host(const SkwdMapping *mapping, uint8_t *bytes, VkDeviceSize at, VkDeviceSize length) {
    memset(bytes, 0, length);
    VkMappedMemoryRange flushed = {
        .sType = VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
        .memory = (VkDeviceMemory)(uintptr_t)mapping->handle,
        .offset = at - at % skwd_guard.atom,
        .size = VK_WHOLE_SIZE,
    };
    skwd_guard.vulkan.flush(mapping->device, 1, &flushed);
}

static void clear_new_buffers(VkDeviceMemory memory) {
    for (size_t idx = 0; idx < skwd_guard.buffers.count; ++idx) {
        SkwdBufferMemory *buffer = (SkwdBufferMemory *)skwd_guard.buffers.entries + idx;
        const SkwdMapping *mapping;
        VkDeviceSize at;
        uint8_t *bytes = !buffer->cleared && buffer->memory == memory
                             ? host_bytes((VkBuffer)(uintptr_t)buffer->handle, 0, buffer->size, &mapping, &at)
                             : NULL;
        if (bytes) {
            zero_host(mapping, bytes, at, buffer->size);
            buffer->cleared = 1;
        }
    }
}

static void remember_bitstream(VkCommandBuffer command, const VkVideoDecodeInfoKHR *info) {
    SkwdClear *clear = table_put(&skwd_guard.clears, (uint64_t)(uintptr_t)command);
    if (clear) {
        clear->buffer = info->srcBuffer;
        clear->offset = info->srcBufferOffset;
        clear->range = info->srcBufferRange;
    }
}

static StdVideoDecodeH264ReferenceInfo *slot_reference(const VkVideoReferenceSlotInfoKHR *slot) {
    const VkVideoDecodeH264DpbSlotInfoKHR *dpb = slot->pNext;
    if (!dpb || dpb->sType != VK_STRUCTURE_TYPE_VIDEO_DECODE_H264_DPB_SLOT_INFO_KHR) {
        return NULL;
    }
    return (StdVideoDecodeH264ReferenceInfo *)dpb->pStdReferenceInfo;
}

static void shift_frame_nums(VkCommandBuffer command, const VkVideoDecodeInfoKHR *info,
                             const VkVideoDecodeH264PictureInfoKHR *picture, SkwdShift *shift) {
    StdVideoDecodeH264PictureInfo *std_picture = (StdVideoDecodeH264PictureInfo *)picture->pStdPictureInfo;
    uint32_t frame_bits = frame_bits_for(command, info, std_picture->seq_parameter_set_id);
    if (!frame_bits) {
        warn_once(SKWD_WARN_SPS, "no SPS for the decoded picture");
        return;
    }
    if (info->referenceSlotCount > SKWD_H264_REFERENCE_LIMIT) {
        warn_once(SKWD_WARN_LAYOUT, "too many reference slots");
        return;
    }
    uint32_t count = 0;
    for (; count < info->referenceSlotCount; ++count) {
        shift->references[count] = slot_reference(&info->pReferenceSlots[count]);
    }
    if (info->pSetupReferenceSlot) {
        shift->references[count++] = slot_reference(info->pSetupReferenceSlot);
    }
    for (uint32_t idx = 0; idx < count; ++idx) {
        if (!shift->references[idx]) {
            warn_once(SKWD_WARN_LAYOUT, "reference slot without H.264 DPB info");
            return;
        }
    }
    uint32_t current = std_picture->frame_num;
    shift->picture = std_picture;
    shift->frame_num = std_picture->frame_num;
    shift->count = count;
    std_picture->frame_num = (uint16_t)skwd_h264_frame_num(current, current, frame_bits);
    for (uint32_t idx = 0; idx < count; ++idx) {
        StdVideoDecodeH264ReferenceInfo *reference = shift->references[idx];
        shift->frame_nums[idx] = reference->FrameNum;
        if (!reference->flags.used_for_long_term_reference) {
            reference->FrameNum = (uint16_t)skwd_h264_frame_num(reference->FrameNum, current, frame_bits);
        }
    }
}

static void restore_frame_nums(const SkwdShift *shift) {
    if (!shift->picture) {
        return;
    }
    shift->picture->frame_num = shift->frame_num;
    for (uint32_t idx = 0; idx < shift->count; ++idx) {
        shift->references[idx]->FrameNum = shift->frame_nums[idx];
    }
}

static void VKAPI_CALL skwd_decode(VkCommandBuffer command, const VkVideoDecodeInfoKHR *info) {
    SkwdShift shift = { .picture = NULL };
    pthread_mutex_lock(&skwd_guard.lock);
    const VkVideoDecodeH264PictureInfoKHR *picture =
        skwd_chain_find(info->pNext, VK_STRUCTURE_TYPE_VIDEO_DECODE_H264_PICTURE_INFO_KHR);
    if (picture && picture->pStdPictureInfo && picture->sliceCount) {
        remember_bitstream(command, info);
        shift_frame_nums(command, info, picture, &shift);
    }
    skwd_guard.vulkan.decode(command, info);
    restore_frame_nums(&shift);
    pthread_mutex_unlock(&skwd_guard.lock);
}

static VkResult VKAPI_CALL skwd_begin_commands(VkCommandBuffer command,
                                                const VkCommandBufferBeginInfo *info) {
    pthread_mutex_lock(&skwd_guard.lock);
    const SkwdClear *clear = table_find(&skwd_guard.clears, (uint64_t)(uintptr_t)command);
    const SkwdMapping *mapping;
    VkDeviceSize at;
    uint8_t *bytes = clear ? host_bytes(clear->buffer, clear->offset, clear->range, &mapping, &at) : NULL;
    if (bytes) {
        zero_host(mapping, bytes, at, clear->range);
    }
    table_drop(&skwd_guard.clears, (uint64_t)(uintptr_t)command);
    VkResult result = skwd_guard.vulkan.begin_commands(command, info);
    pthread_mutex_unlock(&skwd_guard.lock);
    return result;
}

static VkResult VKAPI_CALL skwd_create_parameters(VkDevice device,
                                                  const VkVideoSessionParametersCreateInfoKHR *info,
                                                  const VkAllocationCallbacks *allocator,
                                                  VkVideoSessionParametersKHR *parameters) {
    pthread_mutex_lock(&skwd_guard.lock);
    VkResult result = skwd_guard.vulkan.create_parameters(device, info, allocator, parameters);
    const VkVideoDecodeH264SessionParametersCreateInfoKHR *h264 = skwd_chain_find(
        info->pNext, VK_STRUCTURE_TYPE_VIDEO_DECODE_H264_SESSION_PARAMETERS_CREATE_INFO_KHR);
    SkwdParameters *entry = result == VK_SUCCESS && h264
                                ? table_put(&skwd_guard.parameters, (uint64_t)*parameters)
                                : NULL;
    const SkwdParameters *template = entry ? table_find(&skwd_guard.parameters,
                                                        (uint64_t)info->videoSessionParametersTemplate)
                                           : NULL;
    if (template) {
        memcpy(entry->frame_bits, template->frame_bits, sizeof(entry->frame_bits));
    }
    if (entry) {
        add_sps(entry->frame_bits, h264->pParametersAddInfo);
    }
    pthread_mutex_unlock(&skwd_guard.lock);
    return result;
}

static VkResult VKAPI_CALL skwd_update_parameters(VkDevice device,
                                                  VkVideoSessionParametersKHR parameters,
                                                  const VkVideoSessionParametersUpdateInfoKHR *info) {
    pthread_mutex_lock(&skwd_guard.lock);
    VkResult result = skwd_guard.vulkan.update_parameters(device, parameters, info);
    SkwdParameters *entry = result == VK_SUCCESS
                                ? table_find(&skwd_guard.parameters, (uint64_t)parameters)
                                : NULL;
    if (entry) {
        add_sps(entry->frame_bits,
                skwd_chain_find(info->pNext, VK_STRUCTURE_TYPE_VIDEO_DECODE_H264_SESSION_PARAMETERS_ADD_INFO_KHR));
    }
    pthread_mutex_unlock(&skwd_guard.lock);
    return result;
}

static void VKAPI_CALL skwd_destroy_parameters(VkDevice device, VkVideoSessionParametersKHR parameters,
                                               const VkAllocationCallbacks *allocator) {
    pthread_mutex_lock(&skwd_guard.lock);
    table_drop(&skwd_guard.parameters, (uint64_t)parameters);
    skwd_guard.vulkan.destroy_parameters(device, parameters, allocator);
    pthread_mutex_unlock(&skwd_guard.lock);
}

static void VKAPI_CALL skwd_begin_coding(VkCommandBuffer command, const VkVideoBeginCodingInfoKHR *info) {
    pthread_mutex_lock(&skwd_guard.lock);
    uint64_t parameters = (uint64_t)info->videoSessionParameters;
    if (table_find(&skwd_guard.parameters, parameters)) {
        SkwdBinding *binding = table_put(&skwd_guard.bindings, (uint64_t)(uintptr_t)command);
        if (binding) {
            binding->parameters = parameters;
        }
    } else {
        table_drop(&skwd_guard.bindings, (uint64_t)(uintptr_t)command);
    }
    skwd_guard.vulkan.begin_coding(command, info);
    pthread_mutex_unlock(&skwd_guard.lock);
}

static void VKAPI_CALL skwd_end_coding(VkCommandBuffer command, const VkVideoEndCodingInfoKHR *info) {
    pthread_mutex_lock(&skwd_guard.lock);
    table_drop(&skwd_guard.bindings, (uint64_t)(uintptr_t)command);
    skwd_guard.vulkan.end_coding(command, info);
    pthread_mutex_unlock(&skwd_guard.lock);
}

static VkResult VKAPI_CALL skwd_create_buffer(VkDevice device, const VkBufferCreateInfo *info,
                                              const VkAllocationCallbacks *allocator, VkBuffer *buffer) {
    pthread_mutex_lock(&skwd_guard.lock);
    VkResult result = skwd_guard.vulkan.create_buffer(device, info, allocator, buffer);
    SkwdBufferMemory *entry = result == VK_SUCCESS && info->usage & VK_BUFFER_USAGE_VIDEO_DECODE_SRC_BIT_KHR
                                  ? table_put(&skwd_guard.buffers, (uint64_t)*buffer)
                                  : NULL;
    if (entry) {
        entry->size = info->size;
    }
    pthread_mutex_unlock(&skwd_guard.lock);
    return result;
}

static VkResult VKAPI_CALL skwd_bind_buffer(VkDevice device, VkBuffer buffer, VkDeviceMemory memory,
                                            VkDeviceSize offset) {
    pthread_mutex_lock(&skwd_guard.lock);
    VkResult result = skwd_guard.vulkan.bind_buffer(device, buffer, memory, offset);
    SkwdBufferMemory *entry =
        result == VK_SUCCESS ? table_find(&skwd_guard.buffers, (uint64_t)buffer) : NULL;
    if (entry) {
        entry->memory = memory;
        entry->offset = offset;
    }
    pthread_mutex_unlock(&skwd_guard.lock);
    return result;
}

static void VKAPI_CALL skwd_destroy_buffer(VkDevice device, VkBuffer buffer,
                                           const VkAllocationCallbacks *allocator) {
    pthread_mutex_lock(&skwd_guard.lock);
    table_drop(&skwd_guard.buffers, (uint64_t)buffer);
    for (size_t idx = skwd_guard.clears.count; idx-- > 0;) {
        const SkwdClear *clear = (const SkwdClear *)skwd_guard.clears.entries + idx;
        if (clear->buffer == buffer) {
            table_drop(&skwd_guard.clears, clear->handle);
        }
    }
    skwd_guard.vulkan.destroy_buffer(device, buffer, allocator);
    pthread_mutex_unlock(&skwd_guard.lock);
}

static VkResult VKAPI_CALL skwd_map_memory(VkDevice device, VkDeviceMemory memory, VkDeviceSize offset,
                                           VkDeviceSize size, VkMemoryMapFlags flags, void **host) {
    pthread_mutex_lock(&skwd_guard.lock);
    VkResult result = skwd_guard.vulkan.map_memory(device, memory, offset, size, flags, host);
    SkwdMapping *entry =
        result == VK_SUCCESS ? table_put(&skwd_guard.mappings, (uint64_t)memory) : NULL;
    if (entry) {
        entry->device = device;
        entry->host = *host;
        entry->offset = offset;
        entry->size = size;
        clear_new_buffers(memory);
    }
    pthread_mutex_unlock(&skwd_guard.lock);
    return result;
}

static void VKAPI_CALL skwd_unmap_memory(VkDevice device, VkDeviceMemory memory) {
    pthread_mutex_lock(&skwd_guard.lock);
    table_drop(&skwd_guard.mappings, (uint64_t)memory);
    skwd_guard.vulkan.unmap_memory(device, memory);
    pthread_mutex_unlock(&skwd_guard.lock);
}

static void VKAPI_CALL skwd_free_memory(VkDevice device, VkDeviceMemory memory,
                                        const VkAllocationCallbacks *allocator) {
    pthread_mutex_lock(&skwd_guard.lock);
    table_drop(&skwd_guard.mappings, (uint64_t)memory);
    skwd_guard.vulkan.free_memory(device, memory, allocator);
    pthread_mutex_unlock(&skwd_guard.lock);
}

static PFN_vkVoidFunction VKAPI_CALL skwd_device_proc(VkDevice device, const char *name);

typedef struct {
    const char *name;
    PFN_vkVoidFunction hook;
    size_t real;
} SkwdHook;

static const SkwdHook skwd_hooks[] = {
    { "vkGetDeviceProcAddr", (PFN_vkVoidFunction)skwd_device_proc, offsetof(SkwdVulkan, device_proc) },
    { "vkCreateVideoSessionParametersKHR", (PFN_vkVoidFunction)skwd_create_parameters,
      offsetof(SkwdVulkan, create_parameters) },
    { "vkUpdateVideoSessionParametersKHR", (PFN_vkVoidFunction)skwd_update_parameters,
      offsetof(SkwdVulkan, update_parameters) },
    { "vkDestroyVideoSessionParametersKHR", (PFN_vkVoidFunction)skwd_destroy_parameters,
      offsetof(SkwdVulkan, destroy_parameters) },
    { "vkCmdBeginVideoCodingKHR", (PFN_vkVoidFunction)skwd_begin_coding, offsetof(SkwdVulkan, begin_coding) },
    { "vkCmdEndVideoCodingKHR", (PFN_vkVoidFunction)skwd_end_coding, offsetof(SkwdVulkan, end_coding) },
    { "vkCmdDecodeVideoKHR", (PFN_vkVoidFunction)skwd_decode, offsetof(SkwdVulkan, decode) },
    { "vkBeginCommandBuffer", (PFN_vkVoidFunction)skwd_begin_commands, offsetof(SkwdVulkan, begin_commands) },
    { "vkCreateBuffer", (PFN_vkVoidFunction)skwd_create_buffer, offsetof(SkwdVulkan, create_buffer) },
    { "vkBindBufferMemory", (PFN_vkVoidFunction)skwd_bind_buffer, offsetof(SkwdVulkan, bind_buffer) },
    { "vkDestroyBuffer", (PFN_vkVoidFunction)skwd_destroy_buffer, offsetof(SkwdVulkan, destroy_buffer) },
    { "vkMapMemory", (PFN_vkVoidFunction)skwd_map_memory, offsetof(SkwdVulkan, map_memory) },
    { "vkUnmapMemory", (PFN_vkVoidFunction)skwd_unmap_memory, offsetof(SkwdVulkan, unmap_memory) },
    { "vkFreeMemory", (PFN_vkVoidFunction)skwd_free_memory, offsetof(SkwdVulkan, free_memory) },
    { "vkFlushMappedMemoryRanges", NULL, offsetof(SkwdVulkan, flush) },
};

static PFN_vkVoidFunction hook_for(const char *name, PFN_vkVoidFunction real) {
    for (size_t idx = 0; real && idx < sizeof(skwd_hooks) / sizeof(skwd_hooks[0]); ++idx) {
        if (skwd_hooks[idx].hook && !strcmp(skwd_hooks[idx].name, name)) {
            return skwd_hooks[idx].hook;
        }
    }
    return real;
}

static PFN_vkVoidFunction VKAPI_CALL skwd_device_proc(VkDevice device, const char *name) {
    pthread_mutex_lock(&skwd_guard.lock);
    PFN_vkGetDeviceProcAddr real = skwd_guard.vulkan.device_proc;
    pthread_mutex_unlock(&skwd_guard.lock);
    return hook_for(name, real(device, name));
}

static PFN_vkVoidFunction VKAPI_CALL skwd_instance_proc(VkInstance instance, const char *name) {
    pthread_mutex_lock(&skwd_guard.lock);
    PFN_vkGetInstanceProcAddr real = skwd_guard.instance_proc;
    pthread_mutex_unlock(&skwd_guard.lock);
    return hook_for(name, real(instance, name));
}

static int nvidia_proprietary(PFN_vkGetInstanceProcAddr proc, const AVVulkanDeviceContext *context,
                              VkDeviceSize *atom) {
    PFN_vkGetPhysicalDeviceProperties2 properties =
        (PFN_vkGetPhysicalDeviceProperties2)proc(context->inst, "vkGetPhysicalDeviceProperties2");
    if (!properties) {
        return 0;
    }
    VkPhysicalDeviceDriverProperties driver = { .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRIVER_PROPERTIES };
    VkPhysicalDeviceProperties2 described = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
        .pNext = &driver,
    };
    properties(context->phys_dev, &described);
    *atom = described.properties.limits.nonCoherentAtomSize;
    return driver.driverID == VK_DRIVER_ID_NVIDIA_PROPRIETARY;
}

void skwd_av_vk_h264_guard(AVBufferRef *reference) {
    if (!reference || !reference->data) {
        return;
    }
    AVHWDeviceContext *device = (AVHWDeviceContext *)reference->data;
    AVVulkanDeviceContext *context = device->hwctx;
    if (device->type != AV_HWDEVICE_TYPE_VULKAN || !context || !context->get_proc_addr ||
        context->get_proc_addr == skwd_instance_proc) {
        return;
    }
    PFN_vkGetInstanceProcAddr original = context->get_proc_addr;
    VkDeviceSize atom = 0;
    if (!nvidia_proprietary(original, context, &atom) || !atom) {
        return;
    }
    SkwdVulkan vulkan;
    for (size_t idx = 0; idx < sizeof(skwd_hooks) / sizeof(skwd_hooks[0]); ++idx) {
        PFN_vkVoidFunction real = original(context->inst, skwd_hooks[idx].name);
        if (!real) {
            pthread_mutex_lock(&skwd_guard.lock);
            warn_once(SKWD_WARN_INSTALL, skwd_hooks[idx].name);
            pthread_mutex_unlock(&skwd_guard.lock);
            return;
        }
        memcpy((uint8_t *)&vulkan + skwd_hooks[idx].real, &real, sizeof(real));
    }
    pthread_mutex_lock(&skwd_guard.lock);
    skwd_guard.instance_proc = original;
    skwd_guard.vulkan = vulkan;
    skwd_guard.atom = atom;
    context->get_proc_addr = skwd_instance_proc;
    pthread_mutex_unlock(&skwd_guard.lock);
}
