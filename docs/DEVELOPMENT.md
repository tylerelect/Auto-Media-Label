<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.

> **2026-12-04 round 4:** Cancellation-aware WebDAV transport and per-attempt retained-storage observations implemented in source; new Rust tests not run. No priority release gate accepted. See [round 4 audit](DEVELOPMENT_ROUND4_AUDIT.md) and current `TEST_RESULTS.txt`. Previous results below are historical.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# Next development session

> **2026-12-04 development status (unverified):** Partial source handoff: Rust toolchain and macOS runtime absent in this session; follow the current audit for tests, safety hold and next development steps. [Current implementation audit](IMPLEMENTATION_AUDIT_2026-12-04.md).


Read [PRIORITY_HANDOFF.md](PRIORITY_HANDOFF.md) for prioritized missing features and acceptance tests. The installation instructions below remain applicable to the existing code; proposed features are not shipped by this documentation change.

# Media Label v0.4.4 — build, install and run on macOS

This is a full source checkout, not a compiled installer. Build once on your Mac,
then install **Media Label.app** in Applications and launch it normally from Finder,
Spotlight or the Dock. Terminal does not need to remain open for the installed app.
The app remains local, with read-only PhotoPrism access. No models are downloaded by
Media Label. The current source has not yet been compiled or runtime-tested on macOS.

## 1. First-time setup (Apple Silicon)

Open Terminal. Install the Xcode Command Line Tools if not already present:

```sh
xcode-select --install
```

After the installer finishes, confirm the tools are available:

```sh
xcode-select -p
swiftc --version
uname -m
```

On an Apple Silicon Mac, use a native `arm64` Terminal rather than Rosetta.
Install Rust using the official instructions at https://rustup.rs/ if needed. In a
new Terminal, verify Cargo and the native target:

```sh
source "$HOME/.cargo/env"
rustup target add aarch64-apple-darwin
cargo --version
```

If Homebrew is installed, install FFmpeg and CMake (CMake is needed to build
whisper.cpp, not to run Apple Vision):

```sh
brew install ffmpeg cmake
ffmpeg -version
ffprobe -version
```

Homebrew setup, if needed: https://brew.sh/. Build commands require network access
for missing build dependencies. Inference itself does not require cloud services.
macOS deployment target is 12.0; use a recent compatible Apple SDK. Do not run the
app or its build scripts as root.

## 2. Locate the checkout

Extract the source ZIP. Open Terminal and `cd` to the extracted project folder.
For the existing development checkout, for example:

```sh
cd "$HOME/dev/code_git/Auto-Media-Label"
```

Use your actual path if different. Verify the project before building:

```sh
head -n 5 Cargo.toml
ls scripts/build-prod.sh native/diagnostics.swift
```

Cargo.toml should report `version = "0.4.4"`. Preserve existing configuration,
model files, and exported data when updating the checkout.

## 3. Prepare full functionality

| Feature | Required local components |
|---|---|
| Library discovery | PhotoPrism read-only WebDAV account and macOS Keychain credential |
| Extract WAV | FFmpeg, FFprobe |
| Transcribe | FFmpeg, compatible whisper.cpp CLI, local Whisper and configured VAD model |
| Analyze selected frames | Bundled Swift helper, Apple Vision; optional local Qwen |
| Text from Video | Bundled Swift helper, Apple Vision, FFmpeg/FFprobe fallback |
| Classify | Available saved evidence; Apple SoundAnalysis for sound cues if enabled |

Apple Vision and SoundAnalysis are native frameworks. No separate OCR model or
MLX installation is necessary. Missing optional components should be diagnosed
per stage rather than requiring all models for OCR-only use.

### Whisper.cpp

If your existing Whisper installation works, keep it. Otherwise, provision a
compatible whisper.cpp checkout from https://github.com/ggml-org/whisper.cpp.
For a checkout at `$HOME/whisper.cpp`, the usual source build commands are:

```sh
cd "$HOME/whisper.cpp"
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DGGML_METAL=ON
cmake --build build --config Release -j
"$HOME/whisper.cpp/build/bin/whisper-cli" --help
```

The app expects these files by default:

- `$HOME/whisper.cpp/build/bin/whisper-cli`
- `$HOME/whisper.cpp/models/ggml-large-v3.bin`
- `$HOME/whisper.cpp/models/ggml-silero-v6.2.0.bin`

Obtain model files explicitly from the upstream project or your trusted existing
copies. Choose the model paths in Options if they differ. The current app uses
16 kHz, mono, PCM16 WAV for Whisper, irrespective of audio formats supported by a
particular CLI build. The production script attempts to bundle the persistent
Whisper worker only for its supported CLI source revision; other builds use the
configured CLI. The worker relies on external local Whisper libraries: retain
that installation at its existing path. This is not a self-contained Whisper
redistribution.

### Optional Qwen local vision

Journal classification works best after **Transcribe** and **Analyze selected frames**. Local vision uses a bounded set of timestamped speech cues near the frame times and records the transcript run ID. Regenerating the transcript invalidates affected vision results. Rerun frame analysis and classification to use the new evidence. See [pilot validation](PILOT_VALIDATION.md) for tested cases and remaining limits.

Provide compatible local `llama-server`, model and projector paths under
**Options → Application Settings → Vision**. With both model paths blank, the app
first looks for `Qwen3.5-4B-Q4_K_M.gguf` and `mmproj-Qwen3.5-4B-Q8_0.gguf` in
`~/Library/Application Support/PhotoPrism Organizer/models/`. It then checks
`models/` in the original build checkout for compatibility. Place both files
in the first folder to keep defaults working after moving the checkout, or set
explicit absolute paths. Select
**Use Apple Vision only** if Qwen is not provisioned. No model files are bundled.

## 4. Create or reuse the Finder configuration

Return to the project folder. The production bundle reads this exact file by
default:

```text
~/Library/Application Support/PhotoPrism Organizer/config.toml
```

The directory name is intentionally unchanged from the original application.
Create the directory and copy a template only if a config does not exist:

```sh
config_dir="$HOME/Library/Application Support/PhotoPrism Organizer"
mkdir -p "$config_dir"
if [ ! -e "$config_dir/config.toml" ]; then
    cp -n config.example.toml "$config_dir/config.toml"
fi
open -e "$config_dir/config.toml"
```

Set `source` to your actual WebDAV originals folder URL, `username` to your
read-only account, and `output` to an existing absolute output directory. Create
the directory separately if needed. Prefer HTTPS; `allow_http = true` permits
unencrypted credentials and should only be considered on a trusted LAN. Do not
embed credentials in the URL or TOML. In Keychain Access, use the existing matching
Internet password or a generic password item whose service and account match
`keychain_service` (default `PhotoPrism Organizer WebDAV`) and `username`.

Set FFmpeg, FFprobe, Whisper and model paths explicitly if diagnostics cannot find
them. For Finder, absolute paths are safest (typical Apple Silicon Homebrew
paths: `/opt/homebrew/bin/ffmpeg`, `/opt/homebrew/bin/ffprobe`). Do not use literal
`~` or `$HOME` in TOML path values. Leave `native_helper = "native/diagnostics"`
and `fixture = "fixtures/silence.wav"` to resolve the packaged resources on launch.
If an older config has absolute paths into a previous checkout, review them.

The Settings **Save configuration** action updates the active configuration and preserves the previous file as a separate backup. **Export configuration copy** creates a separate file for an alternate launch. The oMLX API key is read from the matching local oMLX settings or the OMLX_API_KEY environment variable; it is not written to Media Label TOML.

### Output folders, storage rollover and resuming existing processing

All saved media artifacts, retained download caches, job receipts, discovery snapshots,
review decisions, Whisper presets, logs and derived search indexes live under the
registered output folders. With no overflow configured, they live under the primary `output` folder. Models and the application configuration remain separate.
Choose a dedicated export folder outside PhotoPrism originals. Do not make the
PhotoPrism originals share writable by the application.

**Local disk:** create `~/Movies/Auto-Media-Label Output` in Finder (or choose any
existing separate absolute directory). In Options → Storage, choose
Local / other storage, then Use local default path or enter the existing folder.

**NAS (SMB):** Finder → Go → Connect to Server (Cmd+K), connect to your existing
`smb://<nas>/<exports-share>`, then create a dedicated Media Label folder on the
share. In Options, set Output root to the actual Finder-mounted path (e.g.
`/Volumes/MediaExports/Media Label`) and choose Require SMB share. Equivalently:

```toml
output = "/Volumes/MediaExports/Media Label"
output_require_smb = true
```

The SMB guard checks the mounted filesystem at job startup and rejects a local
mountpoint left behind by a disconnected share. It does not connect, mount or
repair shares automatically. Run Diagnostics to check space, read/write and locking.
Do not disconnect the NAS during processing; interrupted runs remain incomplete.
Keep the same output root for the same library. Use separate read-only source and
writable output shares. When changing roots, quit Media Label and **copy** the
whole existing root (including `scans`, `jobs`, manifests and indexes) to the new
folder, preserving its directory structure. Keep the original as a backup. Select
the new root, run Diagnostics and Results; if no snapshot exists,
use Library (no processing). Automatic rollover is available for explicitly registered overflow folders in Options → Storage. See the [UI guide](UI_GUIDE.md#storage-and-automatic-rollover) for registration, capacity checks and retry. Existing data is retained; validated partial artifacts may be copied to the selected destination.
The app's existing config save policy is unchanged; save a new config and follow
the Finder default configuration steps above to persist the chosen folder.

Library → Processing offers All, Unprocessed, Partial and All stages saved.
Select unfinished selects only incomplete matching videos. Saved results are
validated by media key/revision, checksums and dependency lineage off the UI thread.
Dimmed stage tiles indicate all selected videos have a saved result or known
no-audio N/A. This is not a guarantee that current model/settings fingerprints
match. Run rechecks compatibility; Create a new version forces a rerun. No
selection still means all discovered videos, regardless of filters. Older OCR
inside vision/ is searchable without a rerun, but new Text from Video exports
are required for the modern CSV/interval schema. The app currently discovers
videos, not standalone images.

Whisper Configuration → Custom presets saves or loads named TOML profiles in
`whisper-presets/` under the same output root. Existing names cannot be overwritten.
Apple Vision only preserves Qwen paths while skipping local multimodal inference.
When server is blank, PATH and Homebrew take priority over installed compatible
LM Studio backends; the app selects the highest numeric backend version. Qwen
requires a compatible `--image-min-tokens` option, uses 1024 minimum image tokens,
and instructs the model to abstain on ambiguous frames. Older model fingerprints
are invalidated without deleting their artifacts.

## 5. Build the complete release application

From the project directory, quit any existing instance of Media Label, then run:

```sh
./scripts/build-prod.sh
```

This compiles the optimized Rust release and Swift diagnostic/OCR helper, creates
the bundle, and checks executable architectures and the Info.plist. Expected
bundle location on native Apple Silicon:

```text
target/prod/Media Label.app
```

To build and launch in one step instead:

```sh
./launch_build_release
```

The release launcher adds common tool locations to PATH and calls
`build-prod.sh --launch`. It launches the build in `target/prod`, not an older
installed copy. The app bundle includes its own native helper and diagnostic
fixture; FFmpeg, Whisper, local libraries and model files stay external.

## 6. Install in Applications (normal everyday use)

From the checkout, open the folder containing the built app:

```sh
open target/prod
```

In Finder, drag **Media Label.app** into **Applications**. If an older version is
installed, quit it first and move that old bundle to a separate backup location
before copying the new one. Use Finder's authorization prompt if necessary; do
not grant unnecessary privileges to Media Label itself.

Alternatively, to copy a fresh installation from Terminal without replacing an
existing bundle, run:

```sh
if [ -e '/Applications/Media Label.app' ]; then
    printf '%s\n' 'An app already exists. Quit it and back it up in Finder first.'
else
    ditto 'target/prod/Media Label.app' '/Applications/Media Label.app'
fi
```

After installing, double-click it in Applications or run:

```sh
open '/Applications/Media Label.app'
```

Pin it to the Dock if desired. You no longer need a Terminal window or `cargo run`
for daily use. Do not delete external models or runtime libraries. Your config,
Keychain credential and selected output folder are outside the app bundle and
should be retained when upgrading.

The build seals the bundle with an ad hoc signature for personal local use.
Public distribution requires a Developer ID signature and notarization.
Do not disable Gatekeeper or remove quarantine recursively. Inspect the source and
use a trusted locally built copy; for distribution, use the existing signing
script with a valid Developer ID and notarization profile. The current build
script does not perform Developer ID signing automatically.

## 7. First launch and verify all stages

1. Open **Options** and inspect startup diagnostics; refresh them after changing
   tool paths. Verify the WebDAV connection, output permissions, native helper and
   only the optional model/runtime components you plan to use.
2. Open **Stages** and **Library**. Select a single known video.
   Use **Estimate storage** on up to 32 selected videos to read bounded duration
   metadata without processing or creating source cache files. Weak or absent
   revisions and unsupported container layouts may leave estimates unknown.
   WAV payload and OCR slots are estimates; total output and scratch need a pilot.
   With no selection, Run requires explicit confirmation for the entire library.
3. Choose **Extract WAV** and **Transcribe**, or opt into **Include required WAV**.
   Verify the WAV and original Whisper TXT/SRT locally. Silent clips cannot be
   transcribed; independent visual stages may still run.
4. Choose **Analyze selected frames** for sparse visual evidence, and **Text from
   Video** for optional per-second OCR. OCR does not require WAV or Qwen. Fixed-rate
   samples can miss short flashes of text. For direct streaming, strong ETag and
   validated byte ranges are required; cached or mounted mode is an alternative.
5. Open **Examples** to inspect synthetic and selected-video output plans, paths,
   file descriptions and validated saved runs. Its controls are previews, not jobs.
6. Search for a known visible phrase and inspect **Text & timeline**. Speech, OCR
   and SoundAnalysis evidence are distinct. Review classification suggestions
   locally. No PhotoPrism mutation is intended.
7. Close the app, reopen the Applications copy, and repeat diagnostics to verify
   that Finder launches work independently of the development working directory.

## 8. Development, rebuilds and troubleshooting

To run the debug build using the same config as the Finder application:

```sh
./scripts/launch-dev.sh "$HOME/Library/Application Support/PhotoPrism Organizer/config.toml"
```

Keep Terminal open for this mode. An explicit config path overrides the default;
without one the development launcher reads `config.toml` from the checkout.

After editing code, rebuild the release with `./scripts/build-prod.sh`, quit the
installed copy, and back up/replace the Applications bundle. Building a new bundle
in `target/prod` does not automatically update the installed copy.

- **Cargo missing:** install Rust or add `$HOME/.cargo/bin` to PATH. The older
  development checkout mentioned a temporary Rust toolchain under `/private/tmp`;
  those directories may disappear. Prefer a durable Rust installation.
- **Swift module cache path mismatch after moving checkout:** move the generated
  `target/swift-module-cache` folder to a backup location and rebuild. Do not
  remove saved artifacts or configuration.
- **Missing model or worker libraries:** verify absolute paths and keep the local
  whisper.cpp build. `otool -L` and `otool -l` on the bundled worker show loaded
  libraries and search paths. A library built for a newer macOS can fail even
  when the application deployment target is older. The worker build selects the
  highest minimum deployment version declared by its local link inputs. Build
  those dependencies for the oldest macOS you support. FFmpeg and FFprobe are
  external tools.
- **App fails from Finder but works from Terminal:** check the Finder config path,
  absolute executable/model paths, and Keychain permissions. Use the command below
  to see startup output without changing the bundle:

  ```sh
  '/Applications/Media Label.app/Contents/MacOS/photoprism-organizer' \
      "$HOME/Library/Application Support/PhotoPrism Organizer/config.toml"
  ```

- **Unsupported or corrupt video:** check FFmpeg/FFprobe and diagnostics; Apple
  native decoding falls back to FFmpeg where supported. Do not alter originals.
- **macOS sandbox unavailable:** media stages fail closed when required sandbox
  tooling is missing. Do not disable the sandbox to bypass errors.

## 9. Verification before considering a release finished

From the checkout on macOS, run `cargo test --locked` and the native checks in
`CODEX_TEST_HANDOFF.md`. See `docs/SOURCE_AUDIT_v0.4.3.md` for outstanding OCR
accuracy, performance, and runtime verification. Test the actual installed bundle,
not just the debug executable. A successful ZIP or shell syntax check is not proof
that the full application builds or runs.


**Next implementation (proposed, not current behavior):** see [Video/Image OCR and tagging design](VIDEO_IMAGE_OCR_AND_TAGGING.md) for the authoritative configurable frame extraction, tag-first workflow, UI order, and file modification map. See the priority handoff for storage and thermal gates.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)


## OCR pilot follow-up (2026-12-16)

Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other stage artifacts validated; categories remained Unknown. See [detailed pilot output](PILOT_VALIDATION.md). Real-video OCR acceptance remains open.

### Still-image metadata classification

Rebuild the native helper with Rust when changing `native/diagnostics.swift`. The Classify stage for still images reads metadata with `image-metadata <image>` and writes independently validated classification outputs. Dimensions are available after verified image inspection, not in standard DAV listings. For regression use the helper path from the current build and run `ORGANIZER_NATIVE_HELPER="$PWD/target/prod/native/diagnostics" cargo test --locked real_still_screenshot_metadata_reuse_and_search -- --ignored --nocapture --test-threads=1`. The test uses synthetic PNGs and loopback WebDAV only. See [rules](VIDEO_IMAGE_OCR_AND_TAGGING.md#standalone-screenshot-dimension-rule--2026-12-17).

### Library performance benchmark

Run `cargo test --locked benchmark_library_json_and_diff -- --ignored --nocapture --test-threads=1`. The test creates 6,269 synthetic media records and compares the original unbuffered parser and SQLite change count against buffered parsing and hash maps. It reports the median of three runs and checks that both implementations return identical results. This is an operation-level debug benchmark, not an inference or end-to-end throughput measurement. Cache-backed stage preparation now passes the SHA-256 already checked during cache lookup through to the caller. UI compatibility checks reuse the records validated for that row within one refresh. Actual execution revalidates source and artifacts independently.
