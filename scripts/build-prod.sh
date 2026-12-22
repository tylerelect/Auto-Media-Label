#!/usr/bin/env bash
set -euo pipefail

if [[ $# -gt 1 || ( $# -eq 1 && $1 != --launch ) ]]; then
    printf 'Usage: %s [--launch]\n' "${0##*/}" >&2
    exit 2
fi

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd -- "$root"

if [[ "$(uname -s)" != Darwin ]]; then
    printf 'The production build requires macOS and the Apple Swift toolchain.\n' >&2
    exit 1
fi

host_arch=$(uname -m)
if [[ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" == 1 ]]; then
    host_arch=arm64
fi
arch=${ORGANIZER_ARCH:-$host_arch}
case "$arch" in
    arm64) rust_target=aarch64-apple-darwin ;;
    x86_64) rust_target=x86_64-apple-darwin ;;
    *) printf 'Unsupported macOS architecture: %s\n' "$arch" >&2; exit 1 ;;
esac
deployment=${MACOSX_DEPLOYMENT_TARGET:-12.0}
export MACOSX_DEPLOYMENT_TARGET="$deployment"

mkdir -p target
build_dir=$(mktemp -d "$root/target/swift-prod.XXXXXX")
trap 'rm -rf -- "$build_dir"' EXIT

swiftc -target "$arch-apple-macosx$deployment" -O -module-cache-path "$root/target/swift-module-cache" \
    native/diagnostics.swift -o "$build_dir/diagnostics" \
    -framework Metal -framework SoundAnalysis -framework CoreMedia -framework AVFoundation -framework CoreImage -framework CoreVideo
swiftc -target "$arch-apple-macosx$deployment" -O -emit-library \
    -module-cache-path "$root/target/swift-module-cache" native/preview.swift \
    -o "$build_dir/libMediaPreview.dylib" -framework AppKit -framework AVKit -framework AVFoundation
"${CARGO:-cargo}" build --locked --target "$rust_target" --release --bin photoprism-organizer --target-dir "$root/target"

dist="$root/target/prod"
if [[ "$arch" != "$host_arch" ]]; then
    dist="$dist-$arch"
fi
mkdir -p "$dist/native" "$dist/fixtures"
install -m 644 assets/lucide/LICENSE "$dist/LUCIDE-LICENSE.txt"
install -m 755 "target/$rust_target/release/photoprism-organizer" "$dist/photoprism-organizer"
install -m 755 "$build_dir/diagnostics" "$dist/native/diagnostics"
install -m 755 "$build_dir/libMediaPreview.dylib" "$dist/native/libMediaPreview.dylib"
install -m 644 fixtures/silence.wav "$dist/fixtures/silence.wav"
install -m 644 config.example.toml "$dist/config.example.toml"

app="$dist/Media Label.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/native" "$app/Contents/Resources/fixtures"
install -m 644 "$dist/LUCIDE-LICENSE.txt" "$app/Contents/Resources/LUCIDE-LICENSE.txt"
install -m 644 native/Info.plist "$app/Contents/Info.plist"
install -m 755 "$dist/photoprism-organizer" "$app/Contents/MacOS/photoprism-organizer"
install -m 755 "$dist/native/diagnostics" "$app/Contents/Resources/native/diagnostics"
install -m 755 "$dist/native/libMediaPreview.dylib" "$app/Contents/Resources/native/libMediaPreview.dylib"
install -m 644 "$dist/fixtures/silence.wav" "$app/Contents/Resources/fixtures/silence.wav"
install -m 644 config.example.toml "$app/Contents/Resources/config.example.toml"
whisper_root=${WHISPER_CPP_DIR:-"$HOME/whisper.cpp"}
if [[ "$arch" == "$host_arch" && -x "$whisper_root/build/bin/whisper-cli" ]]; then
    if worker=$(ORGANIZER_ARCH="$arch" "$root/scripts/build-whisper-worker.sh"); then
        install -m 755 "$worker" "$dist/native/"
        install -m 755 "$worker" "$app/Contents/Resources/native/"
    else
        printf 'Using the configured Whisper CLI without a persistent worker.\n' >&2
    fi
fi
for component in "$app/Contents/MacOS/"* "$app/Contents/Resources/native/"*; do
    lipo -verify_arch "$arch" "$component" || { printf 'Missing %s architecture: %s\n' "$arch" "$component" >&2; exit 1; }
done
plutil -lint "$app/Contents/Info.plist"
# Seal resources for a local Finder launch. Distribution signing is separate.
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

printf 'macOS bundle: %s\n' "$app"
printf 'Production build: %s\n' "$dist"
printf 'Run from that directory: ./photoprism-organizer /absolute/path/to/config.toml\n'

if [[ ${1:-} == --launch ]]; then
    /usr/bin/open -n "$app"
fi
