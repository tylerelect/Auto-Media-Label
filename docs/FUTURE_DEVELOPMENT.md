<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> **Current queue:** [Development checkpoint](DEVELOPMENT_CHECKPOINT.md#current-work-queue). Start with the classifier regression; the [pilot](PILOT_VALIDATION.md) records 5/8 current matches. Historical plans below retain their original requirements.

> **Current open gates:** Use the [requirements matrix](REQUIREMENTS_TRACEABILITY.md) and [development checkpoint](DEVELOPMENT_CHECKPOINT.md). Prior implementation descriptions and runtime results apply to their original revisions.

# Latest requirements — supersedes historical design below

> **2026-12-04 development status (unverified):** Current partial source update does not close the safety, screenshot/image, classifier accuracy or native verification requirements. [Current implementation audit](IMPLEMENTATION_AUDIT_2026-12-04.md).


See [VIDEO_IMAGE_OCR_AND_TAGGING.md](VIDEO_IMAGE_OCR_AND_TAGGING.md) for the complete new feature requirements and exact source-file modification map. Stages, Examples, Video/Image OCR, Options in that order; distinct Options categories including Qwen. Classify before OCR, let approved/existing tags guide user decisions, validate 99% target before model-driven automation. Configurable screenshot extraction (1.0 s default, 0.7/0.5/custom), actual PTS and readable OCR TXT; extraction is part of OCR, retention is a separate option. Clarify WAV dependency and forced new-version controls. P0 [storage](STORAGE_PLANNING.md) and [thermal](THERMAL_PROTECTION.md) still block unattended full-library runs. All of these are proposed changes, not completed source features.

---

# Current prioritized backlog (2026-12-04)

[PRIORITY_HANDOFF.md](PRIORITY_HANDOFF.md) supersedes earlier historical status. P0: generated-output storage forecast and mount safety, GPU-first thermal pause/fallback/recovery; P1: per-second video OCR completion, optional saved FFmpeg/native screenshots and standalone image OCR. See linked specs and acceptance gates. Existing code is unchanged in this documentation update.

# v0.4.4 outstanding verification

Verify the merged Rust build, native OCR sandbox and SMB behavior on the target Mac. Exercise existing partial/full libraries, cancelled or damaged artifacts, root migration, disconnected SMB, settings changes, legacy OCR fallback and modern OCR preference. Standalone image discovery and processing are not implemented. Measure real-world runtime, peak memory and output growth on approved clips; no benchmark is claimed here. VoiceOver, LFM3 comparison and older macOS compatibility remain unverified. Historical entries below are not current implementation claims.

# v0.4.3 status (supersedes historical entries)

Source audit, Examples header parity, persistent fallback Vision worker, native buffer optimization, timestamp fixes and code documentation delivered. Remaining: Mac-side compile/type check and tests, verify actual UI and OCR results, benchmark native and fallback on Apple Silicon, evaluate NV12/decoder-native format and sampled-only fallback transport without compromising PTS/gaps/accuracy, and verify exact audio offset handling for discontinuous/edit-list media. No claim of exhaustive line-by-line verification or absolute fastest performance. See `SOURCE_AUDIT_v0.4.3.md`. Earlier sections are historical acceptance criteria, not current limitations unless repeated here.

# v0.4.2 status (supersedes historical status below)

Requested source features are implemented: local reuse prediction uses the same fingerprints and latest valid lineage as execution; Examples inventories actual validated outputs and bounded extra-file scans; OCR fallback streams frames in memory in one decoding pass per attempt. No implicit original caching, model downloads, uploads, or PhotoPrism writes. Old runs are preserved. Reuse is a candidate, not a live guarantee: changed remote source, missing verified cached input, newly generated prerequisites, model availability, and memory pressure can change the execution decision. Local extra-file inventory scans up to 512 entries per stage with limited depth, excludes symlinks, and is not a forensic inventory of every historical or corrupt run. Remaining work is verification and measured optimization: compile and run Rust/macOS integration tests, validate real WebDAV cancellation and backpressure, benchmark native vs hardware/software fallback, test UI behavior. Full-resolution raw frame transport is deliberately bounded, but throughput and memory have not been measured on Apple Silicon. UI skill compliance review and compilation deferred at user's request. Historical sections below are retained for acceptance criteria, not current status.

# v0.4.1 status (supersedes historical status below)

Added explicit local saved-export verification, displaying manifest-listed actual filenames and paths; added direct-stream OCR and VideoToolbox attempt/software retry. Remaining: exact reuse compatibility prediction, dynamic uncommitted scratch-file inventory, single-pass FFmpeg decoding (especially remote sources), measured Apple Silicon acceleration and correctness, native integration tests. Verification results are snapshots, not live guarantees. No source writes or implicit caching. UI skill compliance review and compilation deferred as requested.

# v0.4 implementation status

Implemented: core shared artifact inventory, opt-in WAV stage planning, synthetic and selected-library projected paths, force/reuse explanation and support paths. Actual existing run validation in preview, per-file reuse predictions, conditional inventory unification, native performance and integration verification remain future work. Preview deliberately does not hash files or contact the source. UI skill compliance review skipped by user request. Historical v0.3 requirements below remain useful as acceptance criteria; statements of current behavior refer to that version.

# Future development — Examples and stage dependencies

Status: initial read-only Examples tab implemented in `src/examples.rs` and wired into `src/main.rs`; remaining enhancements and acceptance tests below are proposed, not validated on macOS. Follow `AGENTS.md`, `docs/rust-clean-ui.md` and `docs/video-ocr.md`. Preserve all six Whisper settings categories and every source/output protection rule.

## Requested experience

Add a top-level **Examples** tab beside **Stages**. Show the same five-stage ribbon (Extract WAV, Transcribe, Analyze selected frames, Text from Video, Classify) without Run or Run all. Copy actual stage selections when opening Examples; subsequent preview edits are independent and must never schedule jobs or change the real selection. Show three representative example files with different containers and audio availability. When selecting a stage, immediately show the expected folder hierarchy, exact artifact filenames, conditions, and short descriptions. Expand individual files to inspect their purpose and copy the projected path. Use the configured output root; if unset, clearly show a placeholder. Do not pretend any projected output already exists.

Initial examples: `2026/Recital.mov` (audio/video), `2026/Screen recording.mp4` (audio/video), `2026/Silent clip.mkv` (no audio). These are synthetic identities, not files from PhotoPrism. Reuse `safety::mirrored_parent` and `Stage::folder` for the actual folder convention. Hashes in the examples are deterministic for the synthetic URLs; actual source hashes and random run IDs differ. New run ID is displayed as `<new-run-id>` rather than generated each render. Cache layout is `<output>/cache/<media-key>/<new-run-id>/source.video` plus `receipt.json`; outputs are `<output>/<stage>/by-source/<sanitized-component~hash>/.../<media-key>/<new-run-id>/...`. A manifest is published only after validation. Legacy layouts may still be read; never imply new runs use them.

## Stage dependency behavior

Verified upstream 2026-12-02: whisper.cpp main README recommends 16-bit WAV conversion; current CLI documentation also lists FLAC, MP3, OGG and WAV. Optional FFmpeg-enabled builds support broader input. Do not assume every installed version accepts those formats. Sources:
- https://github.com/ggml-org/whisper.cpp/blob/master/README.md
- https://github.com/ggml-org/whisper.cpp/blob/master/examples/cli/README.md

Current Media Label contract: FFmpeg extracts the first audio track, mono 16 kHz PCM signed 16-bit WAV (`-map 0:a:0 -vn -ac 1 -ar 16000 -c:a pcm_s16le -rf64 auto`). The pipeline validates the WAV and Whisper consumes that artifact. SoundAnalysis also consumes validated WAV. No audio stream is a distinct state, not a successful WAV or speech run. Selected-frame analysis and per-second OCR consume video independently; Qwen remains selected-frame-only. Classification currently needs validated audio or selected-frame evidence and an available engine; OCR alone is not a classification prerequisite or sufficient classification input. Speech is never replaced by OCR.

Current behavior: Transcribe alone requires an existing validated WAV; a notice in the Stages ribbon explains this. Selecting Extract WAV before Transcribe creates/reuses it in the correct order. Classification with visual evidence may work without audio. Do not silently enable WAV creation or modify the meaning of existing stage selections. Proposed improvement: create a shared typed stage-plan resolver, with explicit per-file prerequisite status. Offer an explicit **Include required WAV** action if the user chooses speech or sound processing with missing validated audio. Show implied work and outputs before Run; never silently create extra files. If accepted, execute the resolved plan, validate artifact lineage, include all required readiness checks, reuse valid WAV, and preserve explicit force/new-version behavior. Use the same resolver in Examples, actual Run, Run all, automatic jobs and resume where applicable. Distinguish missing, stale, invalid, no-audio, planned and reused. Do not treat a mere filename or unvalidated manifest as proof. Keep silent OCR/vision processing independent.

## Remaining Examples enhancements

- Extract a shared artifact inventory from the actual stage writers and use it in preview, inspectors and documentation so filenames cannot drift. The initial preview uses a hand-maintained inventory; conditional model and fallback images are patterns, not exact filenames known before processing.
- Add a selected real-media preview using already loaded metadata and validated artifacts, asynchronously where necessary. Distinguish actual paths from predicted paths. Show existing validated run IDs only when verified. Never query/download media just by opening Examples. No generated example media, no subprocesses, no writes or network requests from preview controls.
- Show explicit per-file decisions (reuse, new version, blocked, conditional), dependencies, actual format/codec where known, and approximate disk use only with clearly labeled assumptions. Cache behavior depends on selected source mode. Direct stream blocks OCR in v0.3 and must not silently cache; mounted mode verifies the original. The FFmpeg OCR fallback currently retains intermediate PNG batches; include these as conditional local files, not guaranteed final reports.
- Show support files (job logs/receipts, batch plans, classification review files, index snapshots) separately from per-stage exports. Include exact paths when known. The OCR index uses `content-index/snapshots/<run-id>/index.sqlite` and `manifest.json`; it is built through evidence refresh/search, not guaranteed by every processing run.
- Preserve the compact desktop layout, keyboard navigation, light/dark themes and copyable long paths. Provide Refresh Preview only if there is stale loaded real metadata; synthetic preview should update immediately from settings. Do not add a no-op refresh button. All refresh actions must remain distinct from processing.

## Journal classification validation

Use the [pilot validation baseline](PILOT_VALIDATION.md). Expand the labeled set with stationary reflections, firsthand walkthroughs, programming journals, social clips, and lookalike calls. Keep examples grouped by recording source. Report journal precision, recall, and abstentions separately before relying on default suggestions across a library.

## Acceptance checks for next Codex session

1. Navigate Stages → Examples → Options → Stages via mouse and keyboard; stage preview has no Run/Run all and cannot start jobs. Real selection unchanged after preview edits. Existing active jobs and automatic schedules are independent of Examples.
2. Toggle each stage and all 32 combinations. No stages shows an empty state. Three examples show current root, source-mirrored folders, run placeholder and correct artifact names; expand and copy individual paths. Changing output root updates preview.
3. Test Transcribe alone with valid/missing/stale WAV, Extract WAV + Transcribe, classification with/without audio and visual artifacts, silent MKV OCR/vision, MOV and MP4. No claims of successful WAV for silent media. Do not require WAV for OCR or selected-frame analysis.
4. Verify new run paths against actual `new_media_run` in a temporary test root; check cache paths, conditional files, cancellation, source read-only behavior, hash validation and no model downloads. Verify no writes or jobs occur from preview interactions.
5. Review v0.3 OCR acceptance tests in `docs/video-ocr.md`, including VFR, subsecond flashes, fallback, speech/source labels, immutable manifests and search. Measure Apple Silicon performance; never report estimates as actual timings.
6. Run rustfmt, cargo check, clippy, cargo test, native integration, UI smoke/accessibility tests on a Mac. Test long paths and small windows. This Linux source update did not compile or execute Rust or render the native UI.

Current outstanding release gates include stalled WebDAV cancellation and mid-stage SMB disconnection; see [FINAL_AUDIT.md](FINAL_AUDIT.md).

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)


## OCR pilot follow-up (2026-12-16)

Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other stage artifacts validated; categories remained Unknown. See [detailed pilot output](PILOT_VALIDATION.md). Real-video OCR acceptance remains open.
