<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> See [current pilot validation](PILOT_VALIDATION.md) for December 15–16 OCR and classification evidence. The acceptance requirements below still apply.

# Codex continuation prompt — Media Label v0.4.4 round 5

Continue the actual source in `Media-Label-v0.4.4-development-round5.zip` on my target Apple Silicon Mac (M3 Max). Extract to an isolated working copy or import into the existing repo without overwriting my production files. This is an uncompiled checkpoint, not a release. Write and repair code, run tests and build; do not just provide a plan or repeat previous audits. Use the existing architecture and preserve stage IDs, settings compatibility and artifact reuse. Read AGENTS.md, CODEX_TEST_HANDOFF.md, docs/PRIORITY_HANDOFF.md, docs/DEVELOPMENT_ROUND5_AUDIT.md, every linked storage/thermal/OCR/classification/UI specification, prior audits and current TEST_RESULTS.txt. If a requirement or destructive test authorization is unclear, ask me before proceeding with that part; continue independent safe tasks.

## Compile first

Provision the supported Rust/Cargo toolchain and Xcode command line tools if needed and authorized. Do not automatically download inference models. Validate Cargo.lock (round 4 added a direct Tokio dependency manually). Run `cargo fmt --all`, then all of:

```
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets
cargo test --locked --all-targets
```

Fix type/borrow/async/UI/runtime errors and regressions until these checks pass. Do not remove or weaken safety validation to pass tests. List tests, distinguish ignored/skipped tests, and execute all applicable synthetic/native integration tests, including `cargo test --locked real_selected_png_encoder_roundtrip_and_cancel -- --ignored`. Run existing and added mock DAV, storage-budget, receipt, legacy migration, stage-combination, thermal, image and OCR tests. Run Python portable suites including `tests/ocr_selected_png.py`, `tests/score_media_form.py`, and the native worker suites with actual built helper and generated fixtures per their CLI. Capture commands, exit statuses, counts, failures and corrected reruns.

## Finish remaining source work

- Finish explicit bounded metadata probes for unprocessed media (no automatic probing/download), reliable per-volume estimates and capacity fit, stage/scratch bounds, prediction-versus-actual receipts, calibrated estimates, universal logical write enforcement and descriptor-safe writes. Measure scratch/peak/log/index/receipt overhead and resolve subprocess reservations. Verify persistent mount identity, legitimate reconnect, failure latching and recovery. Keep unknown estimates explicit. Use the same planning logic in Examples, Stages, OCR and Run All.
- Implement active-unit thermal pause/controlled cancellation or safe checkpointing across native OCR, FFmpeg, Whisper, Qwen and model servers. Record actual backend use, thermal transitions, memory and recovery. Preserve Critical/Unknown fail-closed behavior; implement permitted CPU fallback and stable GPU resumption without silent fallback. GPU requested configuration is not evidence of GPU execution.
- Verify and repair selected-frame PNG path, prior file and raw paths, original-PTS timestamp provenance, sampling intervals/overrides, retained vs temporary screenshots, artifact corruption/reuse, and searchable text. Benchmark actual time and memory on identical synthetic fixtures, including VFR, rotated, short, no-audio, different dimensions/rotation, sparse timestamps, cancellation. Complete independent image scheduling/discovery, supported image formats, EXIF, image search and mixed-stage applicability; direct mode only if safe.
- Complete classifier taxonomy/model integration and conservative OCR recommendations. Create an explicitly authorized, representative human-labeled corpus with recording groups split between development and held-out. Evaluate a frozen classifier, not tuned held-out data. The supplied `python3 scripts/score-media-form.py labels.json predictions.json` expects schema 1, reference `items` with `id`, `group`, `split` (development/heldout), `label` (one of media-form:reel/journal/screen-recording/still-image/audio-only/other/unknown) and boolean `ocr_worthy`; prediction file has schema 1, 64-character lowercase hex `model_fingerprint`, and `items` with `id`, `label`, `ocr_action` (recommend/review/exclude) for every held-out ID. Report confusion matrix, accuracy/precision/recall, coverage, confidence intervals and false exclusions. Correlated recording groups need additional analysis. The script never authorizes automation; real evidence against all specification criteria required. Do not download models or process private media without explicit permission.
- Verify and fix asynchronous DAV cancellation, interrupted cache/range handling, reconnect/revision checks and legacy resume. Measure cancellation latency and throughput, including slow mock HTTPS; evaluate pooling if necessary. Check no source mutation, no redirects/credential exposure, no accepted truncated artifact.
- Finish and verify all four main tabs and expanded Options navigation, 32 video-stage combinations, mixed images/video, controls and persistence, search, accessibility, examples/output path parity and existing Whisper presets.

## Device-only acceptance on the Mac

Use explicitly authorized disposable synthetic output roots (local, SSD, SMB/NAS). Do not run destructive/physical interruption tests on my real library or output root. Obtain my authorization and identify disposable hardware/paths first. Verify actual disk-full, disconnect during active write, identity change, reconnection, interrupted commit, concurrent and legacy resume behavior; hashes of originals and prior outputs unchanged. Test mount-loss without fallback to internal disk. Record actual bytes per volume and measured peak usage; no unsupported claim of safety.

Build native Swift Apple Vision and diagnostics helpers using SDK/frameworks; run actual OCR with fixtures and score recognition, original timestamps and intervals. Build persistent Whisper worker and verify bundled FFmpeg/FFprobe. Demonstrate actual GPU use with suitable Metal/Whisper/Qwen backend logs and device telemetry, and safe cooling, CPU fallback if permitted, automatic GPU resumption; measure memory and thermal policy behavior without deliberately overheating hardware. Use safe thermal simulations for extreme states, actual representative runs for backend evidence. If a backend cannot be verified, report it and do not silently use CPU.

Follow CODEX_TEST_HANDOFF.md and build/sign scripts to build ARM64 production app, verify native helpers and model paths, Keychain, Finder launch, signatures and installed `/Applications` copy. Use a disposable test installation or explicit approval before replacing an existing app. Perform authorized small pilot only after safety prerequisites pass. Preserve read-only PhotoPrism; never upload media, download models automatically, overwrite existing artifacts, or enable unattended processing before the specified gates pass. Do not assume a real hardware test is authorized. Report unavailable hardware/models/credentials rather than guessing.

## Return deliverables

Return full updated source ZIP (all source/manifests/tests/docs/scripts), exact code diff, comprehensive updated audit and real logs for all executed tests. Include production macOS app only if appropriate build and acceptance checks pass; otherwise label any development build unverified. Separate completed and verified, implemented but unverified, incomplete source and device/authorization blockers. Report each priority release gate and evidence; don't declare readiness from a synthetic check or source inspection. Continue debugging and implementing wherever technically possible rather than returning recommendations alone.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)
