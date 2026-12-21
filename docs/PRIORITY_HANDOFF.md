> **Current work order:** [Remaining work](REMAINING_WORK.md). The dated material below records earlier baselines and specifications.

> **2026-12-19 work order:** Follow the [UI redesign handoff](UI_REDESIGN_HANDOFF.md) and [current checkpoint](DEVELOPMENT_CHECKPOINT.md). The existing acceptance gates below remain applicable.

<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> See [current pilot validation](PILOT_VALIDATION.md) for December 15–16 OCR and classification evidence. The acceptance requirements below still apply.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.

> **2026-12-04 round 4:** Cancellation-aware WebDAV transport and per-attempt retained-storage observations implemented in source; new Rust tests not run. No priority release gate accepted. See [round 4 audit](DEVELOPMENT_ROUND4_AUDIT.md) and current `TEST_RESULTS.txt`. Previous results below are historical.


> **2026-12-04 round 3 development status:** See [current implementation audit](DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# Media Label — next development priorities

> **2026-12-04 development status (unverified):** Current work is partially implemented in source; none of the five priority rows has passed its full acceptance gate. The specifications and gate criteria below remain authoritative. [Current implementation audit](IMPLEMENTATION_AUDIT_2026-12-04.md).


**Status:** proposed work, not implemented by this documentation update. Baseline: v0.4.4, archive commit `2d38b17e1243eb2a88f6b651e112c8a71d89efc9`. Source reviewed selectively; no fresh Rust or native runtime tests run for this documentation change. The supplied Codex session reports 66 standard tests passed, 8 ignored, ARM64 release launch, and live read-only discovery. These results do not certify all features or a subsequent commit.

## Priority order and release gates

| Priority | Work | Status at baseline | Specification |
|---|---|---|---|
| P0 | Output storage and pre-run forecast | Source-size display and free-space checks exist; generated-output forecast missing | [Storage planning](STORAGE_PLANNING.md) |
| P0 | GPU-first thermal protection | Basic 10-second pause and CPU fallback exist at some inference boundaries; full coverage and recovery unverified | [Thermal protection](THERMAL_PROTECTION.md) |
| P1 | Configurable video/image OCR, tag-first decisions and screenshot extraction | Independent 1 Hz OCR, timestamps, CSV/JSONL, search and in-memory fallback exist; configurable sampling, explicit image-based extraction, tag-first decisions and real-library validation missing | [OCR and tagging specification](VIDEO_IMAGE_OCR_AND_TAGGING.md) |
| P1 | Standalone screenshot/still-image OCR | Native image recognition exists; standalone discovery, processing and search missing | [OCR completion](OCR_COMPLETION.md) |
| P0 safety | Mid-job output mount loss and stalled WebDAV cancellation | Boundary guards exist; safety and timely cancellation not fully verified | Storage and thermal specs; audit below |

Do not run the entire library unattended until P0 gates and a representative OCR pilot pass. Prefer existing infrastructure, not a rewrite. Read `AGENTS.md`, `rust-clean-ui.md`, `DEVELOPMENT.md`, `video-ocr.md`, `FINAL_AUDIT.md`, and `CODEX_TEST_HANDOFF.md`. Preserve the six Whisper settings categories, named presets, Qwen discovery and abstention safeguards, and all original data-protection rules. PhotoPrism must remain strictly read-only: no PUT, DELETE, MOVE, label writes, or uploading media. No automatic model downloads. Use synthetic fixtures and explicitly approved media; never disconnect a real production NAS as a destructive test.

## Latest design decisions (authoritative)

Read [VIDEO_IMAGE_OCR_AND_TAGGING.md](VIDEO_IMAGE_OCR_AND_TAGGING.md) first for exact files to modify, stage order, tag validation, screenshot extraction and UI requirements. Top-level tabs are Stages, Examples, Video/Image OCR, Options; Options has dedicated settings categories. Classify before OCR, use existing/reviewed tags for recommendations, require held-out 99% accuracy target validation before model-only automation. OCR remains independent. FFmpeg screenshots are actual inputs to OCR in the requested workflow; retaining them afterward is a separate storage choice. Default interval 1 s, configurable 0.5/0.7/custom. Add clear WAV and reprocess labels/help.

## Remaining cross-feature requirements

- Stages: same five video stages, independent OCR and selected-frame analysis, explicit required WAV planning, correct mixed selections, manual/automatic/resumed jobs. Zero-selected Run behavior is dangerous for large batches; clearly show target count and require confirmation for entire-library execution.
- Examples: same stage header without Run, three synthetic examples and actual selected-file previews, conditional WAV/cache/screenshot artifacts, exact projected paths vs verified paths, descriptions and copy path. Use the same planner/inventory as execution. No processing or downloads merely by opening Examples. Test all 32 video-stage combinations.
- Options: persist storage root and identity, cache mode, storage budgets, thermal policy, screenshot retention, OCR settings and existing model configuration. Distinguish source size, generated output and scratch space. Use clear MB/GB display; internally count bytes.
- Saved outputs: validate source revision, dependency and profile fingerprints before marking current results complete. Distinguish saved-but-stale, partial, failed, incompatible, not applicable and complete; dim only matching results, preserve forced versions and old files. Refresh Library must remain read-only discovery; Refresh Local Results and Refresh Evidence must not schedule jobs.
- Maintain speech-only TXT/SRT, source-labelled timeline, legacy OCR search and migration, local SQLite search and immutable artifacts. Test copied historical root on disposable local/SMB storage; no automatic deletion.
- Fix stalled requests in `webdav.rs`/`stream.rs`: use cancellation-aware transport or bounded interruptible reads and retry deadlines; test no response, stalled body, partial range, disconnect and reconnection. Do not weaken ETag/source validation. Current audit cites possible 90/1,800-second delays. Use a mock server and enforce measured cancellation bounds.
- Test installed app copied to `/Applications`: native helper and Whisper worker resolution, Finder PATH, Keychain, persistent settings, external model paths, signing/launch, mounted disk checks. Keep `launch_build_release` and full install steps working. Older macOS and physical Intel, VoiceOver and LFM3 comparison remain unverified; lower priority than core functionality.
- Security: audit output paths and permissions, credentials, model binaries, logs and ZIP; no private files, model weights or secrets in deliverables. Retain immutable artifacts and exclusive writes. Use test-only roots.

## Implementation and verification workflow

1. Establish clean baseline without discarding user changes. Run formatting/check/test first, enumerate ignored tests; use agent worktrees or non-overlapping modules if parallelizing. Separate documentation from implementation claims.
2. Implement storage planner and mount safety, then thermal controller, then tag-first classification/UI and OCR extraction/standalone images. Integrate shared UI and artifacts. Add tests for each change and run them before merging agents' changes.
3. Run `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo clippy --locked --all-targets`, `cargo test --locked --all-targets`; run all Python suites and native OCR fixtures using actual helper from production build. Enumerate ignored tests and run available ones, no zero-test passes. See `CODEX_TEST_HANDOFF.md` for commands; use an unused fixture directory and actual model paths.
4. Verify on M3 Max: native OCR, fallback, real Whisper and optional Qwen, synthetic thermal transitions, local/SSD/SMB failure tests, all UI interactions and installed app. Live WebDAV tests require authorization; use read-only source metadata and no inference on private recordings without approval.
5. Record measured storage, wall time, peak memory, temperature/pressure and backend changes during an approved pilot; distinguish estimates and actuals. Update `FINAL_AUDIT.md`, `FEATURE_CHECKLIST.md`, `TEST_RESULTS.txt`, `DEVELOPMENT.md` and changelog. Keep a list of blocked tests, no claim of completion without evidence.

Progress report format: `00% completed — completed checks — next checks — blockers`; denominator is named acceptance checks, not estimated code volume. Deliver a clean source ZIP and audit log. Do not silently launch full-library jobs.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)
