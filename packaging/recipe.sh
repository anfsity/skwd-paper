check_install_prefix() {
    local prefix=$1
    case "$prefix" in
        /*) ;;
        *)
            echo "install prefix must be absolute: $prefix" >&2
            exit 2
            ;;
    esac
    case "/$prefix/" in
        *$'\n'*|*$'\r'*|*$'\t'*|*' '*)
            echo "install prefix must not contain whitespace: $prefix" >&2
            exit 2
            ;;
        */../*|*/./*)
            echo "install prefix must be normalized: $prefix" >&2
            exit 2
            ;;
    esac
    if [[ "$prefix" == "/" || -L "$prefix" ]]; then
        echo "refusing unsafe install prefix: $prefix" >&2
        exit 2
    fi
    if [[ "$(realpath -m -- "$prefix")" != "${prefix%/}" ]]; then
        echo "install prefix must not traverse symlinks: $prefix" >&2
        exit 2
    fi
    if [[ -e "$prefix" && ! -d "$prefix" ]]; then
        echo "install prefix is not a directory: $prefix" >&2
        exit 2
    fi
    if [[ -d "$prefix" ]] && find "$prefix" -mindepth 1 -print -quit | grep -q .; then
        echo "install prefix must be empty: $prefix" >&2
        exit 2
    fi
}

fetch_pinned_archive() {
    local url=$1 sha256=$2 vendored=$3 archive=$4 origin
    if [[ -f "$vendored" ]]; then
        origin=$vendored
        cp -- "$vendored" "$archive"
    elif command -v curl >/dev/null 2>&1; then
        origin=$url
        curl --fail --location --proto '=https' --tlsv1.2 "$url" --output "$archive"
    else
        echo "required tool is unavailable: curl" >&2
        exit 127
    fi
    if ! printf '%s  %s\n' "$sha256" "$archive" | sha256sum --check --status; then
        echo "archive from $origin does not match the pinned sha256 $sha256" >&2
        exit 1
    fi
}
