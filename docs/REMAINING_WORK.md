# Remaining work — 2026-12-21

Current source includes the inspector, retry action, playback, shared filters, overview and registered storage pool. Most remaining work is acceptance on macOS and connected devices. The [requirements matrix](REQUIREMENTS_TRACEABILITY.md) records evidence per requirement; the [checkpoint](DEVELOPMENT_CHECKPOINT.md) retains dated results.

## Priority order

| Priority | Work | Files | Done when |
|---|---|---|---|
| P0 | Storage rollover and recovery | `src/storage_pool.rs`, `src/queue.rs`, `src/safety.rs`, `src/main.rs` | On authorized disposable SSD/SMB folders, low space routes the next file to a registered destination. Verify identity, exclusive publication, carry-forward and retry. Queue control is pinned during a batch; design and verify durable ownership/lock transfer before supporting control-root loss. No fallback to an unregistered disk. S-10–16. |
| P0 | Cold OCR reliability | `native/diagnostics.swift`, `src/process.rs`, `src/ocr.rs` | Reproduce synthetic `unknownError` on a cold runtime, isolate the compiler failure and validate real text/timestamps under the strict sandbox. Bounded warmup retry did not resolve this host's failure. Keep failed runs unpublished. OCR-01–08. |
| P0 | Forecast calibration and write safety | `src/storage_plan.rs`, `src/storage_observation.rs`, `src/safety.rs` | Compare predicted and measured logical, allocated and peak scratch/cache bytes across stages and volumes; verify caps, retries, reuse and concurrent writes. Record unknowns and error bounds. S-02–15. |
| P1 | Installed UI and settings acceptance | `src/main.rs`, `src/player.rs`, `src/index.rs`, `src/config.rs` | Exercise inspector, retry, playback/seek, filters, overview, review, resizing, keyboard/VoiceOver, folder dialogs and all six Whisper settings categories. Check Finder launch, Keychain, settings reload and model paths. Headless playback and config round trip passed. UI-01–17, APP-02, WH-01. |
| P1 | Thermal hardware acceptance | `src/thermal.rs`, `src/process.rs`, `src/pipeline.rs`, `src/vlm.rs` | Measure fresh telemetry, actual GPU/CPU transitions, cooling, cancellation and recovery under approved safe workloads. Simulated transitions passed. T-02–07. |
| P1 | Network recovery and throughput | `src/webdav.rs`, `src/dav_transport.rs`, `src/stream.rs` | Measure slow HTTPS, cancellation, interrupted transfer and reconnection using a mock and an authorized disposable NAS path. Preserve source identity. DAV-02. |
| P1 | Classification and tag provenance | `src/vision.rs`, `src/classification.rs`, `src/vlm.rs`, `scripts/score-media-form.py`, `src/main.rs` | Complete source/approved/provisional and stale-tag UI parity (TAG-02/03). Obtain an approved grouped held-out corpus; report category and tag metrics, confidence, false exclusions and uncertainty separately. Development 8/8 is not held-out accuracy. TAG-05/06, VLM-02/03. |
| P2 | OCR and search edge cases | `src/ocr.rs`, `src/index.rs`, `src/still_ocr.rs`, `native/diagnostics.swift` | Verify negative PTS/discontinuities, screenshot jump and sample CSV, long-form parity and interrupted temporary/retained output. Benchmark identical inputs and record time, memory and transfer. OCR-02/04–08, IMG-01/03/04. |
| P2 | Representative pilot | Multiple stages; [pilot evidence](PILOT_VALIDATION.md) | With explicitly approved media and disposable outputs, measure time, storage, recovery and thermal behavior. Estimate overnight runtime from measured scope. PILOT-01. |

## Verification limits

For commands to run yourself, see [Terminal verification](TERMINAL_VERIFICATION.md).

Latest standard Rust suite: 134 passed, 0 failed, 24 ignored. Production ARM64 bundle built and signed in `target/prod`; isolated LaunchServices launch passed. The current bundle was not installed over `/Applications/Media Label.app`. Strict Clippy with `-D warnings` still reports project lint findings.

Do not start full-library processing until safety gates and a representative pilot pass. Physical tests require disposable destinations; do not disconnect production drives or overwrite existing artifacts. Independent evaluation requires human labels kept out of inference prompts.
