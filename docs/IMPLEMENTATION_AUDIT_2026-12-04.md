<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> Historical report. See the [current development checkpoint](DEVELOPMENT_CHECKPOINT.md) and [pilot validation](PILOT_VALIDATION.md) for later results.


> **2026-12-04 round 3 development status:** See [current implementation audit](DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# Media Label development audit — 2026-12-04

**Disposition: partial development source, not a verified production release.**
Baseline: supplied v0.4.4 source ZIP; version retained. The original ZIP was not modified. This handoff does not supersede any unfinished acceptance criteria in PRIORITY_HANDOFF.md or its linked specifications.

**0% completed (0 of 5 complete priority release gates)** — portable checks passed; partial implementation in storage, thermal, tag-first OCR and UI — next: Rust build/tests, complete missing requirements, production macOS acceptance — blockers: Linux-only environment, absent Rust toolchain, no authorized physical Mac/SSD/NAS or approved live library/model pilot. This percentage counts fully accepted priority rows, not code volume; the changes below are not accepted merely because they exist.

## Changes and remaining gates

| Area | Source changes (not Rust-compiled) | Remaining work / acceptance evidence |
|---|---|---|
| Storage forecasting | `src/storage_plan.rs`: shared metadata-only preview for known original bytes, unknown sizes, potential cache, estimated PCM payload, sampling slots, reuse candidates and unbounded outputs. Stages, Examples and OCR show preliminary forecast; reserve conversion uses GiB internally, display uses decimal MB/GB. | No calibrated output/scratch bounds, bounded metadata probing, volume-specific fit calculation, allocation measurement, enforced write budgets, persistent plan or prediction-versus-actual audit. Forecast is not a safe capacity guarantee. Run-all can differ from selected-stage preview; legacy resume needs review. |
| Mount and file protection | `safety.rs`, `process.rs`, `webdav.rs`: pinned in-process root lease and rechecks before output directory/artifact creation, process launch and cache writes; macOS disconnected `/Volumes` rejection; reject download bytes beyond declared length before writing. Added synthetic root-rotation test. | Check-to-write race still possible for pathname-based subprocess writes; no persisted identity across jobs, exhaustive volume-loss/disk-full tests, or universal write caps. Physical SSD and SMB/NAS behavior unverified. Stalled WebDAV read cancellation remains open; current blocking timeouts unchanged. |
| GPU-first thermal policy | `thermal.rs`: shared controller for Serious cooling, sustained Serious fallback, Critical/Unknown hold and stable Nominal/Fair recovery, with cancellation polling while waiting. Pipeline and VLM dispatch share state. Whisper final validation no longer rejects intentional fallback; artifact metadata records effective GPU/fallback. Added deterministic simulated-time tests. | No runtime verification, active-unit preemption, complete intra-OCR/model-server coverage, configurable policy, job-wide telemetry, or proof of actual Qwen GPU offload and recovery. Thermal helper itself may block; 10-second policy is not an end-to-end cancellation guarantee. |
| Video OCR | `config.rs`, `ocr.rs`, `native/diagnostics.swift`: 100–60000 ms integer interval, default 1000; 500/700/1000/2000 ms UI presets and custom interval. Native and existing raw fallback receive interval; v5 profile fingerprint, checksums and readable `ocr.txt` with requested/actual timestamps and missing/blank slots. Legacy OCR readers retained. Fixture cases extended. | **Actual FFmpeg screenshot-file extraction is not implemented.** Existing AVFoundation and FFmpeg in-memory raw-frame paths remain. No screenshot retention policy, original-PTS sidecar/sample CSV, persistent screenshot-file OCR worker or full native timestamp/interval verification. No per-run override. |
| Classification/tag-first | `stage_plan.rs`, `main.rs` and durable queue: classification precedes OCR while preserving stored stage identities and prior default-interval compatibility. OCR tab allows explicit selection via existing local tags, opt-in provisional tags, individual checks and OCR-only submission. | No required taxonomy, recommendations table, held-out 99% accuracy evidence, model-only automation, source tag integration, richer matching semantics, or completed classifier evaluation. Do not infer accuracy from ordering or selection UI. |
| Standalone images | UI explicitly identifies current limitation; existing native image recognition preserved. | No standalone screenshot/still-image discovery, independent image queue, inventory, or end-to-end image search. |
| Main UI / Options | Four tabs (Stages, Examples, Video/Image OCR, Options), ordered eight Options navigation categories, dedicated Storage/Qwen/OCR/Thermal & GPU sections, clearer WAV/reprocess labels, retained six Whisper settings categories and persisted stage flag indices. Entire-library execution requires explicit UI confirmation. | Thermal panel is informational, not a complete settings editor. Storage budgets and screenshot retention absent. All native UI, accessibility and production packaging checks remain open. Manual full-library confirmation is not proof of storage fit. |

## Safety decisions and compatibility

- Automatic refresh is discovery-only; automatic stage preferences are retained but automatic processing is held intentionally pending P0 budgets and mount acceptance. Existing manual stage jobs and legacy resume paths are not certified safe for unattended use. Use only disposable small pilots after compilation, never the entire library unattended.
- Existing stage flag indices remain unchanged to avoid reinterpretation of saved settings. Default OCR interval remains 1 second and old OCR result readers remain available; migrations and reuse need regression testing.
- Conservative forecasts identify unbounded output rather than presenting invented precision. Reuse candidates can still contribute to potential new output. The mount lease is process-local, not a substitute for storage quotas or physical mount testing.
- PhotoPrism write operations were not added. No live PhotoPrism request, private media inference, model download, upload, or production artifact overwrite was performed during this session. Existing source-data protection rules remain mandatory. No real NAS disconnection was attempted.
- The supplied version number is retained; do not distribute as a new verified release. Source edits are uncompiled and may contain compile or runtime regressions.

## Test evidence

Environment: Linux x86_64; FFmpeg 7.1.5, Swift 6.2.1 (Linux); Rust compiler/Cargo unavailable. Toolchain download endpoint could not be resolved. No native Apple frameworks, signing or installed macOS app verification possible.

| Command/check | Result | Scope |
|---|---|---|
| `python3 tests/external_smoke.py` | PASS, exit 0 | Real FFmpeg/FFprobe WAV, no-overwrite, invalid WAV, fixture, exclusive-create and SQLite analogues |
| `python3 tests/edge_cases.py` | PASS, exit 0 | Six external groups: HTTP range, RIFF/RF64, truncated input, no-audio, advisory lock |
| `python3 tests/score_vision.py` | PASS, exit 0 | One scoring test |
| `python3 tests/ocr_fixture.py <unused fixture directory>` | PASS, exit 0 | Fixture generation only; no native OCR recognition |
| `python3 tests/ocr_raw_transport.py <fixture directory>` | PASS, exit 0 | Five synthetic media containers/variants; raw transport, not Rust/Apple Vision |
| `swiftc -frontend -parse native/diagnostics.swift` | PASS | Syntax parse only, not typecheck, link or execution |
| Python syntax check and shell syntax checks | PASS | Syntax only |
| `cargo fmt --all -- --check` | BLOCKED, exit 127 | Cargo absent |
| `cargo check --locked --all-targets` | BLOCKED, exit 127 | Cargo absent |
| `cargo clippy --locked --all-targets` | BLOCKED, exit 127 | Cargo absent |
| `cargo test --locked --all-targets` | BLOCKED, exit 127 | Cargo absent; no Rust test passed in this session |
| Native worker suite, release build, installed app and all physical/live tests | BLOCKED | Native environment, dependencies, explicit authorization required |

The external tests validate underlying tools/fixtures, not the Rust integration. The historical baseline test counts in older docs are not results of this revision. New Rust tests were written but not executed.

Previously ignored Rust tests (not executed): `real_media_audio_cache_and_direct_stream`, `real_whisper_batch_matches_isolated_speech_followed_by_silence`, `real_native_transcription_classification_and_review`, `real_media_detects_output_directory_rotation`, `live_read_only_webdav_library_scan`, `real_vision_analyzes_silent_video_from_cache_and_direct_stream`, `real_native_video_ocr_webdav_reuse`, `real_native_ocr_ffmpeg_fallback`. Native OCR worker checks also remain unrun.

## Next verification sequence

1. On the target Mac, review the diff, run all four locked Cargo checks above, fix compile errors and regressions, run all 32 stage combinations and new synthetic thermal/root tests. Do not interpret an absent or filtered suite as passing.
2. Finish P0 storage and mount gates: enforce output/cache/scratch limits, compare measured bytes and estimates across all stages, verify identity and cancellation with disposable local/SSD/SMB roots and mock stalled servers. Test mount loss without touching production data.
3. Complete thermal runtime coverage, model backend validation, recovery and telemetry. Verify GPU-first operation, Critical hold, sustained Serious fallback and automatic GPU resumption on actual hardware.
4. Implement actual FFmpeg screenshot-file extraction and image discovery, then native Apple Vision fixtures, retention, timestamp provenance and full classification/tag acceptance. Evaluate held-out accuracy before enabling model-only recommendations or automation.
5. Follow CODEX_TEST_HANDOFF.md and PRIORITY_HANDOFF.md for production build/signing, actual helper and worker checks, and installed `/Applications` launch on M3 Max. Run an explicitly approved small pilot and record actual storage, wall time, memory and thermal/backend measurements. Do not enable unattended processing before all P0 gates and representative OCR pilot pass.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)
