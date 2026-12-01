# PhotoPrism Organizer 0.3 — reliability and feature expansion

macOS-first Rust/egui desktop application under development. Rust builds and synthetic integration tests now run on Apple Silicon. Production deployment still requires the safety and live-server checks listed below. This repository does not provide a signed installer.

## Implemented source

- Startup dependency checks: FFmpeg/FFprobe, WebDAV, output and free space, Whisper model file presence and CLI capabilities from `--help` (hashes and inference are checked during transcription or benchmarking), Metal GPU command, SoundAnalysis initialization and analysis, optional Ollama inventory and optional read-only PhotoPrism API. Stage-specific readiness means an unavailable Whisper model does not block scanning or a verified audio stage. API readiness is separate. User-selected settings are not silently changed.
- Recursive Depth:1 PROPFIND with successful property status, self-collection and child-boundary checks; strict URL/path validation, ETag-based change detection and externally removed-file reporting. Weak/missing ETags conservatively trigger new revisions. Source snapshots are immutable and keyed by source URL plus account. Malformed snapshots fail closed; an explicit recovery scan ignores old snapshots and creates a fresh one without deleting old data or automatically processing media.
- In-memory SQLite for change queries, rebuilt from immutable snapshots; append-only job start/end receipts; interrupted attempts identified on restart. Retry by running the applicable stage; validated manifests are reused. A true persisted queue with automatic resumption is not yet implemented.
- Three explicitly selected input modes: read-only mounted original, retained verified HTTP download cache, or experimental direct WebDAV range streaming. No automatic fallback. Strong-ETag cache entries can be reused after checksum and remote revision checks. Mounted inputs require a strong WebDAV revision and a streamed SHA-256 match before extraction or reuse.
- Direct streaming binds a random-token HTTP resource on 127.0.0.1 only; upstream uses authenticated GET/HEAD with If-Match, validates response ETag, range, Content-Length and encoding. No full local video copy in direct mode. Requires strong quoted ETag, known positive size and range-capable server. The token is not a WebDAV credential. Input demuxers and protocols are restricted; macOS confines FFmpeg outbound connections to the job’s loopback port. Requests have a 90-second upstream deadline and bounded socket deadlines; slow connections may fail. The mode is disabled by default. The Rust bridge passes synthetic WebDAV and real FFmpeg integration tests; live PhotoPrism remains unverified.
- Mono 16 kHz PCM16 WAV conversion, no-clobber flags, unique version directories, exact RIFF/RF64 physical container and sample count validation, FFprobe metadata check and complete second decode pass. Compares duration to audio-stream duration when available (not the longer video container duration). Multi-track audio selection currently uses first audio stream. No-audio recordings receive a separate state and are not transcribed; reliable no-audio revisions may be skipped on later attempts unless forced.
- Whisper TXT/SRT, checks for UTF-8, cue numbering, bounds, timing order and whitespace-normalized text agreement; empty results require review. This conservative validation may reject some legitimate CLI formatting variations and does not prove transcription accuracy. Model and settings fingerprints checked before/after processing. Six approved settings categories, additional processor, prompt, VAD, word threshold, regex and grammar controls, initial presets, one-file prefix benchmark (1–600 seconds) with retained outputs and timing. One CLI invocation/model load per file; actual persistent inference worker remains pending.
- SoundAnalysis timestamped results, local Ollama suggestions from transcript excerpt, engine identity fingerprints. Manual local tag review checks current audio/transcript/classification lineage before saving a separate immutable review. Inferred labels are suggestions, not factual proof of emotions or activities.
- Optional read-only PhotoPrism integration: separate Keychain bearer token, HTTPS same-origin API URL, full original streamed through SHA1/SHA256 hashing (no cache created), exact original-relative path and file-hash match, rejects ambiguity and checks audio source hash where available. Saves local proposed label preview; **no PhotoPrism mutation endpoint is implemented**. API server behavior/version must still be tested. Does not yet fetch existing label inventory or apply labels.
- Retained cross-process lock sentinel, no explicit deletion/rename of media or output files, exclusive creation, output checksum manifests, bounded subprocess output, deadlines/cancellation, periodic disk-reserve checks. Job-level failures logged; no output automatically cleaned up. The lock is advisory. Media tools run with OS-enforced write restrictions, and artifact reads reject symlinks and hard links.

## Build when ready (Mac)

1. macOS 12+ (Apple Silicon recommended), Xcode Command Line Tools, stable Rust from https://rustup.rs/, FFmpeg/FFprobe and a recent Whisper.cpp CLI. If using Homebrew, install tools if available and verify paths. Models are not bundled. Use official GGML models and provide trusted SHA-256 values where available. Missing expected hash means the app records a fingerprint but cannot authenticate the model.
2. Copy `config.example.toml` to a new filename. Set the WebDAV URL, account, local output directory, and model paths. The output directory must already exist and be separate from the originals. Use a read-only credential from Keychain. Enable `use_internet_keychain` to match an existing Internet password by host, port, protocol, WebDAV path, and account. HTTP requires explicit opt-in and sends credentials in plaintext.
3. From the repository root, build and launch the debug app:

   ```sh
   ./scripts/launch-dev.sh config.toml
   ```

   The launcher builds the Swift helper when needed and uses `cargo run --locked`. It defaults to the repository's `config.toml` when no path is given.
4. Build optimized macOS binaries:

   ```sh
   ./scripts/build-prod.sh
   cd target/prod
   ./photoprism-organizer /absolute/path/to/config.toml
   ```

   The output directory contains the app executable, native helper, diagnostic fixture, and example config. Run from that directory so the default relative helper and fixture paths resolve. The build targets the current Mac and does not sign, notarize, or publish an installer. Both scripts expect Cargo and Swift on `PATH`. Set `CARGO` to use a different Cargo executable.

5. Start with disposable synthetic read-only media. Diagnostics run on launch and after settings changes when explicitly requested. Scan, select one video, extract, transcribe, classify. All automation off by default; enable only after integration tests. Save settings to a new filename and launch with that filename.
6. Optional API preview: configure HTTPS base ending `/api/v1/` on same origin as WebDAV, separate read-scoped bearer token in Keychain (same account, configured separate service), and originals prefix if WebDAV scans a subfolder. Run diagnostics; select one current classified recording, save local review in Classification Review, then run preview. API preview reads current labels and records which approved labels are missing in the local report. For direct-streamed audio the original hash was not retained; the preview verifies current ETag and computes hashes then. Server must support GET/ETag, exact file search, and the photo detail endpoint; API is fail-closed. Preview may fail for large originals because full conditional GET has a 90-second deadline.

## Search, progress, and music

- Media Library filters combine filename/path text, folder, extension, date range, file size in MiB, and missing outputs. Filename dates come from patterns such as `20261128_230828000_iOS.mp4`, `VID_2026-11-28.mp4`, or `2026_11_28.mp4`. Unknown sizes and dates fall outside bounded filters. Choose **Select matches** to limit processing to the current results across all pages. Changing a filter does not clear existing selections.
- Scans show the number of videos found while WebDAV enumerates the library. Processing shows separate batch and current-stage bars.
- With Apple SoundAnalysis enabled, **Classification Review → Load selected classification** shows when music was first detected and the approximate intervals. It can read earlier runs that saved sound events. The reported start is the beginning of a classifier window, and confidence is the peak within an interval. Sustained music in two or more distinct detection windows adds `[music]` to a separate TXT/SRT pair during classification. For an older run, use **Save / show transcript with [music]** in the review panel. The generated Whisper files remain available.

## Vision and classification

1. Select a video and choose **Analyze frames**. Apple Vision samples up to six frames, including from direct WebDAV streams.
2. Choose **Classify** to combine saved visual evidence with any available transcript and SoundAnalysis results. Silent videos can use visual evidence alone.
3. Enable **Analyze frames during classification** in **Application settings** to include this step in future classification jobs.
4. Use **Classification Review** to inspect the category, short-form status, suggested tags, and supporting evidence.

Set **Short-form source folder** or **Non-short-form source folder** only for a verified collection. Paths are relative to the scanned WebDAV folder. Enter `.` to trust the entire scanned collection. Leave both blank for a mixed collection. Repeated platform branding and a creator handle can establish short form. Clip length and orientation do not determine it.

For optional multimodal review, use a compatible local Metal build of `llama-server`, the Qwen3.5-4B Q4_K_M GGUF, and its Q8_0 projector. Configure the three paths in **Application settings → Vision**. LFM3-VL-2B and its matching projector can use the same fields for comparison. The app only opens local model files. Apple Vision runs first, and optional inference uses at most three images per clip. The Apple Vision fallback samples four frames when available memory is low. The supervised local process stops after each clip or when its sampled physical footprint reaches 10 GiB. The watchdog measures process memory at intervals.

A visual tag identifies observed content. A piano or organ playing tag also requires visible key interaction that overlaps sustained SoundAnalysis evidence for that instrument. Classifications and evidence remain local.

### Benchmark vision

Analyze and classify each approved video first. Choose **Benchmark vision** with one video selected and a candidate configured. Repeat with the same retained frames and classification for each candidate. The report compares individual images with a contact sheet. Each variant records three process-cold runs, one warm-up, and three warm measurements. The report includes speech/audio, native vision, conditional, and candidate predictions. It records sampled process footprint and startup and inference times.

Run `python3 scripts/score-vision.py /absolute/path/to/manifest.json` to score an approved set. The manifest has a `clips` array. Each clip includes `id`, `expected` with `primary_category`, `sf_status`, and `tags`, and a `reports` array. Each report includes `candidate`, `condition` (`W0`, `W1`, or `W2`), and `path` to the saved benchmark JSON. Supply ground truth and arrange the Whisper workload separately for each condition. Reports describe process-cold runs with uncontrolled disk cache. Combined Apple Vision, Metal, and Whisper memory still requires platform measurement.

## Review and recovery

- Open **Classification Review** for suggested tags, structured sound intervals, raw observations, and searchable original or annotated subtitles.
- Approve or reject locally. The library shows the latest decision for the current classification. Earlier records remain in review history. Optional apparent transcript tone uses cited words and stays local.
- Sound profiles configure onset, continuation, sustained coverage, window count, and merge gaps. Very short recordings cap minimum coverage at half their duration. Confidence measures the classifier's evidence for a sound.
- Annotated exports add sustained music and instrument sounds. `transcript.timeline.json` preserves event times that overlap speech or fall at the end.
- Choose **Pause after current videos** or cancel mid-batch. **Resume batch** loads the latest unfinished batch with matching settings and source revisions.
- Set one to four audio workers for audio-only batches. Inference runs serially. Audio extraction uses the first audio stream.
- **Transcribe** reuses one Whisper model load for up to four eligible WAVs when the CLI advertises multiple inputs and the profile uses one processor. Each WAV gets its own validated output version. Failed groups retry files separately with the same profile.
- Set an optional **Alternate Whisper benchmark profile** to compare two profiles on the same WAV prefix. Provide a TOML file containing the settings from `[whisper_settings]` without that table header.

## Output layout

```
output/
  .organizer.lock                         # persistent sentinel, never removed by app
  scans/<time>-<uuid>.json
  diagnostics/write-probes/<uuid>/probe.txt
  cache/<source-key>/<uuid>/source.video, receipt.json
  audio/<source-key>/<uuid>/audio.wav, source.json, manifest.json
  transcripts/<source-key>/<uuid>/transcript.txt, transcript.srt, whisper.log, manifest.json
  metadata/<source-key>/<uuid>/classification.json, sound-events.jsonl, manifest.json
  jobs/<source-key>/<uuid>/start.json, end.json
  reviews/<source-key>/<uuid>/review.json
  benchmarks/<source-key>/<uuid>/sample.txt, sample.srt, whisper.log, benchmark.json
  sync-previews/<source-key>/<uuid>/preview.json
  logs/<uuid>.json
```

`source-key` is SHA-256 of source URL; original relative path remains in metadata. New media artifacts live under `<stage>/by-source/` with readable path components, collision suffixes, and unique run directories. Legacy hash-only artifacts remain readable. Unique run directories prevent collisions across names/revisions/settings. Invalid/partial outputs are retained. An artifact is only eligible for reuse when manifest identity and file hashes validate. Existing files are not intentionally overwritten, renamed or deleted. Lock files are opened without truncation. No cleanup action. A corrupt v0.2 snapshot is not silently migrated; use recovery scan to create a new v0.3 snapshot if needed. User has not deployed earlier versions.

**Safety limits:** The macOS media sandbox uses the deprecated `/usr/bin/sandbox-exec`. If macOS removes it, media jobs fail until the launcher is replaced. FFmpeg, FFprobe, Whisper, and the native helper may write only their named new artifacts and cannot fork. Direct FFmpeg streaming permits outbound connections only to its loopback port. This is a child-process policy with filesystem write restrictions. Keep the app and credentials on a trusted Mac and use a dedicated output directory. Concurrent path replacement by a process running as the same user remains a risk. Free-space monitoring does not reserve storage. Network reads can delay cancellation.

## macOS app bundle

`./scripts/build-prod.sh` builds the standalone executable and `target/prod/PhotoPrism Organizer.app`. The bundle contains the native helper and the diagnostic WAV. For Finder launches, place a configured copy of `config.example.toml` at `~/Library/Application Support/PhotoPrism Organizer/config.toml`. An explicit config path overrides it.

## Verification and next work

See `TEST_RESULTS.txt`, `CODEX_TEST_HANDOFF.md`, and `CHANGELOG.md` for current evidence and limitations.
The baseline contained 12 passing Rust tests and a Swift Metal compile failure.
The helper now compiles and passes Metal and SoundAnalysis checks on Apple M3 Max.
Rust integration tests exercise WebDAV scanning, conditional ranges, audio extraction, cache reuse, immutable outputs, and recovery records.
The GitHub Actions workflow runs build, regression, media, and native compilation checks on macOS.
Real model tests require a provisioned Mac and run separately from the default suite.

### Whisper defaults

The supplied command remains the reference for defaults:

```sh
for wav in *.wav; do [ -f "$wav" ] || continue; "$HOME/whisper.cpp/build/bin/whisper-cli" -m "$HOME/whisper.cpp/models/ggml-large-v3.bin" -f "$wav" -l en -otxt -osrt -pp -bs 8 -mc 128 -tp 0 -sns --vad -vm "$HOME/whisper.cpp/models/ggml-silero-v6.2.0.bin" -vt 0.35 -vsd 400 -vp 300; done
```

New configurations match the supplied folder command:
English, beam size 8, text context 128, temperature 0, non-speech token suppression, and VAD.
The VAD threshold is 0.35, minimum silence is 400 ms, and speech padding is 300 ms.
TXT, SRT, and progress output remain mandatory for transcription.
The default executable is `$HOME/whisper.cpp/build/bin/whisper-cli`.
The default models are `$HOME/whisper.cpp/models/ggml-large-v3.bin` and `$HOME/whisper.cpp/models/ggml-silero-v6.2.0.bin`.
The application resolves these defaults from HOME; it does not expand shell variables in explicitly configured paths.
Existing saved values override defaults. Missing models fail diagnostics; the app never downloads or substitutes models.
Executable SHA-256 identifies builds without `--version` and detects executable changes between runs.
Metal validation distinguishes the main Whisper backend from Silero's separate CPU backend.

Run additional integration checks with:

```sh
cargo test --locked real_media -- --ignored --nocapture
ORGANIZER_NATIVE_HELPER=/absolute/path/to/diagnostics cargo --config 'profile.test.package.sha2.opt-level=3' test --locked real_native -- --ignored --nocapture
```

For an authenticated collection probe, set `ORGANIZER_LIVE_CONFIG` to a local config and run:

```sh
cargo test --locked live_read_only_webdav_collection_probe -- --ignored
```

The probe issues one depth-zero `PROPFIND`. With a cached Internet password, set `use_internet_keychain = true` and use a source URL without credentials. HTTP sends credentials in plaintext and requires the explicit `allow_http` setting.

The native test uses synthetic silence, the default local models, and disposable output directories.
It validates transcript artifacts, a separate benchmark, SoundAnalysis classification, and local review.
It does not measure speech recognition accuracy or modify a PhotoPrism server.

Remaining in priority order:
1. Verify the authenticated live PhotoPrism API preview. Expand race, interrupted download, large-file, and GUI tests. The synthetic suite covers complete read-only label preview and selected DAV/range failures.
2. Strengthen path race protection for the app’s own filesystem operations. Verify behavior under disk pressure and concurrent hostile changes.
3. Configurable parallel FFmpeg workers, durable queue with actual automated restart/resume/retry policies, independently selectable phase prerequisites, better status on corrupt manifests. The library now shows 50 rows per page and reports batch progress and estimated time.
4. Test direct streaming against real PhotoPrism, strict range errors, ETag differences, proxies and slow/cancelled transfers; reduce duplicate remote reads and improve retry/backoff. Mounted input identity now requires a full hash match.
5. Whisper model reuse across separate jobs and hardware memory testing; full parameter catalog, model-capability checks, reliable GPU/VAD verification, token/speaker timestamps where supported, user presets, benchmark comparison UI and silence/music transcription quality checks.
6. Local vision, audio-label mapping and confidence aggregation, whole-recording semantic coverage, careful apparent emotional tone, startup model generation smoke tests, review history display and scalability. No visual-only path for silent videos yet.
7. PhotoPrism label read-back is available in the local preview. PhotoPrism write-back is outside the current read-only scope.
8. ARM64/Intel compatibility, native macOS app bundle, helper/dependency installation UX, signing/notarization if needed.

References: https://github.com/ggml-org/whisper.cpp/blob/master/examples/cli/README.md ; https://developer.apple.com/documentation/soundanalysis/ ; https://docs.photoprism.app/user-guide/sync/webdav/ ; https://docs.photoprism.app/developer-guide/api/search/ ; https://docs.photoprism.app/user-guide/search/filters/
