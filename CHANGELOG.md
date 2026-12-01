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
