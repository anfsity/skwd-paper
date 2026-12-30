#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: $0 <ffmpeg-prefix>" >&2
    exit 2
fi

readonly ffmpeg_prefix="$1"
manifest="$(dirname -- "${BASH_SOURCE[0]}")/runtime-capabilities.json"
readonly manifest
readonly no_devices="-"

if [[ ! -d "$ffmpeg_prefix/lib" || ! -d "$ffmpeg_prefix/include" ]]; then
    echo "not an FFmpeg prefix: $ffmpeg_prefix" >&2
    exit 2
fi
for tool in cc python3; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "required test tool is unavailable: $tool" >&2
        exit 127
    fi
done

expected=$(python3 - "$manifest" "$no_devices" <<'EXPECTED'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as source:
    manifest = json.load(source)
no_devices = sys.argv[2]
if manifest["format"] != 1:
    sys.exit(f"unknown capability manifest format {manifest['format']}")
decoders = [(name, wanted) for named in manifest["decoders"].values() for name, wanted in named.items()]
expectations = [("hwdevice", device, no_devices) for device in sorted({device for _, wanted in decoders for device in wanted})]
expectations += [("decoder", name, ",".join(wanted) or no_devices) for name, wanted in decoders]
expectations += [("muxer", name, no_devices) for name in manifest["muxers"]]
expectations += [("encoder", name, no_devices) for name in manifest["encoders"]]
for expectation in expectations:
    print(*expectation, sep="\n")
EXPECTED
)
mapfile -t expectations <<<"$expected"

for library in libavcodec.so.63 libavformat.so.63 libavutil.so.61 libswresample.so.7 libswscale.so.10; do
    if [[ ! -f "$ffmpeg_prefix/lib/$library" ]]; then
        echo "missing $library" >&2
        exit 1
    fi
done

work_dir="$(mktemp -d)"
trap 'rm -rf -- "$work_dir"' EXIT

cat > "$work_dir/probe.c" <<'PROBE'
#include <stdio.h>
#include <string.h>
#include <libavutil/avutil.h>
#include <libavutil/hwcontext.h>
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>

enum { FIELDS = 3 };

static int codec_has(const AVCodec *codec, enum AVHWDeviceType want) {
    for (int index = 0;; index++) {
        const AVCodecHWConfig *config = avcodec_get_hw_config(codec, index);
        if (!config) return 0;
        if (config->device_type == want) return 1;
    }
}

static int decoder(const char *name, char *devices) {
    const AVCodec *codec = avcodec_find_decoder_by_name(name);
    if (!codec) { printf("FAIL no %s decoder\n", name); return 0; }
    if (!strcmp(devices, NO_DEVICES)) devices[0] = '\0';
    for (char *device = strtok(devices, ","); device; device = strtok(NULL, ",")) {
        if (!codec_has(codec, av_hwdevice_find_type_by_name(device))) {
            printf("FAIL the %s decoder has no %s hardware path\n", name, device);
            return 0;
        }
    }
    printf("decoder %s\n", name);
    return 1;
}

static int present(const char *kind, const char *name, char *devices) {
    int found = 0;
    if (!strcmp(kind, "decoder")) return decoder(name, devices);
    if (!strcmp(kind, "hwdevice")) {
        enum AVHWDeviceType type = AV_HWDEVICE_TYPE_NONE;
        while ((type = av_hwdevice_iterate_types(type)) != AV_HWDEVICE_TYPE_NONE) {
            found |= !strcmp(av_hwdevice_get_type_name(type), name);
        }
    } else if (!strcmp(kind, "muxer")) {
        found = av_guess_format(name, NULL, NULL) != NULL;
    } else if (!strcmp(kind, "encoder")) {
        found = avcodec_find_encoder_by_name(name) != NULL;
    }
    if (found) printf("%s %s\n", kind, name);
    else printf("FAIL no %s %s\n", name, kind);
    return found;
}

int main(int argc, char **argv) {
    printf("ffmpeg %s\n", av_version_info());
    if (argc <= FIELDS || (argc - 1) % FIELDS) {
        printf("FAIL malformed expectations\n");
        return 1;
    }
    for (int index = 1; index < argc; index += FIELDS) {
        if (!present(argv[index], argv[index + 1], argv[index + 2])) return 1;
    }
    printf("PASS\n");
    return 0;
}
PROBE

cc "$work_dir/probe.c" -o "$work_dir/probe" \
    "-DNO_DEVICES=\"$no_devices\"" \
    "-I$ffmpeg_prefix/include" \
    "-L$ffmpeg_prefix/lib" \
    -lavcodec -lavformat -lavutil -lswresample -lswscale \
    "-Wl,-rpath,$ffmpeg_prefix/lib"

"$work_dir/probe" "${expectations[@]}"
