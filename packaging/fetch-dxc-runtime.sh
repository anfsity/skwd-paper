#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: $0 <install-prefix>" >&2
    exit 2
fi

readonly dxc_version="1.8.2505.1"
readonly dxc_archive="linux_dxc_2025_07_14.x86_64.tar.gz"
readonly dxc_sha256="f2213da1fc99dc8778c8823078e16ba97c7f80f86a1d4520ab1adf4b462bc48c"
readonly dxc_url="https://github.com/microsoft/DirectXShaderCompiler/releases/download/v${dxc_version}/${dxc_archive}"
readonly dxc_library="lib/libdxcompiler.so"
readonly dxc_archive_licenses=(LICENSE-LLVM.txt LICENSE-MS.txt)
readonly install_prefix="$1"
readonly packaging_dir="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"

for tool in find grep mktemp patchelf realpath sha256sum tar; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "required tool is unavailable: $tool" >&2
        exit 127
    fi
done

source "$packaging_dir/recipe.sh"
check_install_prefix "$install_prefix"

work_dir="$(mktemp -d)"
trap 'rm -rf -- "$work_dir"' EXIT

archive="$work_dir/$dxc_archive"
vendored_archive="${SKWD_DXC_ARCHIVE:-$(dirname -- "$packaging_dir")/../vendor-dxc/${dxc_archive}}"
fetch_pinned_archive "$dxc_url" "$dxc_sha256" "$vendored_archive" "$archive"
tar -xzf "$archive" -C "$work_dir" "./$dxc_library" "${dxc_archive_licenses[@]/#/./}"
patchelf --remove-rpath "$work_dir/$dxc_library"

license_dir="$install_prefix/share/licenses/dxc"
install -Dm755 "$work_dir/$dxc_library" "$install_prefix/$dxc_library"
for license in "${dxc_archive_licenses[@]}"; do
    install -Dm644 "$work_dir/$license" "$license_dir/$license"
done
for license in "$packaging_dir"/dxc-licenses/*; do
    install -Dm644 "$license" "$license_dir/$(basename -- "$license")"
done
printf '%s\n' "$dxc_url" > "$license_dir/SOURCE"
printf '%s  %s\n' "$dxc_sha256" "$dxc_archive" > "$license_dir/SHA256"
