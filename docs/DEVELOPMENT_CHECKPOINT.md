# Development checkpoint — macOS continuation

## Baseline and scope

The source of truth is `/Users/tyler/dev/code_git/Auto-Media-Label`. The initial worktree contained 39 modified tracked files and existing untracked Round 5 modules, specs, tests and evidence. Preserve that work. Do not commit, push, reset, clean, stash, install over an existing app, or import a ZIP.

The local tree includes the named Round 5 modules and tests, revision-scoped OCR interval overrides, forecast and observed receipts, selected-frame PNG encoding, storage fault latching and direct Tokio dependency. This confirms identifiable features, not byte-for-byte equality with an archive. Host is ARM64 with Xcode SDK 27.2 and Cargo/Rust 1.100.1.

## Completed Mac development work

- Tokio request construction, stage control accessibility, synthetic helper fixtures, guarded per-file-only reservations and local signing repaired. Existing stage IDs and configuration schema retained.
- Added explicit revision-scoped storage metadata probes and OCR filters. Probes perform bounded reads before analysis, write no cache, and carry forward only for the same source revision during refresh.
- Added active thermal process guards across FFmpeg, Vision/OCR, SoundAnalysis, Whisper and Qwen. Main stage retry after cooling creates a new run and checks root/free space again. Real thermal transition and backend telemetry are still open.
- Added video track end handling in AVFoundation and FFmpeg so known audio-only tails do not add video OCR slots. The new profile fingerprint protects against incompatible reuse; older evidence stays searchable.
- Changed source files this phase: `src/dav_transport.rs`, `src/integration_tests.rs`, `src/main.rs`, `src/ocr.rs`, `src/pipeline.rs`, `src/process.rs`, `src/safety.rs`, `src/sound.rs`, `src/still_ocr.rs`, `src/storage_plan.rs`, `src/stream.rs`, `src/thermal.rs`, `src/vision.rs`, `src/vlm.rs`, `native/diagnostics.swift`. Updated `scripts/build-prod.sh`, two Python fixtures, docs and evidence.

## Verification and next commands

- Initial standard suite: 77 passed, 15 failed, 9 ignored, with harness loopback/subprocess restrictions. Scoped unrestricted execution exposed the Tokio panic and two fail-closed test fixtures. Repaired standard suite: 95 passed, 0 failed, 12 ignored.
- `evidence/mac-latest-regression.txt`: 10 local native tests passed, including local Whisper grouping and actual Qwen blank-frame inference. Live PhotoPrism is the remaining ignored test.
- `evidence/mac-python-all.txt`: 11 external Python checks exited 0. `evidence/mac-still-formats.txt`: PNG, JPEG, EXIF-rotated JPEG, TIFF, WebP and HEIC recognized. Animated, malformed and oversized inputs rejected; hashes unchanged.
- `evidence/mac-file-ocr-parity-rerun.txt`: one native test verifies the full retained PNG paths have matching decoded pixels, transcript samples and original timestamp mapping. Timing comparison is a single synthetic observation.
- `evidence/mac-applications-launch-rerun.txt`: local signed ARM64 application launched with a disposable config in a distinct Applications directory. The synthetic test instance was closed. No existing application or settings replaced.
- `evidence/mac-track-end-integration.txt`: current build and all 10 opt-in local tests passed, including AVI, WebM and an audio tail. Next native OCR work: add nonzero/negative PTS and changing dimension fixtures, then build and run `cargo test --locked real_native -- --ignored --test-threads=1 --nocapture` using new fixture and helper paths.

## Remaining work by requirement

- S-02/03/05/08–15: calibration, overhead, scratch and per-volume fit; physical identity, failure handling and legacy SMB migration. Request explicitly authorized disposable paths first.
- T-02–07: job-wide sample freshness, physical GPU and CPU transition telemetry, restart persistence, and measured cooling with representative approved input.
- OCR-01/02/04–08, IMG-01/03: dynamic layouts, timestamp offsets and orientation variants, real-format/source diversity, retained/temp physical interruption, and table/search acceptance.
- TAG-01–06, UI-01/03–07, VLM-01/02: human-labeled held-out classifier evidence, complete controls/search/path parity and installed behavior. Qwen blank smoke is one synthetic case, not accuracy.
- DAV-02/03, APP-02, PILOT-01: slow TLS/mock throughput, explicit live config and credentials, Finder settings/Keychain, disposable disk tests, and approved representative pilot. Do not run the full library.
- Reconcile changes and linked Markdown against the matrix before accepting any release gate. No commit or push.


## Video OCR continuation — 2026-12-05

- Fixed native Apple Vision target timeline origin using first video segment target start. Audio-only tails remain excluded.
- Added positive-offset MOV native fixture and 500, 700, 2000 and 333 ms sampling checks. Added negative PTS normalization unit assertion.
- Added a variable-resolution MKV fixture and ignored end-to-end test. Current helper/FFmpeg transport rejects this input; test proves it publishes no validated OCR artifact. No dynamic-resolution support.
- Verification: production helper build, native fixture suite, fmt, check, Clippy, standard Rust tests (95 passed, 0 failed, 12 ignored), four targeted ignored native tests passed total (3 existing native tests plus the dimension fail-closed regression), `git diff --check`. The native trio completed in 48.91 s after sandbox-restricted subprocesses were rerun with approval. Python selected-PNG test was attempted but blocked by missing Pillow; no dependency installed. Exact results: `evidence/mac-video-ocr-round6.txt`.
- Still open: native negative-offset file and discontinuity fixtures; dynamic-resolution support; full Python suite; all ignored integrations; UI/search acceptance; production Finder recheck; long-form representative performance. Do not claim video OCR complete.
- Next focused command: `ORGANIZER_NATIVE_HELPER="$PWD/target/prod/native/diagnostics" ORGANIZER_OCR_FIXTURES=/tmp/media-label-ocr-round6-dimensions cargo test --locked real_video_ocr_rejects_variable_frame_dimensions_without_committing -- --ignored --test-threads=1 --nocapture` (already passed; rerun after any transport changes).

## Storage estimate selection — 2026-12-08

Removed the 32-video selection cap from the GUI and worker. Individual metadata probes retain existing byte and time limits and cancellation. A synthetic GUI test with 1,000 one-byte video records confirms the estimate button is enabled; it does not execute 1,000 WebDAV probes or prove forecast accuracy. `cargo test --locked --all-targets` passed 95 tests with 12 ignored before the new GUI test; that focused test passed separately. The sandboxed suite initially failed 14 tests due to denied loopback/subprocess access, and passed when rerun with access. `./scripts/build-prod.sh` succeeded. The rebuilt bundle is in `target/prod/Media Label.app`; the existing `/Applications` copy has not been replaced. Next: test the complete 1,000-item metadata-probe flow with a disposable mock server, then validate the installed app with user approval before replacing it.
