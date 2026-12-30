#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: $0 <install-prefix>" >&2
    exit 2
fi

readonly ffmpeg_version="9.0.1"
readonly ffmpeg_sha256="cf38e0e28c7e5605942c4a77755349b0145804a397af37eb1fb4c77cb237f635"
readonly ffmpeg_url="https://ffmpeg.org/releases/ffmpeg-${ffmpeg_version}.tar.xz"
readonly vulkan_headers_version="1.4.363"
readonly vulkan_headers_sha256="cbaf687d3c59b9666fe080e7f8396b6b4f4d344a768ee6b337c59852f4526b68"
readonly vulkan_headers_url="https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/v${vulkan_headers_version}.tar.gz"
readonly vulkan_headers_dir="vulkan-headers"
readonly nv_codec_headers_version="12.2.72.0"
readonly nv_codec_headers_sha256="c295a2ba8a06434d4bdc5c2208f8a825285210d71d91d572329b2c51fd0d4d03"
readonly nv_codec_headers_url="https://github.com/FFmpeg/nv-codec-headers/releases/download/n${nv_codec_headers_version}/nv-codec-headers-${nv_codec_headers_version}.tar.gz"
readonly nv_codec_headers_dir="nv-codec-headers"
readonly install_prefix="$1"

for tool in curl find grep make mktemp nasm nproc patchelf pkg-config realpath sha256sum tar; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "required build tool is unavailable: $tool" >&2
        exit 127
    fi
done

for module in libva libva-drm libdrm vulkan dav1d zlib; do
    if ! pkg-config --exists "$module"; then
        echo "required build dependency is unavailable: $module" >&2
        exit 127
    fi
done

vulkan_include=$(pkg-config --variable=includedir vulkan 2>/dev/null || printf /usr/include)
if [[ ! -f "${vulkan_include:-/usr/include}/vulkan/vulkan.h" ]]; then
    echo "required build dependency is unavailable: vulkan/vulkan.h" >&2
    echo "install the Vulkan headers package, not only the loader" >&2
    exit 127
fi

source "$(dirname -- "${BASH_SOURCE[0]}")/recipe.sh"
check_install_prefix "$install_prefix"

readonly build_jobs="${SKWD_FFMPEG_JOBS:-$(nproc)}"
if [[ ! "$build_jobs" =~ ^[1-9][0-9]*$ ]] || (( build_jobs > 64 )); then
    echo "SKWD_FFMPEG_JOBS must be an integer between 1 and 64: $build_jobs" >&2
    exit 2
fi

build_dir="$(mktemp -d)"
trap 'rm -rf -- "$build_dir"' EXIT

archive="$build_dir/ffmpeg-${ffmpeg_version}.tar.xz"

workspace_dir="$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)"
vendored_archive="${SKWD_FFMPEG_TARBALL:-$workspace_dir/vendor-ffmpeg/ffmpeg-${ffmpeg_version}.tar.xz}"
fetch_pinned_archive "$ffmpeg_url" "$ffmpeg_sha256" "$vendored_archive" "$archive"

vulkan_headers_archive="$build_dir/vulkan-headers-${vulkan_headers_version}.tar.gz"
vendored_headers="${SKWD_VULKAN_HEADERS_ARCHIVE:-$workspace_dir/vendor-vulkan_headers/vulkan-headers-${vulkan_headers_version}.tar.gz}"
fetch_pinned_archive "$vulkan_headers_url" "$vulkan_headers_sha256" "$vendored_headers" "$vulkan_headers_archive"

nv_codec_headers_archive="$build_dir/nv-codec-headers-${nv_codec_headers_version}.tar.gz"
vendored_nv_codec="${SKWD_NV_CODEC_HEADERS_ARCHIVE:-$workspace_dir/vendor-nv_codec_headers/nv-codec-headers-${nv_codec_headers_version}.tar.gz}"
fetch_pinned_archive "$nv_codec_headers_url" "$nv_codec_headers_sha256" "$vendored_nv_codec" "$nv_codec_headers_archive"

tar -xf "$archive" -C "$build_dir"
source_dir="$build_dir/ffmpeg-${ffmpeg_version}"
mkdir "$source_dir/$vulkan_headers_dir" "$source_dir/$nv_codec_headers_dir"
tar -xzf "$vulkan_headers_archive" -C "$source_dir/$vulkan_headers_dir" --strip-components=1
tar -xzf "$nv_codec_headers_archive" -C "$source_dir/$nv_codec_headers_dir" --strip-components=1
make -C "$source_dir/$nv_codec_headers_dir" PREFIX="$nv_codec_headers_dir"

readonly runtime_prefix="/usr/lib/skwd-paper"
readonly stage_dir="$build_dir/stage"

(
    cd "$source_dir"
    PKG_CONFIG_PATH="$nv_codec_headers_dir${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" ./configure \
        --prefix="$runtime_prefix" \
        --extra-cflags="-I$vulkan_headers_dir/include" \
        --disable-static \
        --enable-shared \
        --enable-pic \
        --disable-autodetect \
        --disable-programs \
        --disable-doc \
        --disable-debug \
        --disable-network \
        --disable-avdevice \
        --disable-avfilter \
        --disable-encoders \
        --disable-muxers \
        --enable-encoder=av1_vaapi,hevc_vaapi,hevc_vulkan,h264_vaapi,h264_vulkan \
        --enable-muxer=mp4 \
        --enable-avcodec \
        --enable-avformat \
        --enable-avutil \
        --enable-swresample \
        --enable-swscale \
        --enable-zlib \
        --enable-vaapi \
        --enable-vulkan \
        --enable-ffnvcodec \
        --enable-cuda \
        --enable-nvdec \
        --enable-libdrm \
        --enable-libdav1d
)

make -C "$source_dir" -j "$build_jobs"
make -C "$source_dir" install DESTDIR="$stage_dir"

mkdir -p "$install_prefix"
cp -a "$stage_dir$runtime_prefix/." "$install_prefix/"

for module in "$install_prefix"/lib/pkgconfig/*.pc; do
    [ -f "$module" ] || continue
    sed -i "s|^prefix=$runtime_prefix\$|prefix=$install_prefix|" "$module"
done

for library in \
    libavcodec.so.63 \
    libavformat.so.63 \
    libavutil.so.61 \
    libswresample.so.7 \
    libswscale.so.10
do
    if [[ ! -f "$install_prefix/lib/$library" ]]; then
        echo "private FFmpeg build did not produce $library" >&2
        exit 1
    fi
done

for library in "$install_prefix"/lib/*.so.*.*; do
    [[ -f "$library" ]] || continue
    patchelf --set-rpath '$ORIGIN' "$library"
done

for program in "$install_prefix"/bin/*; do
    [[ -f "$program" ]] || continue
    patchelf --set-rpath '$ORIGIN/../lib' "$program"
    if ! "$program" -hide_banner -version >/dev/null 2>&1; then
        echo "installed program cannot load its own libraries: $program" >&2
        exit 1
    fi
done

"$(dirname -- "${BASH_SOURCE[0]}")/test-ffmpeg-runtime.sh" "$install_prefix"

license_dir="$install_prefix/share/licenses/ffmpeg"
mkdir -p "$license_dir"
cp "$source_dir/COPYING.LGPLv2.1" "$source_dir/LICENSE.md" "$license_dir/"
cp "$archive" "$nv_codec_headers_archive" "$license_dir/"
printf '%s\n' "$ffmpeg_url" > "$license_dir/SOURCE"
printf '%s\n' "$ffmpeg_sha256" > "$license_dir/SHA256"
