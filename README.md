# PhotoPrism Organizer 0.3 — reliability and feature expansion

macOS-first Rust/egui desktop application under development. Rust builds and synthetic integration tests now run on Apple Silicon. Production deployment still requires the safety and live-server checks listed below. This repository does not provide a signed installer.

## Implemented source

- Startup dependency checks: FFmpeg/FFprobe, WebDAV, output and free space, Whisper flags/version/model SHA-256 and smoke inference, Metal GPU command, SoundAnalysis initialization and analysis, optional Ollama inventory and optional read-only PhotoPrism API. Stage-specific readiness means an unavailable Whisper model does not block scanning or a verified audio stage. API readiness is separate. User-selected settings are not silently changed.
- Recursive Depth:1 PROPFIND with successful property status, self-collection and child-boundary checks; strict URL/path validation, ETag-based change detection and externally removed-file reporting. Weak/missing ETags conservatively trigger new revisions. Source snapshots are immutable and keyed by source URL plus account. Malformed snapshots fail closed; an explicit recovery scan ignores old snapshots and creates a fresh one without deleting old data or automatically processing media.
- In-memory SQLite for change queries, rebuilt from immutable snapshots; append-only job start/end receipts; interrupted attempts identified on restart. Retry by running the applicable stage; validated manifests are reused. A true persisted queue with automatic resumption is not yet implemented.
- Three explicitly selected input modes: read-only mounted original, retained verified HTTP download cache, or experimental direct WebDAV range streaming. No automatic fallback. Strong-ETag cache entries can be reused after checksum and remote revision checks. Mount identity must be configured correctly by the user; matching length does not prove a mounted file is the remote original.
- Direct streaming binds a random-token HTTP resource on 127.0.0.1 only; upstream uses authenticated GET/HEAD with If-Match, validates response ETag, range, Content-Length and encoding. No full local video copy in direct mode. Requires strong quoted ETag, known positive size and range-capable server. The token is not a WebDAV credential. Input demuxers and protocols are restricted; process network sandboxing is still required to ensure FFmpeg cannot access anything outside the loopback bridge. Requests have a 90-second upstream deadline and bounded socket deadlines; slow connections may fail. The mode is disabled by default. The Rust bridge passes synthetic WebDAV and real FFmpeg integration tests; live PhotoPrism remains unverified.
- Mono 16 kHz PCM16 WAV conversion, no-clobber flags, unique version directories, exact RIFF/RF64 physical container and sample count validation, FFprobe metadata check and complete second decode pass. Compares duration to audio-stream duration when available (not the longer video container duration). Multi-track audio selection currently uses first audio stream. No-audio recordings receive a separate state and are not transcribed; reliable no-audio revisions may be skipped on later attempts unless forced.
- Whisper TXT/SRT, checks for UTF-8, cue numbering, bounds, timing order and whitespace-normalized text agreement; empty results require review. This conservative validation may reject some legitimate CLI formatting variations and does not prove transcription accuracy. Model and settings fingerprints checked before/after processing. Six approved settings categories, additional processor, prompt, VAD, word threshold, regex and grammar controls, initial presets, one-file prefix benchmark (1–600 seconds) with retained outputs and timing. One CLI invocation/model load per file; actual persistent inference worker remains pending.
- SoundAnalysis timestamped results, local Ollama suggestions from transcript excerpt, engine identity fingerprints. Manual local tag review checks current audio/transcript/classification lineage before saving a separate immutable review. Inferred labels are suggestions, not factual proof of emotions or activities.
- Optional read-only PhotoPrism integration: separate Keychain bearer token, HTTPS same-origin API URL, full original streamed through SHA1/SHA256 hashing (no cache created), exact original-relative path and file-hash match, rejects ambiguity and checks audio source hash where available. Saves local proposed label preview; **no PhotoPrism mutation endpoint is implemented**. API server behavior/version must still be tested. Does not yet fetch existing label inventory or apply labels.
- Retained cross-process lock sentinel, no explicit deletion/rename of media or output files, exclusive creation, output checksum manifests, bounded subprocess output, deadlines/cancellation, periodic disk-reserve checks. Job-level failures logged; no output automatically cleaned up. OS-level lock is advisory; OS sandboxing, hard-link and race defenses remain release blockers.

## Build when ready (Mac)

1. macOS 12+ (Apple Silicon recommended), Xcode Command Line Tools, stable Rust from https://rustup.rs/, FFmpeg/FFprobe and a recent Whisper.cpp CLI. If using Homebrew, install tools if available and verify paths. Models are not bundled. Use official GGML models and provide trusted SHA-256 values where available. Missing expected hash means the app records a fingerprint but cannot authenticate the model.
2. From project directory compile the Swift helper to a **new** output filename (do not overwrite an existing helper):

   ```sh
   swiftc -O native/diagnostics.swift -o native/diagnostics -framework Metal -framework SoundAnalysis -framework CoreMedia
   ```

3. Copy `config.example.toml` to a new filename. Set WebDAV folder URL, account, separate existing absolute local output directory and model path. In Keychain Access, create a generic password with configured service and account. Use read-only source credentials; HTTPS preferred. HTTP requires explicit opt-in and exposes credentials and media on the LAN. Do not use the originals volume or alias as the output root. Choose one of the input modes; a mount and direct streaming cannot both be enabled. Direct streaming disabled by default; use only after range compatibility testing. Tool paths may be absolute; relative paths resolve from launch directory. No model auto-install.
4. `cargo check --all-targets`, `cargo test --all-targets`, `cargo run --release -- config.toml`. The committed Cargo.lock pins dependency resolution; use --locked for reproducible builds. Build tooling is outside the running app's no-delete policy.
5. Start with disposable synthetic read-only media. Diagnostics run on launch and after settings changes when explicitly requested. Scan, select one video, extract, transcribe, classify. All automation off by default; enable only after integration tests. Save settings to a new filename and launch with that filename.
6. Optional API preview: configure HTTPS base ending `/api/v1/` on same origin as WebDAV, separate read-scoped bearer token in Keychain (same account, configured separate service), and originals prefix if WebDAV scans a subfolder. Run diagnostics; select one current classified recording, save local review in Classification Review, then run preview. API preview never writes server labels. For direct-streamed audio the original hash was not retained; the preview verifies current ETag and computes hashes then. Server must support GET/ETag and search schema; API is fail-closed. Preview may fail for large originals because full conditional GET has a 90-second deadline.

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

`source-key` is SHA-256 of source URL; original relative path remains in metadata. Physical human-readable mirrored folder layout is still pending. Unique run directories prevent collisions across names/revisions/settings. Invalid/partial outputs are retained. An artifact is only eligible for reuse when manifest identity and file hashes validate. Existing files are not intentionally overwritten, renamed or deleted. Lock files are opened without truncation. No cleanup action. A corrupt v0.2 snapshot is not silently migrated; use recovery scan to create a new v0.3 snapshot if needed. User has not deployed earlier versions.

**Absolute safety limitation:** third-party executables and OS are not sandboxed; source code policy does not equal OS enforcement. Use trusted tools, read-only credentials, and isolated output. Symlink checks do not eliminate all TOCTOU/hard-link threats. Free-space monitoring is not a reservation. Current network I/O can delay cancellation. Process group cancellation may not contain a detached descendant. Do not enable unattended production use until these are verified/fixed.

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

The native test uses synthetic silence, the default local models, and disposable output directories.
It validates transcript artifacts, a separate benchmark, SoundAnalysis classification, and local review.
It does not measure speech recognition accuracy or modify a PhotoPrism server.

Remaining in priority order:
1. Extend synthetic coverage to full API identity preview, hostile filesystem races, interrupted network bodies, large files, and GUI interactions. Verify a real read-only PhotoPrism deployment. The current mock tests cover selected DAV and range failures, not the entire handoff matrix.
2. OS-enforced source read-only access and write constraints for external tools; strengthen root identity, race/hard-link protection and process containment. Test disk pressure, interruption and concurrency.
3. Configurable parallel FFmpeg workers, per-file/overall progress and ETA, durable queue with actual automated restart/resume/retry policies, independently selectable phase prerequisites, scalable paged/virtualized library, better status on corrupt manifests.
4. Test direct streaming against real PhotoPrism, strict range errors, ETag differences, proxies and slow/cancelled transfers; reduce duplicate remote reads and improve retry/backoff. Test exact source identity for mounts.
5. Persistent Whisper model loading and hardware memory testing; full parameter catalog, model-capability checks, reliable GPU/VAD verification, token/speaker timestamps where supported, user presets, benchmark comparison UI and silence/music transcription quality checks.
6. Local vision, audio-label mapping and confidence aggregation, whole-recording semantic coverage, careful apparent emotional tone, startup model generation smoke tests, review history display and scalability. No visual-only path for silent videos yet.
7. Real PhotoPrism API read-back and additive-only label application after explicit confirmation against supported server version. Preserve existing labels/descriptions, never send delete/removal requests. Test permission and concurrency, idempotence and uncertain mutation results. Current API preview is read-only.
8. ARM64/Intel compatibility, native macOS app bundle, helper/dependency installation UX, signing/notarization if needed.

References: https://github.com/ggml-org/whisper.cpp/blob/master/examples/cli/README.md ; https://developer.apple.com/documentation/soundanalysis/ ; https://docs.photoprism.app/user-guide/sync/webdav/ ; https://docs.photoprism.app/developer-guide/api/search/ ; https://docs.photoprism.app/user-guide/search/filters/
