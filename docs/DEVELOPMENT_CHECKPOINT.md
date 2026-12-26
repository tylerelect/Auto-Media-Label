# Development checkpoint — macOS continuation

## Waiting batches — 2026-12-25

While a manual batch or retry runs, select library rows and choose Add to queue or Queue all stages. Queue & logs supports moving and removing waiting batches and holding after the current batch. The active worker keeps its own stage plan. A successful completion starts the next batch unless held. Processing errors, pause or cancellation hold waiting work. On restart, review the restored queue and choose Start next. See [verification](IMPLEMENTATION_VERIFICATION.md) for evidence.

## Applications verification — 2026-12-22

Media Label 0.4.4 passed 154 standard Rust tests and 10 separately selected integration tests. All six Python scripts passed. The installed bundle matched production and passed strict signature verification and the native OCR smoke check. The active 50-field configuration matched the saved export and both volume identities matched. Samsung had only about 0.6 GiB above reserve. See [verification](IMPLEMENTATION_VERIFICATION.md) for limits and rollback.

## OCR, oMLX and active configuration repair — 2026-12-22

Vision revision 3 accurate recognition succeeded with automatic language detection disabled, including strict-sandbox execution. The rebuilt helper passed synthetic warmup and strict recognition. The profile now records recognition languages; automatic language detection is disabled. oMLX authentication reads the existing local server key only for its matching loopback endpoint, with environment override; authenticated model discovery returned HTTP 200 and synthetic Qwen blank-frame inference passed. Credentials remain outside Media Label TOML. Finder was loading a seven-field config while the latest user-saved 50-field config contained both verified output folders. Activated that configuration with a backup at target/installed-backups/config-activate.5fn0tdb1. Save now updates the active configuration with an immutable backup; Export copy preserves the separate-file workflow. Standard suite: 154 passed, 24 ignored. Separately, strict native OCR warmup/recognition, variable-dimension video and mixed still OCR integration, and actual local Qwen blank-frame inference all passed.

## Default player and output repair — 2026-12-22

LaunchServices received generic cached filenames ending in .video or .image. Explicit default-player playback now creates a verified copy with the original filename in the local Media Label playback cache, reuses it by revision and digest, and reports launch errors. It can prepare remote playback independently of the processing output. The original processing cache is retained. Diagnostics exposes the precise output binding error and an explicit rebind action. The active Samsung configuration was repaired from device 16777280 to 16777244 after validating the intended mounted folder, directory inode, and saved scan; the preceding configuration is backed up in target/installed-backups/storage-rebind.pf240tbr. Other configuration values were preserved. Standard suite: 152 passed, 24 ignored. Interactive default-app launch remains to be confirmed.

## Read-only library access and settings correction — 2026-12-22

The Samsung output directory contains a discovery snapshot with 6,388 media records. The stored macOS device ID was 16777280 and the current mounted device ID was 16777244, with the same directory inode. The existing output binding correctly rejects the mismatch. Available space was 5.6 GiB against the default 5 GiB reserve. Rebinding remains explicit.

Library refresh and startup loading can now list originals through read-only WebDAV when outputs are unavailable. Metadata-only rows expose the unavailable saved status, and processing is disabled until a verified output and saved discovery snapshot are available. Diagnostics and storage errors are visible in the library; binding triggers diagnostics and library loading. Settings uses its own header and navigation with aligned text fields. Standard suite: 151 passed, 24 ignored. The separately requested live read-only WebDAV diagnostic failed with No route to host (os error 65). Production rebuild and strict signature verification succeeded; previous app backed up at target/installed-backups/library.NuNmmB.

## v5 layout correction — 2026-12-22

The installed screenshot showed the new command ribbon layered above the old Stages/Options navigation and a large processing header. The revised layout uses the command ribbon at the top, library and inspector in the center, and stage controls, status, and expandable queue/logs at the bottom. The settings sidebar is the sole settings page navigation. Source/output and maintenance actions are accessible on demand. Default egui fonts remain the documented fallback; type sizes and control spacing are centralized.

Standard regression suite: 151 passed, 0 failed, 24 ignored. UI tests include light/dark rendering at 820×600 and 1440×900. Interactive macOS screenshot acceptance and remaining v5 feature parity gates are open.

## Installed build and verification — 2026-12-21

`cargo test --locked --all-targets --quiet`: 151 passed, 0 failed, 24 ignored. The initial sandboxed run could not access loopback or `sandbox-exec`; the authorized rerun passed. Fixed a test import and duplicate source audio forecast count. `python3 tests/test_score_transcripts.py`: 2 passed. Formatting check passed.

Production build succeeded and was copied to `/Applications/Media Label.app`. Strict deep signature verification passed. Previous bundle: `target/installed-backups/install.WNVf81/Media Label.app`. The build used CLI fallback because the local Whisper source revision is unsupported. Ignored native and hardware tests were not run.

## v5 continuation — 2026-12-21

Added optional Whisper full JSON evidence and configurable low token probability flags. Production build succeeded with CLI fallback; local worker source pin did not match. Worker compilation and runtime acceptance remain open. No tests or media jobs run.

Added saved transcript verification, range retry and acceptance, subtitle editing with immutable versions, duration weighted progress, saved searches, favorites, recent searches, library gallery and column controls. Added bundled AVKit preview with seek and session position recall. Production bundle built and signed; configured Whisper CLI fallback reported. No tests or live media jobs run in this pass. See [implementation and acceptance](IMPLEMENTATION_VERIFICATION.md) and [manual commands](TERMINAL_VERIFICATION.md). Native interaction, remaining v5 acceptance and hardware gates are open.

## Unit test updates — 2026-12-21

Added size-boundary and unknown-size coverage, inspector Close selection preservation, and accessible retry error expansion. The suite ran before the request to stop running tests: 136 passed, 0 failed, 24 ignored. No further tests were run. User-run commands: [Terminal verification](TERMINAL_VERIFICATION.md).

## Current desktop interface documentation

The [UI guide](UI_GUIDE.md) describes the current four ribbon tabs, five Stages workspaces, right properties inspector, shared filters, all eight Options pages, automatic overflow storage and retry workflow. Source review only; interactive acceptance remains open.

## Remaining feature pass — 2026-12-21

- Configuration serialization and exclusive save round trip passed. Options now shows the save result and explains how to use the new file. Isolated LaunchServices launch of the signed production bundle passed with an empty configuration. Interactive settings, Keychain prompts and mounted SMB acceptance remain open.
- Corrected the WAV artifact cap boundary when payload alone equals the cap. Seven storage planner/pool tests passed. Queue control remains pinned during a batch; moving control across volumes requires durable ownership and lock transfer. Physical rollover and forecast calibration remain open.
- Added one bounded fresh-process retry for synthetic OCR warmup within 45 seconds. Native synthetic recognition still returned `unknownError` on this host, and a direct synthetic variant hung until interrupted. Cold Vision remains blocked. Six thermal tests passed; physical temperature and backend transitions remain open.
- WebDAV source review found no additional confirmed defect; two focused tests passed. The classification scorer rejects IDs and groups with surrounding whitespace; six scorer tests passed. Independent held-out labels, live TLS/NAS throughput and reconnection remain open.
- A bounded synthetic FFmpeg/vision pilot passed with cached and direct input. The full Rust suite passed 134 tests, 0 failed, 24 ignored. Production ARM64 build, strict signature verification, formatting and diff checks passed. The bundle is in `target/prod`; it was not installed over the existing app. No full-library job ran.

## Inspector and retry polish — 2026-12-21

The library marks the file shown in the right inspector with its Info control. Close clears the inspector without changing processing selection. The retry action uses an action fill rather than a toggle state; saved-batch discovery errors are available in an expandable, selectable message. Interactive layout and keyboard acceptance remain open.

## Playback, filters and overview review — 2026-12-21

Playback checks passed for the player unit test and a headless FFplay integration covering remote seek/preview, cache and mounted playback, and cancellation. Timestamp navigation accepts observed video samples and estimated audio offsets; legacy timestamps remain unseekable. Interactive playback remains open.

Removed the duplicate OCR filename input; shared media search supplies it. Overview uses cached row counts and labels forecasts separately. Interactive filter and chart acceptance remains open. `cargo test --locked --all-targets --quiet`: 132 passed, 0 failed, 24 ignored. Formatting and diff checks passed. Strict Clippy with `-D warnings` failed on existing lint findings across the project; no blanket suppression added.

## Warning-free production build

Test-only Rust helpers now compile only in tests. The persistent Whisper worker targets the highest minimum macOS version declared by its linked local libraries, preserving the main application deployment target. On this host the worker targets 27.2 and the main executable targets 12.0. The signed production build emitted zero warnings; 132 tests passed, 0 failed, 24 ignored. Older macOS installations still require compatible local Whisper libraries.

## Visible retry and resume — 2026-12-21

The global status toolbar now includes a prominent Retry / resume batch control, with the outstanding file count from the newest resumable queue on connected storage. It refreshes after library loading and batch completion, and is disabled while processing or when prerequisites are unavailable. A paused batch retains a visible status. The action uses the saved batch's stages, settings and completion markers. The locked Rust suite passed 132 tests, with 24 ignored; the new accessibility test dispatches Resume from Processing & logs.

## Registered storage pool — 2026-12-21

Added ordered local/external and SMB overflow folders in Options > Storage, verified mount identities, per-media storage selection, space-error retry and paused queue recovery. Pool-aware discovery, saved-result inspection, preview, review, benchmarking and text indexing route through the connected output folders. Validated partial results can be carried forward without replacing existing artifacts. The queue control root is pinned, and cumulative capped jobs remain on one volume.

Verification: `cargo test --locked --all-targets --quiet` passed 131 tests, 0 failed and 24 ignored, including two new disposable local directory pool tests. Actual NAS and removable-drive rollover, including SMB exclusive publication support, still require a representative mounted-volume pilot. The visible Samsung volume had approximately 5.8 GiB free and the mounted NAS approximately 1.9 TiB available at the time of the read-only capacity check.

## Library properties inspector — 2026-12-20

Media Library now keeps a resizable properties inspector on the right. Clicking a title or Info opens its details without moving the list. Info leaves processing selection unchanged. Playback, preview, source links and saved output actions remain available in the inspector.

The accessibility test covers title and Info actions. The locked Rust suite passed 129 tests; 24 were ignored. Production macOS bundle built and signed. Interactive layout acceptance remains open.

<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).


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
- The old resolution-change rejection test is superseded by the coverage below.

## Storage estimate selection — 2026-12-08

Removed the 32-video selection cap from the GUI and worker. Individual metadata probes retain existing byte and time limits and cancellation. A synthetic GUI test with 1,000 one-byte video records confirms the estimate button is enabled; it does not execute 1,000 WebDAV probes or prove forecast accuracy. `cargo test --locked --all-targets` passed 95 tests with 12 ignored before the new GUI test; that focused test passed separately. The sandboxed suite initially failed 14 tests due to denied loopback/subprocess access, and passed when rerun with access. `./scripts/build-prod.sh` succeeded. The rebuilt bundle is in `target/prod/Media Label.app`; the existing `/Applications` copy has not been replaced. Next: test the complete 1,000-item metadata-probe flow with a disposable mock server, then validate the installed app with user approval before replacing it.


## Feature gaps — 2026-12-14

- Changed `src/ocr.rs`, `src/main.rs`, `src/ocr_policy.rs`, `src/storage_plan.rs`, `src/storage_observation.rs`, `src/integration_tests.rs` and `tests/ocr_fixture.py`. Added one bounded software retry for FFmpeg resolution changes, a shared still/video OCR entry point, correct rejection of reviewed tags from provisional filtering, and per-device cache and stage measurements in retained-byte receipts.
- `cargo fmt --check`, `cargo check --locked`, and `cargo clippy --locked --all-targets` passed. The standard suite passed with loopback/subprocess access (102 passed, 0 failed, 13 ignored). The 1,000-item estimate path tested 1,000 one-byte entries from mock DAV. All returned unknown duration without media reads. A separate native valid-duration probe passed with bounded range reads.
- `real_video_ocr_variable_dimensions_and_mixed_search` passed with the bundled native helper and disposable fixtures. Each mode found four slots (forecast four), distinct text on both sides of the change, verified reuse and removed a corrupt still result from mixed search. Cancelling the retry left no validated OCR artifact.
- The full Python Apple Vision fixture smoke passed 14 runs, including rotation, VFR, a positive offset and alternate sampling intervals. The native FFmpeg fallback and silent selected-frame classification tests also passed. The latter used a mock local vision response for its label assertion.
- On this four-second fixture, stage bytes retained across each invocation (including incomplete retry directories) were 4,665 B for in-memory OCR, 73,976 B with retained PNGs and 6,432 B with temporary selected PNGs. First cache growth was 8,679 B including metadata versus 8,438 B listed source payload. Retained screenshots peaked at 48,550 B and temporary screenshots at 12,170 B. This measures screenshot peak only. Output-byte forecasts and unknown scratch across all stages remain uncalibrated.
- Next: exercise installed UI and representative authorized batches; collect per-stage allocation and scratch evidence and an approved, grouped human-labeled corpus. Full-video OCR is searchable evidence. It does not directly retag a clip. Silent tagging currently uses selected-frame analysis and classification. Physical SSD/SMB, oMLX, and full-library readiness remain separate.

## Journal classifier pilot follow-up — 2026-12-15

- Journal entry includes brief firsthand documentation of ordinary experiences. The local vision model now receives a bounded excerpt from the validated transcript alongside selected frames. Saved vision results track the transcript version used. Visual journal suggestions require speech and yield to confirmed short-form or call evidence.
- Local Qwen through standalone llama.cpp independently recovered the user-confirmed journal label and omitted a spurious piano tag. Two comparison clips stayed Unknown. The journal regression and three-clip recheck passed. The pilot test plan and results retain per-clip evidence.
- This verifies the revised source on the pilot clips. The installed app has not been rebuilt for this change. Broader classification accuracy and the configured oMLX path remain unverified.

## Journal evidence refinement — 2026-12-16

- Replaced the opening-only excerpt with bounded, timestamped transcript cues near the selected frames. Updated the prompt to consider stationary diaries and firsthand observations. Generic transcript chunks no longer erase an otherwise supported journal category.
- Rechecked the confirmed journal and three comparison clips through local Qwen. The journal was recognized, the piano tag was absent, and all three comparison clips stayed Unknown. Replacing a brief casual transcript with a synthetic firsthand reflection on the same selfie frames produced a journal suggestion. Focused cue selection and transcript aggregation tests passed.
- See [pilot validation](PILOT_VALIDATION.md) for exact scope and remaining gates. The journal changes are still at source level.

## Reference label follow-up — 2026-12-16

- The user supplied labels or recording descriptions for all eight pilot clips. Brief firsthand check-ins and reactions count as journals. Psychology education falls under the existing SF – health advice category when short-form status is established.
- A narrow journal retry runs only after an ambiguous first pass with speech and reuses the same model. Recognized native bowling evidence supports Other and rejects contradictory strength tags. Call and meeting disagreement stays Unknown.
- The configured oMLX server listed only text models during this follow-up. Local model checks use the existing Qwen vision weights through standalone llama.cpp. See [pilot validation](PILOT_VALIDATION.md).
- Local Qwen matched the six non-short-form categories, including three journals. Both short-form topics matched when the user's source confirmation was supplied separately. The classifier still returned Unknown for both short-form clips without that confirmation. The evidence uses saved artifacts and the source classifier. Independent accuracy and installed behavior remain open.

## MP4 format evidence — 2026-12-16

- The format classifier uses MP4 alongside a visible creator handle and two distinct captions aligned with Whisper speech. The existing source and session rules retain priority.
- Five vision tests passed. Local Qwen matched seven of eight pilot categories without supplied labels or format confirmations, up from five. Both SF clips improved and all six MOV outcomes stayed the same. One unresolved journal and independent accuracy remain open.

## Transcript and classifier recheck — 2026-12-16

The current source compiled for a focused local oMLX recheck using saved, validated pilot evidence. Five of eight categories matched the user references (62.5%); the preceding recheck reported seven of eight. Two journals received false strength-training tags; one health short was classified SF – other. Seven clips used Qwen; bowling used native evidence. This did not rerun Whisper or video OCR. See [pilot validation](PILOT_VALIDATION.md). These clips were used for development.

## Classifier evidence safeguards — 2026-12-16

- Strength tags now require native corroboration. Short-form inference requires branding and aligned captions; a visible handle on MP4 with two aligned captions remains supported. Topic phrases provide a fallback. Long transcript selection retains personal passages; journal versus meeting requires evidence of an actual session.
- Final development pilot matched 8/8 categories: three journals, two short-form topics and three other videos. No false strength tags in this pilot. Local oMLX and native SoundAnalysis used saved frames and transcripts; Whisper and OCR were not rerun. These clips were used for development, so this is not independent accuracy evidence.
- Next: obtain an approved held-out corpus. The installed app has not been rebuilt for these source changes.

## Current work queue

See [Remaining work](REMAINING_WORK.md) for the current priority order, files, acceptance criteria and blockers. P0: storage rollover, cold OCR and forecast safety. P1: installed UI, thermal, network and classification acceptance. P2: OCR edge cases and a representative pilot. No full-library run until safety gates pass.


For a focused code change, run the relevant named tests first. For classifier changes, start with `cargo test --locked vision::`, `cargo test --locked vlm::` and `cargo test --locked classification::`. Local model checks require the configured local server and approved evidence. For integration milestones run `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo clippy --locked --all-targets` and `cargo test --locked --all-targets`. Record exact results here and in the matrix. Preserve existing work and update this queue after each phase.

## Additional pilot OCR failure — 2026-12-16

User terminal run on two additional clips failed OCR on both: native `unsupportedVideo`, raw `unknownError`. Audio, transcript, vision and classification artifacts validated; both categories Unknown. See [detailed output](PILOT_VALIDATION.md#two-additional-clips-user-terminal-output-2026-12-16). Next: reproduce on approved clips, isolate native decoder versus Vision recognition failure, verify OCR text and timestamps before full-library use.

## Still-image screenshot detection — 2026-12-17

Implemented the independent still-image Classify stage. Source: `webdav.rs` (verified input and StillMetadata), `native/diagnostics.swift` (ImageIO metadata), `vision.rs` (exact dimensions and capture evidence), `classification.rs` (secondary tags), `pipeline.rs` (immutable classification and reuse), `main.rs` (stage and library routing), `index.rs` (image tags), `reuse_preview.rs`, `inventory.rs`, and `storage_plan.rs` (preview and budgeting). Existing OCR can remain untouched by selecting Classify alone. The native helper must be rebuilt with the app. See [specification](VIDEO_IMAGE_OCR_AND_TAGGING.md#standalone-screenshot-dimension-rule--2026-12-17). Prior real-video OCR failures remain open. Next: approved real images and installed UI verification; do not start a full-library run.

Verification: format, locked check and Clippy passed (warnings). Full Rust suite 119 passed, 0 failed, 15 ignored. Separately ran the native screenshot metadata regression, 1 passed, 133 filtered, 0.73 s. The synthetic test preserved old OCR, reused metadata artifacts and found exactly two matching tags. See [test results](../TEST_RESULTS.txt). Production app installation and real-library accuracy remain unverified.

## Library and processing performance — 2026-12-17

Buffered descriptor-safe JSON parsing in `src/safety.rs`, hash-map discovery comparisons in `src/index.rs`, and per-row sharing of validated stage artifacts in `src/main.rs` and `src/reuse_preview.rs` remove repeated disk reads and manifest validation. `src/webdav.rs` returns a verified cache path and SHA-256 together, removing one full-file read from cache-backed audio extraction, selected-frame analysis, video OCR, still-image classification/OCR and cache-backed preview. Source revision checks, cache receipt verification, actual execution checks and post-processing source verification remain in place.

Paired synthetic benchmark, 6,269 records and 2,162,807 bytes, median of three debug runs: unbuffered JSON parsing 817.358 ms versus buffered 76.760 ms (10.65×); SQLite discovery comparison 79.357 ms versus hash maps 7.836 ms (10.13×). Same decoded records and change counts. Timings cover those two operations, not an entire library refresh or inference job. No live library processing.

Validation: locked check, formatting and Clippy passed (warnings); 121 Rust tests passed, 0 failed, 16 ignored. Separately ran the paired benchmark and native screenshot integration, both passed. Cache corruption regression proves same-length damage is rejected and a fresh immutable cache is created. See [TEST_RESULTS.txt](../TEST_RESULTS.txt). Real-video OCR failures, representative overnight timing, physical-device safety and installed app acceptance remain open.

## Installed development release — 2026-12-19

Production build succeeded using `bash scripts/build-prod.sh`. The latest ARM64 Rust executable and native diagnostics helper were copied to `/Applications/Media Label.app`. Both matched the production bundle byte-for-byte, and strict deep signature verification passed. Previous bundle preserved in `target/installed-backups/release-20261219.t0VBty/Media Label.app`. Finder launch succeeded and the running process was verified at the installed executable path. Existing user configuration and output data are outside the bundle. The installed build includes screenshot metadata detection and the measured library/cache optimizations. Remaining real-video OCR and full-library acceptance gates are still open. The Whisper worker linked against installed ggml libraries built for a newer macOS deployment version, so compatibility with older systems remains unverified.

## Library location and completion controls — 2026-12-19

Updated `src/main.rs`: visible source/output locations, asynchronous macOS folder picker, folder-prefix filtering, filename selection, per-stage validated paths and clear completion states. Existing binding, diagnostic, explicit save and read-only protections remain. Source and output choices are configuration edits only; the app clears stale rows and readiness after a changed path. Finder reveals or opens locations on explicit user action. Native folder dialog acceptance remains a manual installed-app check.

Verification: seven egui accessibility/render/selection tests passed, including folder selection, output binding invalidation, component-prefix selection and actual saved folders. Final Rust suite 123 passed, 0 failed, 16 ignored. Format, locked check and Clippy passed (warnings). Exact folder picker AppleScript compiled with macOS Standard Additions. Production ARM64 bundle rebuilt, installed and launched at /Applications/Media Label.app; strict signature and executable/helper byte comparisons passed. Previous bundle preserved at target/installed-backups/library-20261219.XDRaIe/Media Label.app. User interaction with the native folder dialog remains unverified.


## Redesign implementation — 2026-12-19

- `native/diagnostics.swift` / `src/ocr.rs`: pass the original container extension to AVFoundation's MIME override for legacy `source.video` caches on macOS 14+. A fresh, supported CPU compute request retries failed Vision recognition without publishing partial success. The strict media sandbox remains in place. Both approved MP4s validated through mock DAV at the 1,000 ms interval after the Vision runtime was warmed: 64 slots/212 recognized lines and 19 slots/84 lines, respectively. Cold runtime compilation failed on the second clip even with the CPU retry. The direct diagnostic succeeded, and a subsequent sandboxed run succeeded. Cold-cache acceptance remains open.
- `src/player.rs`, `src/main.rs`: explicit selected-file playback/10-second preview and double-click, sandboxed FFplay against verified cache/mount or read-only range bridge, and timeline seek for observed video PTS or estimated audio alignment. A probe checks media origin and duration. Unsupported/unknown timestamps remain unseekable. Headless conditional WebDAV preview/seek, verified cache replay without a remote GET, verified mounted playback and cancellation passed. Interactive SDL window and installed timeline acceptance remain open.
- `src/review.rs`, `src/main.rs`, `src/index.rs`: still-image metadata and OCR evidence, immutable approval/rejection, current classification/OCR lineage and indexed approved tags. The native synthetic screenshot regression now exercises approval, lookup and rejection.
- Shared library/OCR/timeline media filtering, direct GB/GiB/MB/MiB size input, library size summaries, sidebar navigation, Overview stage/processing bars, collapsible storage details and selection preview. Timeline filter sets are applied to the existing immutable index using memory-only temporary tables, so each filter does not create a separate database snapshot. Library query/sort and row summaries are revision-scoped; storage forecasts are cached by selection/config/plan. A synthetic 6,300-row match/cache/invalidation test passed; OCR-specific filters and recommendations also reuse the shared revision-scoped match cache. On one debug run 50 uncached summaries took 68.124 ms versus 11.333 µs cached (summary computation only). GUI render checks cover all screens at 820×600 and 1440×900 in both appearances.
- Retry scenarios, temporary OCR screenshot cap, output-volume identity/write allowance, per-device retained totals and lowest observed volume free space in receipts. Compatible named artifact sizes calibrate distinct video/still per-run scenarios across current library observations. Retry arithmetic, mock directory replacement/probe tests and a 96 MiB mounted disposable disk image low-space test passed; fault latched after 96,468,992 bytes retained with 1,794,048 bytes lowest observed free. The image was detached. Actual unknown inference/overhead, allocation and scratch peaks across physical volumes still require calibration.
- Thermal controller retains fresh samples, resets sustained-pressure/recovery timers across telemetry gaps, and exposes last sample/staleness in the job header. Fake-clock and child interruption tests passed. Qwen zero-layer fallback explicitly disables projector and KV GPU offload and records layer/projector placement from bounded runtime startup diagnostics; Whisper CPU fallback requires model initialization log confirmation. With synthetic Serious/recovery signals guarded by actual native Critical/Unknown checks, real Qwen reported zero GPU layers plus CPU projector, then 33 GPU layers plus GPU projector; real Whisper CPU initialization and recovered Metal both validated and immutable outputs remained. Physical temperature, utilization and cooling trace are still open. Real Whisper batch/isolated equivalence, native classification/review, local Qwen and authenticated oMLX blank-frame abstention, and silent-video corroboration passed. Independent classifier accuracy remains open.
- The fresh five-stage rerun passed for both approved MP4s (168.13 s); all ten stage artifacts validated, Qwen completed, and hashes matched. [Pilot storage measurements](PILOT_VALIDATION.md#fresh-five-stage-rerun-of-the-same-approved-clips--2026-12-19) retain actual logical/allocated bytes and model outputs. Independent reference labels remain outstanding. See [TEST_RESULTS.txt](../TEST_RESULTS.txt) for commands and scoped results. No full-library job or installed bundle replacement was performed.

## Installed redesign release — 2026-12-19

User authorized installation. The signed ARM64 production bundle replaced `/Applications/Media Label.app` after the previous bundle was moved to `target/installed-backups/redesign-20261219.qc6bs24b/Media Label.app`. Strict deep signature verification and matching executable/helper SHA-256 checks passed. The installed application launched through Finder at PID 56875. Existing configuration and media output remain outside the bundle. Interactive visual acceptance, cold Vision compiler reliability, independent classifier evaluation, and physical SSD/SMB and thermal telemetry gates remain open.

## Follow-through verification and external output binding — 2026-12-19

- A generated-image OCR smoke test reproduced `unknownError` under the strict sandbox on a cold graph. Synthetic recognition outside the strict sandbox succeeded and subsequent strict recognition passed. Readiness now tests actual raw/corrected text recognition for video and still OCR. On a failure, the bundled helper may warm Apple compiler caches using only a generated in-memory image in an isolated process limited to the per-user macOS cache/temp directories. A strict recognition rerun must pass before processing is enabled. The scoped warmup and strict test passed on this warmed host. A fresh cold environment and previously unseen graphs remain unverified. No real media enters the warmup process.
- An actual disposable 96 MiB disk-image detach/reconnect test passed. Active output lease rejected the unmounted location and preserved partial and complete artifacts. Explicit verified rebind permitted recovery. Physical SSD/SMB interruption and representative scratch/allocation peaks still require a disposable device or share.
- Authorized metadata-only live PhotoPrism scan passed: 6,388 videos, 598.239 GB, zero unknown sizes. The live metadata size filter selected 88 files at least 1 GB totaling 217.737 GB; 30 filtered egui frames rendered in 195.596 ms (debug build, no artifact lookup or window compositor). No full-library processing occurred.
- The existing held-out evaluator now supports optional `primary_category` and `tags` on all held-out reference and prediction rows, and optional prediction `tag_confidences` keyed by predicted tag. Reports category accuracy/coverage/confusion, tag micro/per-tag precision and recall, score coverage and Brier score. Five scorer tests and the separate vision scorer test passed. Corpus and independent accuracy remain open.
- Final Rust suite: 129 passed, 0 failed, 24 ignored; all-target check, format and Clippy (warnings) passed. Twenty-four opt-in tests have passed across the redesign and follow-through, including live metadata, mounted disk loss, synthetic warmup and live size-filter rendering. Native strict OCR smoke on the rebuilt installed helper returned revision 3 and recognized one text line.
- Signed updated production app installed and launched. Previous bundle preserved at `target/installed-backups/feature-completion-20261219.4d7ukhgy/Media Label.app`. User explicitly approved saving and binding `/Volumes/Samsung PCIE 500g/MediaLabel_Output`. Existing config preserved at `target/config-backups/external-output-20261219.wwqosv6u/config.toml`. Saved identity matched the actual mounted folder after app restart, with 72.292 GB free and automatic jobs disabled. No existing media or artifacts were moved or overwritten.

## Production rebuild and feature recheck — 2026-12-19

- Rebuilt `target/prod/Media Label.app` with `bash scripts/build-prod.sh`. ARM64 executables and strict deep signature verification passed. The Whisper worker linker still warns that local ggml libraries target macOS 27.2.
- `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo clippy --locked --all-targets` and `cargo test --locked --all-targets` passed. Rust: 129 passed, 0 failed, 24 ignored. Clippy reports existing warnings. Both Python scorer suites passed (5 and 1 tests).
- Eight opt-in native tests passed for synthetic OCR, still review, playback and cancellation, bounded storage probes, audio cache/direct streaming and PNG encoding. A new disposable 96 MiB disk image passed actual detach/rebind and capacity fault tests. Only that test image was detached.
- The read-only live library scan found 6,388 videos with no unknown sizes. The 1 GB filter matched 88 videos totaling 217.737 GB. Live metadata rendering passed. No full-library inference was started.
- Local Qwen blank-frame abstention, Whisper batch versus isolated transcription, and native transcription/classification/review checks passed. See `target/double-check-*.log` for run details.
- The newly built and previously installed main executables differ in 82 bytes in the Mach-O header, UUID and signature data; native helper hashes match. The installed app was left running with the saved Samsung output binding. Interactive UI, independent classifier accuracy, a cold Vision runtime and physical SSD/SMB and thermal recovery remain open.
- Qwen and Whisper thermal backend recovery checks also passed with simulated pressure. Qwen reported 0 then 33 GPU layers; Whisper confirmed CPU and Metal initialization. All 17 selected opt-in checks passed. Physical thermal recovery remains unverified.
