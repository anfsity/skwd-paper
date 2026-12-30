#include <stdint.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>

#define SKWD_AV_MATRIX_BYTES (9 * sizeof(int32_t))
#define SKWD_AV_HAS_CODED_SIDE_DATA \
    (LIBAVCODEC_VERSION_INT >= AV_VERSION_INT(60, 31, 102))

int skwd_av_stream_display_matrix(const void *pointer, int32_t *matrix) {
    const AVStream *stream = pointer;
    if (!stream || !matrix) {
        return 0;
    }
#if SKWD_AV_HAS_CODED_SIDE_DATA
    const AVPacketSideData *entries = stream->codecpar ? stream->codecpar->coded_side_data : NULL;
    int count = stream->codecpar ? stream->codecpar->nb_coded_side_data : 0;
#else
    const AVPacketSideData *entries = stream->side_data;
    int count = stream->nb_side_data;
#endif
    for (int index = 0; entries && index < count; index++) {
        if (entries[index].type == AV_PKT_DATA_DISPLAYMATRIX &&
            entries[index].size >= SKWD_AV_MATRIX_BYTES) {
            memcpy(matrix, entries[index].data, SKWD_AV_MATRIX_BYTES);
            return 1;
        }
    }
    return 0;
}
