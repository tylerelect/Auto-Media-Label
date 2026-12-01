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
c++ -arch "${ORGANIZER_ARCH:-$(uname -m)}" -std=c++17 -O2 -DNDEBUG -DGGML_SHARED -DGGML_BACKEND_SHARED \
    -I"$source_dir/examples" -I"$source_dir/examples/cli" -I"$source_dir/include" \
    -I"$source_dir/ggml/include" -I"$source_dir/src" "$root/native/whisper-worker.cpp" \
    "$source_dir/build/examples/libcommon.a" -L"$bin" -Wl,-rpath,"$bin" \
    -lwhisper -lggml -lggml-base -lggml-cpu -lggml-blas -lggml-metal -o "$work/whisper-worker"
cli_hash=$(shasum -a 256 "$bin/whisper-cli")
destination="$root/target/whisper-worker-${cli_hash%% *}"
install -m 755 "$work/whisper-worker" "$destination"
printf '%s\n' "$destination"
