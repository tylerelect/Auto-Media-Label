#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd -- "$root"

if [[ "$(uname -s)" != Darwin ]]; then
    printf 'The production build requires macOS and the Apple Swift toolchain.\n' >&2
    exit 1
fi

mkdir -p target
build_dir=$(mktemp -d "$root/target/swift-prod.XXXXXX")
trap 'rm -rf -- "$build_dir"' EXIT

swiftc -O -module-cache-path "$root/target/swift-module-cache" \
    native/diagnostics.swift -o "$build_dir/diagnostics" \
    -framework Metal -framework SoundAnalysis -framework CoreMedia
"${CARGO:-cargo}" build --locked --release --bin photoprism-organizer --target-dir "$root/target"

dist="$root/target/prod"
mkdir -p "$dist/native" "$dist/fixtures"
install -m 755 target/release/photoprism-organizer "$dist/photoprism-organizer"
install -m 755 "$build_dir/diagnostics" "$dist/native/diagnostics"
install -m 644 fixtures/silence.wav "$dist/fixtures/silence.wav"
install -m 644 config.example.toml "$dist/config.example.toml"

app="$dist/PhotoPrism Organizer.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/native" "$app/Contents/Resources/fixtures"
install -m 644 native/Info.plist "$app/Contents/Info.plist"
install -m 755 "$dist/photoprism-organizer" "$app/Contents/MacOS/photoprism-organizer"
install -m 755 "$dist/native/diagnostics" "$app/Contents/Resources/native/diagnostics"
install -m 644 "$dist/fixtures/silence.wav" "$app/Contents/Resources/fixtures/silence.wav"
install -m 644 config.example.toml "$app/Contents/Resources/config.example.toml"
plutil -lint "$app/Contents/Info.plist"

printf 'macOS bundle: %s\n' "$app"
printf 'Production build: %s\n' "$dist"
printf 'Run from that directory: ./photoprism-organizer /absolute/path/to/config.toml\n'
