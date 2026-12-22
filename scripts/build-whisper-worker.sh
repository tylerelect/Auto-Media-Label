#!/usr/bin/env bash
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
source_dir=${WHISPER_CPP_DIR:-"$HOME/whisper.cpp"}
bin="$source_dir/build/bin"
source_file="$source_dir/examples/cli/cli.cpp"
expected=0ef7bb54af9140694e6499975bd1c1b1e70d4a7a29804956561fde617aeac72c
actual=$(shasum -a 256 "$source_file")
[[ "${actual%% *}" == "$expected" ]] || { echo "Unsupported whisper.cpp CLI source revision" >&2; exit 1; }
mkdir -p "$root/target"
work=$(mktemp -d "$root/target/worker.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
arch=${ORGANIZER_ARCH:-$(uname -m)}
# The local worker cannot target an OS older than its linked libraries.
deployment=$(otool -arch "$arch" -l "$source_dir/build/examples/libcommon.a" \
    "$bin/libwhisper.dylib" "$bin/libggml.dylib" "$bin/libggml-base.dylib" \
    "$bin/libggml-cpu.dylib" "$bin/libggml-blas.dylib" "$bin/libggml-metal.dylib" |
    awk -v minimum="${MACOSX_DEPLOYMENT_TARGET:-12.0}" '
        function rank(v, p) { split(v,p,"."); return p[1]*1000000+p[2]*1000+p[3] }
        BEGIN { best=minimum }
        $1=="cmd" { command=$2 }
        ($1=="minos" && command=="LC_BUILD_VERSION") || ($1=="version" && command=="LC_VERSION_MIN_MACOSX") {
            if (rank($2)>rank(best)) best=$2
        }
        END { print best }
    ')
MACOSX_DEPLOYMENT_TARGET="$deployment" c++ -arch "$arch" -mmacosx-version-min="$deployment" -std=c++17 -O2 -DNDEBUG -DGGML_SHARED -DGGML_BACKEND_SHARED \
    -I"$source_dir/examples" -I"$source_dir/examples/cli" -I"$source_dir/include" \
    -I"$source_dir/ggml/include" -I"$source_dir/src" "$root/native/whisper-worker.cpp" \
    "$source_dir/build/examples/libcommon.a" -L"$bin" -Wl,-rpath,"$bin" \
    -lwhisper -lggml -lggml-base -lggml-cpu -lggml-blas -lggml-metal -o "$work/whisper-worker"
cli_hash=$(shasum -a 256 "$bin/whisper-cli")
destination="$root/target/whisper-worker-v2-${cli_hash%% *}"
install -m 755 "$work/whisper-worker" "$destination"
printf '%s\n' "$destination"
