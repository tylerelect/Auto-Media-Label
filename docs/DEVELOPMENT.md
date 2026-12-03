# Run Media Label on macOS

Open Terminal and paste both lines:

```sh
cd "$HOME/dev/code_git/Auto-Media-Label"
./scripts/launch-dev.sh "$HOME/Library/Application Support/PhotoPrism Organizer/config.toml"
```

Keep the Terminal window open while you use the development app. Quit the app before launching again. The script builds the app and its local Swift helper as needed.

## Setup

- Use macOS 12 or newer, preferably on Apple Silicon. Building requires Xcode Command Line Tools and Rust with `cargo` on your `PATH`.
- Install FFmpeg and FFprobe for media extraction. Transcription also requires Whisper.cpp and its model files.
- The command above uses the same configuration as the Finder app. If it is missing, copy `config.example.toml` there without replacing an existing configuration.
- Set your WebDAV URL and account, select your cached Keychain credential, and choose an existing local output directory. PhotoPrism stays read-only.
- HTTP requires `allow_http = true`. It sends credentials without encryption.
- Without a config argument, the development script looks for `config.toml` in the checkout.

### Local vision model

Leave both model path fields blank to use these files from the checkout:

- `models/Qwen3.5-4B-Q4_K_M.gguf`
- `models/mmproj-Qwen3.5-4B-Q8_0.gguf`

The app looks for `llama-server` on `PATH` and in standard Homebrew locations before checking installed LM Studio backends. To select a specific executable, enter its absolute path in **Options → Application Settings → Vision**. Select **Use Apple Vision only** to skip Qwen and keep its settings.

## Process a test clip

1. Check startup diagnostics. Use **Options** to adjust settings.
2. Open **Stages**, scan the network, and select one recording.
3. Check the stages you need and click **Run**. With no recordings selected, the app processes all discovered recordings.

## Build and open the production app

Quit any running copy of Media Label. From the checkout, run:

```sh
./launch_build_release
```

The launcher builds the Rust release and opens the resulting app bundle. Run `./scripts/build-prod.sh` for a build only.

## Troubleshooting

If Terminal reports `cargo: command not found`, add your Rust toolchain to `PATH`.

This Mac currently has a temporary Rust toolchain and dependency cache. While those folders exist, run these commands before the launcher:

```sh
export PATH="/private/tmp/auto-media-rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
export CARGO_HOME=/private/tmp/auto-media-cargo
```

If Swift reports a module cache path mismatch after moving the checkout, back up the generated cache. Then rerun the launcher.

```sh
cache_backup=$(mktemp -d "$PWD/target/swift-cache-backup.XXXXXX") &&
  mv -- target/swift-module-cache "$cache_backup/"
```
