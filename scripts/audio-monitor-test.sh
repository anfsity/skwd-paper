#!/bin/sh
set -eu

sink=skwd-monitor-null
filter=monitor_
ready_polls=100
poll_seconds=0.1
socket_path_limit=107
longest_socket=pipewire-0-manager

if [ "${1:-}" = --isolated ]; then
    shift
    pipewire >"$SKWD_AUDIO_ROOT/pipewire.log" 2>&1 &
    pipewire_pid=$!
    wireplumber >"$SKWD_AUDIO_ROOT/wireplumber.log" 2>&1 &
    wireplumber_pid=$!
    trap 'kill "$wireplumber_pid" "$pipewire_pid" 2>/dev/null || true' EXIT
    polls=0
    until wpctl inspect @DEFAULT_AUDIO_SINK@ 2>/dev/null | grep -q "node.name = \"$sink\""; do
        polls=$((polls + 1))
        if [ "$polls" -ge "$ready_polls" ]; then
            echo "isolated sink $sink never became the default" >&2
            exit 1
        fi
        sleep "$poll_seconds"
    done
    [ "$#" -gt 0 ] || set -- "$filter"
    SKWD_AUDIO_MONITOR=$sink cargo test --release -p paper-audio -- --ignored --test-threads=1 --nocapture "$@"
    exit
fi

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
script="$script_dir/$(basename -- "$0")"
repo=$(dirname -- "$script_dir")
scratch=${SKWD_AUDIO_SCRATCH:-${TMPDIR:-$HOME/.cache}}
mkdir -p "$scratch"
root=$(mktemp -d "$scratch/skwd-audio.XXXXXX")
runtime_base=${XDG_RUNTIME_DIR:-$HOME/.cache}
mkdir -p "$runtime_base"
runtime=$(mktemp -d "$runtime_base/skwd-pw.XXXXXX")
cleanup() {
    status=$?
    rm -rf "$runtime"
    if [ "$status" -eq 0 ]; then
        rm -rf "$root"
    else
        echo "kept isolated audio root for diagnosis: $root" >&2
    fi
}
trap cleanup EXIT
socket="$runtime/$longest_socket"
if [ "${#socket}" -gt "$socket_path_limit" ]; then
    echo "isolated PipeWire socket path is ${#socket} bytes, over the $socket_path_limit-byte limit: $socket" >&2
    exit 1
fi
mkdir -p "$root/config/pipewire/pipewire.conf.d" "$root/config/wireplumber/wireplumber.conf.d" "$root/state" "$root/data"
cat >"$root/config/pipewire/pipewire.conf.d/skwd-null-sink.conf" <<EOF
context.objects = [
    { factory = adapter
      args = {
          factory.name = support.null-audio-sink
          node.name = "$sink"
          media.class = Audio/Sink
          audio.rate = 48000
          audio.position = [ FL FR ]
          monitor.channel-volumes = true
      }
    }
]
EOF
cat >"$root/config/wireplumber/wireplumber.conf.d/skwd-no-hardware.conf" <<EOF
wireplumber.profiles = {
    main = {
        hardware.audio = disabled
        hardware.bluetooth = disabled
        hardware.video-capture = disabled
    }
}
EOF
unset PIPEWIRE_REMOTE PULSE_SERVER PULSE_RUNTIME_PATH DBUS_SESSION_BUS_ADDRESS
cd "$repo"
echo "isolated audio root: $root"
XDG_RUNTIME_DIR="$runtime" PIPEWIRE_RUNTIME_DIR="$runtime" \
    XDG_CONFIG_HOME="$root/config" XDG_STATE_HOME="$root/state" XDG_DATA_HOME="$root/data" \
    GIO_USE_VFS=local SKWD_AUDIO_ROOT="$root" dbus-run-session -- "$script" --isolated "$@"
