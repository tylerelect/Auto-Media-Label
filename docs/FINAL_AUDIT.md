# macOS continuation — development validation

<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).


The active checkout is `/Users/tyler/dev/code_git/Auto-Media-Label`. It contained the identifiable Round 5 source changes and existing dirty work. No archive was imported. The existing worktree remains in place. All five priority release gates are still open.

## Confirmed defects and repairs

| Area | Defect | Repair and evidence |
|---|---|---|
| WebDAV | The async client request was constructed outside Tokio and panicked on the first request. | `src/dav_transport.rs` constructs the request future inside the active runtime. Mock discovery, range reads, stale/truncated inputs, cancellation and reconnect passed. |
| Stage controls | Dynamic forecast widgets shifted accessibility IDs when a stage changed. | `src/main.rs` places the stage buttons before the changing forecast. AccessKit dispatch passes for Run and Run all. The worker entry also rejects unconfirmed full selections. |
| Thermal dispatch | Long subprocesses checked thermal pressure only before dispatch or between samples. | Guards now stop active FFmpeg conversion and selected-frame decoding, Vision OCR and SoundAnalysis, Whisper CLI and worker, and the Qwen server. Main stage handling can cool and retry once on a new run. Cooler work still uses the configured GPU preference; CPU fallback units tolerate Serious but stop on Critical or Unknown. Tests verify policy and normal inference. Physical thermal transition timing remains unverified. |
| Storage | A child with a per-file ceiling but no job ceiling skipped the physical reserve accounting. | `src/safety.rs` reserves configured child ceilings in both cases. A targeted test checks the pending reservation and its release. |
| Storage estimate | Unprocessed items had no explicit way to gather duration metadata. | Stages and Video/Image OCR now offer **Estimate storage** for up to 32 selected videos. It uses FFprobe with bounded read-only range requests and no file cache. The bridge caps requested payload at 4 MiB per video and below source length. Verified revision keys scope the estimate. Unknown durations remain explicit. |
| OCR timeline | Container duration could extend video OCR slots into an audio-only tail. | The native and FFmpeg paths use the known video track end. Prior results remain searchable under their original schema. |
| OCR target search | The OCR tab could only narrow targets by kind and tag. | Reused the core filename/folder/date/size filters and added separate OCR category and completion filters. Search remains local. |
| Test fixtures | Synthetic SoundAnalysis returned invalid output to the thermal probe. The real Whisper grouping test used a missing helper. | The fake answers `thermal` explicitly, and the native test requires the compiled helper. The rotation test asserts the current identity-change error while retaining its filesystem assertions. |
| Bundle | Fresh app resources failed strict signature verification. | `scripts/build-prod.sh` seals the app with a local ad hoc signature and verifies it. ARM64 launch succeeded from a disposable Applications installation. |

## December 15–16 source validation

The [eight-clip pilot](PILOT_VALIDATION.md) adds actual OCR and journal classification evidence to this audit. It does not close the installed-build, oMLX, or broader accuracy gates. The execution logs and measurements below describe earlier revisions.

## Executed evidence

- `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo clippy --locked --all-targets`: exit 0. Clippy still reports warnings. See [build log](../evidence/mac-development-final-build.txt).
- `cargo test --locked --all-targets`: 95 passed, 0 failed, 12 ignored. See [standard suite](../evidence/mac-final-standard-suite.txt).
- Sequential ignored tests: `real_media` 3 passed, `real_selected_png_encoder_roundtrip_and_cancel` 1, `real_vision` 1, `real_native` 3, `real_whisper_batch` 1, `real_qwen` 1. Live DAV is the remaining ignored test. See [native regressions](../evidence/mac-latest-regression.txt) and the [current integration run](../evidence/mac-track-end-integration.txt).
- External Python suites and native worker fixture commands are recorded with their exit statuses in [Python execution log](../evidence/mac-python-all.txt). Pillow was installed in an ignored local test environment. No model downloads were performed.
- `./scripts/build-prod.sh`, shell syntax, ARM64 slices, ad hoc signature and LaunchServices passed. The [installed bundle smoke](../evidence/mac-applications-launch-rerun.txt) used a new Applications directory and a disposable config. It wrote a local diagnostics probe. The test app was closed. The [current local build](../evidence/mac-current-launch.txt) also launched and was closed. A mount/Keychain session and saved-settings restart were outside this test.
- Mock source requests were limited to GET, HEAD and PROPFIND as applicable. No live PhotoPrism access or private recordings were used. Physical drive failure or contention tests were not exercised on the existing library.

## Measured results

| Synthetic operation | Result |
|---|---|
| Six-second captions video, 700 ms, retained file OCR | 9 slots and identical recognized samples, decoded pixels and timestamp mapping in both PNG paths. Prior encoder 1.65 s, selected encoder 2.01 s including test-side artifact validation and parity work. Reuse 77.10 ms and 76.17 ms. Both saved 118,452 bytes of PNG files. |
| Same six-second input, decoder smoke | FFmpeg software-requested decode only 0.03 s wall, 55,001,088 bytes max RSS. VideoToolbox-requested decode only 0.33 s, 63,488,000 bytes max RSS. Native decode plus corrected OCR 1.29 s wall, 58,523,648 bytes max RSS. Native internal decode 152.676 ms, recognition 1,037.327 ms. This comparison mixes decode-only and decode-plus-OCR operations. Requested VideoToolbox does not prove device utilization. |
| Whisper speech and silence | 35.34 s isolated versus 18.87 s grouped. TXT/SRT hashes matched. The native pipeline required Metal startup evidence. No thermal-recovery utilization was measured. |
| Qwen on one uniform synthetic frame | Blank answer received. Startup 3,839 ms, inference 2,313 ms, server peak footprint 1,101,549,168 bytes, app plus server 1,106,890,832 bytes. GPU layers were requested at 99; utilization unverified. |
| Two-second WAV, speech and classification artifacts | 64,561, 11,344 and 14,570 logical bytes retained respectively. Filesystem-reported allocated bytes were 73,728, 16,384 and 24,576. This excludes scratch, failed attempts, database overhead and filesystem metadata. |

See [decoder timings](../evidence/mac-decoder-timings.txt) and [artifact measurements](../evidence/mac-fixture-artifacts.txt). No valid overnight estimate exists for this library yet. The dashboard's original-video sizes do not supply video duration, stage limits, or generated-output bytes. Use the result from an approved representative pilot to estimate throughput and capacity.

## Open acceptance gates

| Priority gate | Required remaining work |
|---|---|
| Storage forecast and budgets | Full stage/scratch estimates, separate volume accounting, verified enforcement of all writers, real calibration and safe capacity fit. |
| GPU thermal protection | Actual backend changes and recovery on hardware, aggregate memory and representative cooling telemetry, full process coverage including every ancillary subprocess. |
| Video OCR and tagging | Dynamic-dimension support, native negative-offset and timestamp-discontinuity fixtures, disruption lifecycle, complete search/navigation checks and grouped human-labeled classifier evaluation remain open. Variable-dimension MKV now has a fail-closed regression test proving no validated artifact is published. Positive-offset MOV native OCR passed; see [round 6 OCR evidence](../evidence/mac-video-ocr-round6.txt). |
| Still-image OCR | Complete application-level discovery/scheduling and UI parity, and tested safe direct-image behavior if added. |
| Mount loss and WebDAV | Authorized disposable SSD/SMB disconnect, full volume and reconnection tests, slow HTTPS mock metrics, and optional live read-only verification with explicit config. |

The signed local development build still depends on external FFmpeg/FFprobe and local Whisper libraries. This machine's Whisper libraries target macOS 27.2. This result does not validate an older macOS or distribution notarization.

See the [requirements matrix](REQUIREMENTS_TRACEABILITY.md) and [checkpoint](DEVELOPMENT_CHECKPOINT.md). Earlier audit content below remains historical.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.

> **2026-12-04 round 4:** Cancellation-aware WebDAV transport and per-attempt retained-storage observations implemented in source; new Rust tests not run. No priority release gate accepted. See [round 4 audit](DEVELOPMENT_ROUND4_AUDIT.md) and current `TEST_RESULTS.txt`. Previous results below are historical.


> **2026-12-04 round 3 development status:** See [current implementation audit](DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# Documentation follow-up (2026-12-04)

> **2026-12-04 development status (unverified):** Historical audit below remains baseline context. No new Rust/macOS acceptance has been completed; current audit records actual portable checks, source changes and open release gates. [Current implementation audit](IMPLEMENTATION_AUDIT_2026-12-04.md).


The new [priority handoff](PRIORITY_HANDOFF.md) records unresolved features and tests. No fresh runtime verification or code changes were made for this documentation update. Earlier Mac test evidence below remains historical.

# Final implementation audit

Status: incomplete. Do not treat this document as production release approval.

## Confirmed fixes

- Restored the ZIP's native framework links in CI.
- Added durable local model discovery and preserved explicit model paths.
- Added independent automatic OCR and selected-frame stages.
- Check output-root identity and SMB status at processing boundaries.
- Check saved-stage compatibility in the background before showing completion.
- Generate synthetic OCR fixtures without FFmpeg drawtext.

## Validation on this Mac

- `cargo fmt --all -- --check`: passed.
- `cargo test --locked --all-targets`: 66 passed, 0 failed, 8 ignored. Ten sandbox-restricted tests passed when rerun outside the sandbox.
- `cargo test --locked integration_tests::live_read_only_webdav_library_scan -- --ignored --exact --nocapture`: passed twice.
- Live read-only scan: 6,282 videos; 587,852,915,936 listed bytes; zero unknown sizes.
- The screenshot's saved library snapshot showed 6,269 videos and 586,453,221,777 bytes. It predates the live scan.
- `./launch_build_release`: ARM64 production build passed and opened the app through Launch Services. App closed after verification.
- `git diff --check`: passed. The project still reports an unused `bail` import warning.
- `tests/external_smoke.py`, `tests/edge_cases.py`, and `tests/score_vision.py`: passed.
- Synthetic real media: 2 passed. Synthetic Apple Vision: 1 passed. Whisper batch: 1 passed. Native transcription: 1 passed. Native OCR integration and FFmpeg fallback: 2 passed with synthetic fixtures before the last changes.
- Native OCR fixture recognition, raw transport, and persistent worker passed with synthetic fixtures.
- The ARM64 release rebuilt after the fixes. Whisper libraries emitted macOS deployment target warnings.

## Outstanding release gates

This was not an exhaustive module-by-module audit. The app's local scan snapshot was not refreshed through its UI; use **Refresh Library** to replace the older 6,269-video snapshot. Generated output bytes cannot be predicted exactly before processing. Dedicated SMB disconnection and recovery, model accuracy, performance, and historical artifact migration remain unverified. Stalled WebDAV requests can delay cancellation up to the configured 90-second or 1,800-second timeout. Boundary checks do not prove safety for every mid-stage SMB disconnection. Completion status conservatively leaves some mounted or cached video results unconfirmed. Older macOS compatibility of local Whisper libraries is unverified.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)


## OCR pilot follow-up (2026-12-16)

Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other stage artifacts validated; categories remained Unknown. See [detailed pilot output](PILOT_VALIDATION.md). Real-video OCR acceptance remains open.
