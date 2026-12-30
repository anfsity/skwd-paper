#ifndef SKWD_CHAIN_H
#define SKWD_CHAIN_H

#include <vulkan/vulkan.h>

static inline const void *skwd_chain_find(const void *chain, VkStructureType type) {
    for (const VkBaseInStructure *item = chain; item; item = item->pNext) {
        if (item->sType == type) {
            return item;
        }
    }
    return NULL;
}

#endif
