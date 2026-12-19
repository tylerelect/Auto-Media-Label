<!-- current-pilot-status -->
> **Current status (2026-12-16):** Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other artifacts validated; both categories were Unknown. Earlier results below may describe historical runs. [Pilot output](docs/PILOT_VALIDATION.md) · [Next work](docs/DEVELOPMENT_CHECKPOINT.md).

## Unreleased macOS development continuation

- Repair async WebDAV runtime entry and keyboard/accessibility dispatch for stage controls.
- Add explicit bounded storage metadata probes, OCR search filters, and child capacity reservations.
- Interrupt unsafe thermal units and retry from a fresh run after cooling; seal the local ARM64 bundle.
- Verify synthetic native OCR, Whisper grouping, and a Qwen blank-frame smoke.
- Add Food and SF – food review suggestions from saved OCR. Add Facetime/Call and Meeting as non-SF categories.
- Give local vision timestamped transcript excerpts near selected frames. Recognize firsthand observations and stationary diaries, and preserve specific journal evidence when a separate speech chunk is generic.
- Complete an eight-clip development pilot. See [pilot validation](docs/PILOT_VALIDATION.md). Release gates remain open.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](docs/DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](docs/CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.

> **2026-12-04 round 4:** Cancellation-aware WebDAV transport and per-attempt retained-storage observations implemented in source; new Rust tests not run. No priority release gate accepted. See [round 4 audit](docs/DEVELOPMENT_ROUND4_AUDIT.md) and current `TEST_RESULTS.txt`. Previous results below are historical.


> **2026-12-04 round 3 development status:** See [current implementation audit](docs/DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](docs/DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# v0.4.4 — Codex parity, saved-results workflow and SMB output

> **2026-12-04 development status (unverified):** Unreleased development changes (version remains 0.4.4): partial storage forecast and mount guards, shared thermal controller, classification-before-OCR, configurable timestamped OCR, four tabs and Options navigation. Automatic processing held at discovery-only pending safety acceptance. [Current implementation audit](docs/IMPLEMENTATION_AUDIT_2026-12-04.md).


- Restore named Whisper presets, Apple Vision-only mode, PATH-first LM Studio discovery, 1024 image-token requirement, abstention prompt, and model fingerprint invalidation.
- Search validated legacy Vision OCR at scheduled timestamps when no modern OCR is valid; preserve old outputs.
- Validate library artifact status off the UI thread; add progress filters, select unfinished and dimmed saved-stage counts.
- Central output root supports local storage or explicitly required SMB mount; guard disconnected mountpoints at job startup.
- Preserve read-only PhotoPrism and independent OCR. New regression tests written; Rust and native macOS verification remain open.

# v0.4.3 — macOS installation documentation refresh

- Restored the release launcher and optional `build-prod.sh --launch` from the separately supplied v0.3 checkout, preserving v0.4.3 native framework linkage.
- Added `docs/DEVELOPMENT.md` with full setup, production bundle installation, Finder launches, safe upgrades, external dependencies, and verification steps. No Rust or Swift implementation changes. Build remains unverified on macOS.

# v0.4.3 — OCR efficiency and cross-module audit (source update)

- Persistent Apple Vision fallback worker (protocol 2); direct decoded-buffer native OCR, reused encoder/requests, bounded autoreleases and removal of unused FFmpeg showinfo checksums.
- Harmonized observed-frame boundaries; explicit estimated versus WAV-relative audio timing; original transcripts remain unchanged.
- Corrected legacy queue resume, no-audio receipt identity, canceled Whisper result handling, legacy sound event parsing, classification review lineage and OCR-only duration.
- Examples mirrors the five-stage header and independent WAV/force options, with no Run actions; preserves global cancellation and stops preview verification on tab exit. Options and Whisper controls preserved.
- Added source comments, audit notes and native worker/UI regressions. External FFmpeg fixture tests and syntax checks passed; Mac compilation, UI, actual OCR and performance testing remain deferred. See `docs/SOURCE_AUDIT_v0.4.3.md`.

# v0.4.2 — Reuse prediction and bounded streaming OCR (source update)

- Examples compares shared execution fingerprints and current validated prerequisite lineage, honors force and WAV planning, and inventories verified files plus bounded unvalidated extra files. Compatibility remains conditional on source and runtime readiness.
- OCR fallback uses one sequential FFmpeg decoding pass per attempt, paired integer presentation timestamps and bounded BGRA pipes to the native Vision helper. No retained fallback PNGs. VideoToolbox is attempted before software retry. Full-resolution raw transfer may be expensive; dynamic frame layouts and frames over 128 MiB fail closed.
- WebDAV bridge buffers verified conditional range chunks before forwarding them; slow OCR backpressure no longer consumes the upstream request timeout. No original media cache in direct mode.
- Fixed inconsistent reuse of older matching artifact versions, stale Examples results when jobs start, stale classification lineage, and independent OCR being skipped after unrelated stage errors. Updated source/tool fingerprints and cache verification.
- Synthetic FFmpeg transport smoke tests passed on Linux for MP4, MKV, subsecond, VFR and verified rotated MOV. Swift syntax and shell syntax checked. Rust compilation, Mac runtime and acceleration measurements not performed; UI skill compliance review intentionally excluded.

# v0.4.1 — Local export verification and decoder extensions (source update)

- Examples can explicitly verify saved export manifests and hashes on a background worker, displaying actual paths and committed filenames. Verification is local only, cancellable, and does not promise compatibility with current settings.
- Direct OCR uses the existing read-only strong-ETag range bridge and sandboxed FFprobe/FFmpeg. No implicit full-video cache. Native Vision still handles OCR.
- FFmpeg attempts VideoToolbox decoding, then retries in a distinct output directory with software decoding if necessary; subsequent batches use software after a failed hardware attempt. Requested hardware success is not proof of hardware utilization.
- Updated integration test expectations for streaming OCR. Compilation and Mac execution remain deferred. Intermediate images, repeated decoding passes, and exact reuse prediction remain open.

# v0.4 — Examples and stage planning (source update)

- Shared core artifact inventory used by stage commits, validation and preview.
- Opt-in WAV dependency planning, including manual/automatic jobs and preview; saved queue plans retain resolved stages.
- Selected-library projected paths, support-file inventory and force/reuse explanation.
- Source only; compilation, native testing and UI skill compliance review not performed.

# v0.3 — Examples preview (source update)

- Add an Examples ribbon with independent stage checkboxes and no Run actions.
- Preview real mirrored folder conventions and conditional artifacts for three synthetic video cases; copy projected paths without touching media.
- Clarify validated WAV prerequisites in the Stages ribbon; retain existing execution semantics.
- Add `docs/FUTURE_DEVELOPMENT.md` for shared dependency planning, real-media preview, and remaining validation.
- Rust compilation and macOS UI validation not performed for this update.

# v0.3 — per-second OCR (source implementation)

- Add optional Text from Video, separate from selected-frame Vision/Qwen.
- Sample accurate local Vision OCR at 1 Hz, with native sequential decoding and FFmpeg fallback.
- Add immutable OCR artifacts, literal/corrected candidate search, and independently filtered evidence timeline.
- Add refresh controls and user-supplied Lucide refresh icon.
- Add synthetic fixture generation and regression tests; macOS build/test still required.

# v0.3 Whisper batch reuse

- Reuse a single Whisper model load for up to four WAVs in compatible transcription-only batches.
- Keep per-file output validation, version history, progress, cancellation, and isolated retries.

# v0.3 review, batch recovery, and packaging

- Stream validated sound detections and preserve the native classifier inventory, coverage, and configurable thresholds.
- Keep timestamped annotation timelines and separate original and annotated subtitles. Add local review history and rejection.
- Save new media runs in mirrored output folders and read existing hash-based versions.
- Pause and resume durable batches, retry transient HTTP failures, and bound audio-only extraction concurrency.
- Compare Whisper profiles on the same WAV prefix and package a macOS app bundle.

# v0.3 vision and classification

- Sample timestamped video frames through direct WebDAV or verified local inputs.
- Run Apple Vision first and optionally review up to three selected frames with a local multimodal model.
- Combine visual, transcript, and SoundAnalysis evidence for the journal and short-form taxonomy.
- Benchmark individual frames and contact sheets and score predictions against an approved clip manifest.

# v0.3 read-only deployment follow-up

- Constrained FFmpeg, FFprobe, Whisper, and the Swift helper with macOS sandbox rules.
- Limited child writes to their named new artifacts and streaming connections to the job’s loopback port.
- Made new run directories private and rejected linked lock files and artifacts.
- Verified mounted originals byte-for-byte by SHA-256 against the current WebDAV revision.
- Compared approved local labels with current PhotoPrism labels in a read-only local preview.
- Added explicit support for exact-match cached Internet passwords for WebDAV.
- Added library pagination, per-file row updates, batch progress, and estimated time remaining.
- Covered truncated downloads, sandbox denials, mount identity, and PhotoPrism label read-back with synthetic tests.

# v0.3 implementation and verification follow-up

- Applied the requested Whisper defaults, including large-v3 and Silero v6.2.0 paths, English, beam 8, context 128, and VAD settings.
- Replaced mandatory `--version` with advertised capability checks and executable SHA-256 identification.
- Distinguished Whisper Metal selection from CPU-only VAD backend messages.
- Fixed Swift Metal buffer filling for the current SDK.
- Killed owned subprocess groups on failure even when the direct child already exited.
- Rejected inconsistent RF64 sample counts and missing length sentinels.
- Added synthetic Rust WebDAV, range bridge, pipeline, recovery, and transcription regression tests.
- Added explicit real FFmpeg and local Whisper/SoundAnalysis integration tests.
- Generated Cargo.lock, formatted Rust, and added a macOS CI workflow.
- Preserved existing .gitignore entries and added generated Rust/native build exclusions.

The production safety and live-server limitations in README.md remain open.

# v0.3 changes

This is a source revision, not a verified Rust build.

- Hardened WebDAV collection, child path, percent-encoding, ETag, duplicate path and length checks. Added strong-revision cache receipts and optional conditional range bridge.
- Added physical RIFF/RF64 container checks, restricted media protocols, source-audio duration comparison, no-audio status and skip for known reliable no-audio revisions.
- Added append-only job attempt/outcome receipts, per-file remote verification failure handling, explicit scan recovery and account-specific snapshots, output advisory lock, bounded subprocess I/O/cancellation and disk guard.
- Added independent audio, transcript and classification readiness; invalidate settings snapshot and selection when config changes.
- Added stronger TXT/SRT consistency checks, extra Whisper CLI settings, separated prefix benchmark and current lineage checks for tag reviews.
- Added manual local tag review, helper and Ollama model fingerprinting, read-only PhotoPrism exact path/hash identity preview and API startup diagnostic.
- Added external range streaming, RF64, truncated WAV, no-audio and locking tests, additional Rust unit tests (not executed), CI and Codex handoff.

Decisions: direct streaming opt-in; API preview HTTPS same origin and read-only, no label changes; no automatic cleanup; retained hash-keyed directories; no automatic restart of interrupted job (re-run stage to reuse committed artifacts). No compiled product or live server verification. Earlier artifacts are not modified by this source revision; v0.2 snapshots need a recovery scan if encountered.

## Unreleased audit fixes

- Check saved-stage compatibility and output-root identity, and support independent automatic OCR and vision.
- Support a durable local model folder and synthetic OCR fixtures without FFmpeg drawtext.

Developer navigation: [Session instructions](AGENTS.md) · [Current work queue](docs/DEVELOPMENT_CHECKPOINT.md)


## OCR pilot follow-up (2026-12-16)

Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other stage artifacts validated; categories remained Unknown. See [detailed pilot output](docs/PILOT_VALIDATION.md). Real-video OCR acceptance remains open.

### 2026-12-17 — Screenshot detection

- Added metadata-only still-image classification with exact 1206 × 2622 and landscape matching, explicit screenshot metadata and camera-conflict abstention.
- Added searchable provisional screenshot tags, independent artifact reuse, and still-image classification stage preview and storage budgeting.

### 2026-12-17 — Performance

- Buffered manifest and snapshot JSON reads, replaced temporary SQLite scan comparisons with hash maps, and reused validated artifacts during library row construction.
- Eliminated redundant full-file hashing after cache verification while retaining revision checks and artifact validation.

### 2026-12-19 — Library navigation

- Show WebDAV originals, mounted source and output folders with native folder selection and Finder/copy actions.
- Filter discovered folders directly, select by filename, and inspect each saved stage and actual validated output directory.
