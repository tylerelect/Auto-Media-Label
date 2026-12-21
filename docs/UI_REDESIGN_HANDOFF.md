# Media Label — UI redesign and implementation handoff

**Current desktop layout:** [UI guide](UI_GUIDE.md). The starting-state defects and implementation priorities below are historical specifications. The checkpoint and traceability matrix record implementation and outstanding physical acceptance.

Current handoff: 2026-12-19. Implementation evidence and remaining acceptance are in the [development checkpoint](DEVELOPMENT_CHECKPOINT.md#redesign-implementation--2026-12-19). Read [AGENTS.md](../AGENTS.md), [rust-clean-ui](rust-clean-ui.md), [development checkpoint](DEVELOPMENT_CHECKPOINT.md), [requirements traceability](REQUIREMENTS_TRACEABILITY.md), and [feature checklist](FEATURE_CHECKLIST.md) before editing.

Work directly in the existing checkout. Preserve working settings, stages, immutable artifact formats, prior results, and the user's changes. PhotoPrism and all original source media remain strictly read-only. Do not start full-library inference, download models, upload media, overwrite existing outputs, or intentionally interrupt real storage. Keep all six Whisper settings categories and explanations. Reuse existing infrastructure and keep the smallest complete change.

## 1. Confirmed problems and missing features

| Priority | Feature | Required work and acceptance | Source |
| --- | --- | --- | --- |
| Critical | Video OCR | Reproduce the two approved MP4 failures documented in the pilot, isolate AVFoundation `unsupportedVideo` and raw Vision `unknownError`, fix confirmed causes, and verify actual recognized text and original timestamps. Preserve selectable interval, rotation, variable dimensions, cancellation, legacy artifacts, and independent image OCR. | `src/ocr.rs`, `native/diagnostics.swift`; OCR-01–08 |
| Critical | Storage forecasting | Complete cache, scratch, retry, and per-volume estimates using the existing preflight, write budgets, and observed receipts. Show unknowns, reserve, projected peak and reuse. Measure predictions against actual writes and reject unsafe or changed output roots. | `src/storage_plan.rs`, `src/storage_observation.rs`, `src/safety.rs`; S-05–15 |
| High | Video playback | Add double-click playback and a selected-file preview. Use a verified mounted/cached original or bounded read-only WebDAV streaming; handle remote failures, cancellation, unsupported media and source identity. Never implicitly download a full remote file just to browse or preview. | `src/main.rs`, `src/webdav.rs`, `src/stream.rs`; UI-09 |
| High | Still-image review | Remove the current still-image review rejection. Display actual metadata and OCR evidence, allow local tag/category review and approval/rejection with correct artifact lineage, and retain the separate screenshot tag. Preserve earlier reviews and topic tags. | `src/review.rs`, `src/main.rs`, `src/classification.rs`; UI-10, IMG-01–04, TAG-02 |
| High | Thermal protection | Complete sample freshness and loss detection, cooling/recovery, and measured backend transitions. Prefer GPU; pause first under sustained Serious pressure, use permitted CPU fallback only when needed, and resume GPU as soon as policy allows. Critical and unknown state must hold work. | `src/thermal.rs`, `src/process.rs`; T-01–06 |
| Medium | Search filters | Share Library, OCR and Timeline filter behavior and target selection, retaining specialized category/tag approval, filename date, size, source, stage status, evidence track, and timestamp options. Ensure hidden selections remain explicit. | `src/library.rs`, `src/index.rs`, `src/main.rs`; UI-11 |
| Medium | Timestamp navigation | From transcript/OCR matches, seek to the corresponding position using actual evidence timestamps and show time provenance. Legacy, approximate WAV-relative, missing and out-of-range positions must remain distinguishable. | `src/index.rs`, `src/subtitles.rs`, player code if necessary; UI-12 |
| Medium | UI performance | Avoid repeated full-library filtering, sorting, counts, and storage calculations in render loops. Cache only within the lifetime of current rows/config/filter/selection revisions. Invalidate on refresh, changed artifacts, selection and relevant settings. Measure responsiveness with synthetic large libraries. | `src/main.rs`, existing UI/forecast modules; UI-13 |

At the start of this redesign, `App::start_review` rejected still-image review, the application had no video player or double-click playback path, and filtered rows and storage forecasts were rebuilt in rendering. [Video OCR](video-ocr.md) describes the earlier Timeline evidence table. Existing source-folder pickers, path copy/Finder actions, saved stage indicators, and screenshot metadata detection must survive the redesign.

## 2. UI redesign scope

Keep the native Rust/egui presentation and Office-style ribbon. Audit each existing control and screen against the requirements matrix before moving or removing it. Group related actions, eliminate redundant controls, and retain accessible names, keyboard interaction, error details, validation and all functional options. Keep stage selection separate from settings and distinguish actual source locations, validated output locations and projected paths.

- Restructure navigation and redesign Media Library and Processing/Activity around a visible file list, filters, selection, stage states, progress and actual errors. Preserve the existing Locations section, folder chooser, filename selection, Examples and Video/Image OCR.
- Add Overview charts for actual discovered media, per-stage saved/pending counts and available/estimated storage. Derive values from existing validated rows and observations. Distinguish unknown, incompatible, partial and complete; never turn a forecast into a measured total.
- Implement playback and previews through existing source verification and stream/cache infrastructure, then use the same playback path for timeline seeking. Add a new player module only if it materially simplifies existing code.
- Complete still-image review and unified search. Keep screenshot detection metadata-only, OCR opt-in and independent of audio, and generated classifications separate from approved reviews.

## 3. Verification required

The following paths have implementation or prior test evidence, but their real-world acceptance remains open:

- Qwen classification: approved independent grouped corpus, incorrect tags, long transcripts, confidence calibration; report category and tag metrics separately.
- Whisper: persistent worker reliability, preset/model compatibility, exact parameters and CLI fallback.
- WebDAV: slow HTTPS, interrupted transfers, NAS reconnection, cancellation and throughput.
- Storage recovery: authorized disposable SSD/SMB roots, disconnect, disk-full and safe resume; retain previous artifacts and confirm no fallback to internal disk.
- Artifact validation: compatible, stale, corrupt and missing results, current source/setting lineage and validated reuse.
- macOS integration: Finder launch, Keychain, settings persistence, helper/model discovery, keyboard/accessibility and resized light/dark UI.

Record regression tests for confirmed defects and measured results in the checkpoint, traceability matrix and TEST_RESULTS.txt. Keep implementation, synthetic validation, actual local model/device evidence and outstanding gates distinct. Use approved synthetic/disposable output roots for destructive fixtures. Test the normal application entry points. The latest documented standard suite is **129 passed, 0 failed, 21 ignored**. Both approved MP4s now validate after the container fix on a warmed Vision runtime; independent classifier, cold runtime, physical storage, and thermal gates remain open. See [pilot evidence](PILOT_VALIDATION.md) and [test results](../TEST_RESULTS.txt).

## 4. Implementation order

1. Reproduce and fix confirmed video OCR failures.
2. Restructure UI navigation, audit existing controls and preserve the implemented functionality.
3. Implement media playback and previews with verified read-only source handling.
4. Redesign Library and Processing; implement Overview charts.
5. Complete still-image review, unified filters, and timeline navigation.
6. Optimize UI responsiveness with measured regression checks.
7. Complete storage forecasting and thermal implementation/verification. Critical storage fixes gate any processing beyond approved disposable tests.
8. Run an authorized representative pilot and reconcile all outstanding requirements before release.

Do not stop at an audit when authorized to implement. Read the targeted source modules, fix confirmed defects with minimal compatible code, run focused regressions, update the checkpoint after each phase, and continue independent work if a physical test or approved corpus is unavailable. Before installing a release, build and verify the ARM64 bundle and its dependencies, retain the previous copy, and obtain any required installation authorization.

## V5 implementation notes — 2026-12-21

The reference audit records pinned upstream sources, license decisions and concrete UI patterns in [ui-reference-audit.md](ui-reference-audit.md). Existing media and output handling remains the source of truth.

| Existing control or surface | V5 implementation path | Regression or acceptance |
| --- | --- | --- |
| Stage selection and saved counters | Compact `ribbon::stage_checkbox_saved` with actual completion badge, existing keyboard and selection state | Existing stage-button dispatch and accessibility tests; verify narrow and wide windows |
| Settings / diagnostics / workspace navigation | Shared `ui::commands::Command` menu identities, AppKit menu entries, existing UI handlers | Verify native menu dispatch and disabled-state parity with ribbon |
| File properties and playback | Existing right-side inspector, original FFplay seek/preview and explicit `player::open_default` action | Verify default-app selection with local/cached files, remote cache cancellation and successful launch |
| Classification review | `review::inspect` retains immutable review history, adds independent speech/frame access and raw/verification/version data | Verify transcript-only and frames-only evidence, raw preservation and invalid version markers |

The native menu uses the existing AppKit dependency family and retains winit's standard application menu. It routes command IDs through the application's effective enablement predicate. The default-player action verifies the source identity, uses the existing cache on explicit remote launch and requests `/usr/bin/open` from the playback worker. It does not replace the existing 10-second preview or timestamp seek mechanisms.

These notes describe source implementation and integration targets. Native menu interaction, embedded AVKit preview, complete settings/ribbon parity, visual acceptance, keyboard accessibility, Retina screenshots and safe remote cache behavior still require installed-app checks. The reference survey does not establish source compatibility with newer egui frameworks.

### V5 manual UI acceptance

On macOS, launch the built app with the existing settings and a small approved library. Record the build identity and screenshots for each check:

1. At narrow and wide window sizes, inspect ribbon wrapping, keyboard focus, menu shortcuts and disabled actions. Repeat in System, Light and Dark appearance on a Retina display.
2. Open each Settings page and all six Whisper categories. Search for a field, inspect its help and validation, change a draft, cancel, then apply a valid change. Confirm paths and credentials remain intact after reset.
3. Select a video and a still image. Inspect source and output locations, open review evidence and seek from a timestamp. Try the 10-second preview and explicitly open a local or cached original in the default app.
4. During a small approved job, select a status history entry, pin it, return to live, and verify an unpinned selection returns after 10 seconds. Inspect pause and cancel confirmation without deleting any outputs.
5. Confirm menu and ribbon commands reach the same page or action. Verify failures remain inspectable and the source and PhotoPrism stay read only.

These are acceptance instructions; installed UI and screenshots remain unverified until performed.
