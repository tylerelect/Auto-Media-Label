#!/usr/bin/env bash
set -euo pipefail

if (( $# > 1 )); then
    printf 'Usage: %s [config.toml]\n' "${0##*/}" >&2
    exit 2
fi

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
config=${1:-"$root/config.toml"}
case "$config" in
    /*) ;;
    *) config="$PWD/$config" ;;
esac
cd -- "$root"

helper=native/diagnostics
if [[ ! -x "$helper" || native/diagnostics.swift -nt "$helper" ]]; then
    mkdir -p target
    build_dir=$(mktemp -d "$root/target/swift-dev.XXXXXX")
    trap 'rm -rf -- "$build_dir"' EXIT
    swiftc -g -module-cache-path "$root/target/swift-module-cache" \
        native/diagnostics.swift -o "$build_dir/diagnostics" \
        -framework Metal -framework SoundAnalysis -framework CoreMedia -framework AVFoundation -framework CoreImage -framework CoreVideo
    mv -f -- "$build_dir/diagnostics" "$helper"
    # Swift may put a debug symbol directory next to the temporary helper.
    rm -rf -- "$build_dir"
    trap - EXIT
fi

whisper_root=${WHISPER_CPP_DIR:-"$HOME/whisper.cpp"}
if [[ -x "$whisper_root/build/bin/whisper-cli" ]]; then
    cli_hash=$(shasum -a 256 "$whisper_root/build/bin/whisper-cli")
    worker="$root/target/whisper-worker-v2-${cli_hash%% *}"
    if [[ ! -x "$worker" || native/whisper-worker.cpp -nt "$worker" || scripts/build-whisper-worker.sh -nt "$worker" ]]; then
        ./scripts/build-whisper-worker.sh || printf 'Using the configured Whisper CLI.\n' >&2
    fi
fi
exec "${CARGO:-cargo}" run --locked --bin photoprism-organizer -- "$config"
