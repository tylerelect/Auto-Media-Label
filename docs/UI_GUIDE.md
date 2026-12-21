# Media Label — desktop UI guide

Current implementation: 0.4.4, December 21, 2026. This guide describes the Rust/egui source and installed release layout. Controls reflect current readiness, selection and saved artifact state. See the [requirements matrix](REQUIREMENTS_TRACEABILITY.md) for verification status.

## 1. Window layout

The native macOS window has an Office-style top ribbon, a global status strip, a left workspace navigation sidebar, a scrollable main workspace and (in Media Library) a resizable right properties inspector. The app supports light and dark appearances. The sidebar appears on the Stages workspace; the other top tabs open their own views.

| Top tab | Purpose |
| --- | --- |
| Stages | Choose processing stages and navigate the library, overview, activity, review and timeline. |
| Examples | Preview projected output structure and explicitly verify existing local artifacts without inference. |
| Video/Image OCR | Filter videos and still images, configure per-video intervals and run independent OCR. |
| Options | Configure diagnostics, Whisper, source, storage, PhotoPrism, Qwen, OCR, thermal protection and appearance. |

## 2. Stages ribbon and job status

Five selectable stage tiles appear in order:

| Stage | Output |
| --- | --- |
| Extract WAV | Validated PCM audio and source receipt. |
| Transcribe | Whisper transcript, subtitles and processing evidence. |
| Analyze selected frames | Visual evidence from selected video frames. |
| Classify | Suggested category, tags and evidence from enabled engines. |
| Text from Video / Images | Timestamped video OCR or still-image text. |

Each tile displays its saved-or-not-applicable count for the processing targets. Compatible completed stages normally reuse their artifacts. Checked tiles are the requested stage plan.

- **Automatically extract required audio** permits WAV extraction when needed by speech or sound classification.
- **Reprocess completed stages** creates a new immutable version of requested stages, retaining prior output.
- **Confirm entire library (all discovered media)** is required when the target selection represents the complete library.
- **Run** executes the checked stages; **Run all** requests all five applicable stages.
- **Estimate storage** explicitly probes bounded source metadata for selected videos. **Storage forecast** presents source sizes, possible cache growth, estimated outputs, reserve, unknowns and available space. Estimates are not allocation guarantees.

The global status strip shows source/output readiness, **Run diagnostics**, the prominent **Retry / resume batch (N)** action, **Cancel active job**, and **Pause after current videos** when applicable. Retry uses the newest matching unfinished saved batch and its recorded plan. The count is refreshed after library loading and batch completion. The button is disabled while busy or when readiness or a resumable batch is unavailable. The strip displays progress, elapsed-time information when available, thermal state, playback status and batch completion/error summaries. Examples has no processing or retry action.

## 3. Stages workspace navigation

### Overview

Summary of discovered media, processing states and per-stage compatible saved counts, visual progress bars, listed source size, and storage forecasting for the selected stage plan. Unknown size/duration and unverified forecasts remain explicit.

### Media Library

**Locations** shows the WebDAV originals URL, optional mounted source folder and primary output folder. Source URL editing, copy actions, native folder selection, opening folders in Finder, switching to WebDAV caching, and a shortcut to Storage options are available.

The library toolbar provides Library refresh (read-only rediscovery), Results reload (existing local results), Scan, Recover scan, Benchmark Whisper and Benchmark vision. Automatic inference from Scan is held until storage limits are verified. Benchmarks require suitable selected media and configured, verified dependencies.

Search and selection:

- Filename search, library folder, folder substring, extension, filename date range, missing filename date, minimum and maximum size, needs transcript and needs classification.
- Size values accept explicit MB, GB, MiB and GiB suffixes; bare values use MiB. For videos at least 1 GB, set Minimum size to `1 GB`. Sort by Largest file or Smallest file when useful.
- Processing filters include All, Unprocessed, Partial and All stages saved; category and tag filters are also available.
- Select matching media, select unfinished matches, clear selection, or tick individual rows. Hidden selections are counted; filtering does not silently clear selected media.
- Previous/Next pagination presents 50 records per page.

Table columns show selection, filename, Info, source folder, processing status, WAV, speech, frames, OCR, classification, review, category, tags, filename date, original size and duration.

Click a filename to select and inspect it; Command-click toggles selection. Click **Info** to inspect without changing processing selection. The active Info control marks the inspected file. Double-click a video to open playback. The fixed right inspector shows the selected file path, processing state, output location, size/duration, category/tags, Play and Preview 10 s, original URL/copy, mounted original Finder/copy actions and each saved stage's actual path, status and open/copy controls. Close dismisses its contents; the list does not move vertically.

Stage labels distinguish compatible Done, validated Saved (compatibility rechecked on Run), Review for speech needing attention, Pending, Legacy OCR and N/A.

### Processing & logs

Activity rows list the queued files, phase/status, elapsed time and progress. Selecting a row exposes its full error and Copy error. Expand Logs for chronological job messages, storage destinations, validation and failures. Retry / resume remains visible in the global toolbar, including when the activity list is scrolled.

### Classification review

Select one library item and choose Load selected review. The review displays suggested category, format, semantic status, apparent tone when enabled, visual/sound evidence, detected intervals, raw detections and transcript or image text. Original/annotated transcript views offer search and copy; music transcript export and transcript folder access are available for validated applicable audio evidence.

Review history retains earlier decisions. Approved category, one-label-per-line editor and notes support local Approve/Reject actions. Still images support applicable metadata/OCR evidence and local classification review. PhotoPrism originals remain read-only.

### Text & timeline

Use the shared media filters to narrow search, choose evidence scope and enter a text query. Results are paginated and show filename, evidence source, timestamps and matched text. A selected video timeline exposes individual OCR, speech and sound tracks, a timeline anchor and Entire timeline/All media navigation.

Play here uses a verified video position where available. OCR times represent sampled observations; audio timing can be estimated from container metadata. WAV-relative times and still-image text are distinguished from seekable video timestamps. Playback uses verified mounted/cached media or a bounded read-only bridge.

## 4. Examples

Independent stage selections and prerequisite/reprocess options preview synthetic MOV/MP4 and silent-video output structures, including cache or mounted-source behavior, generated files, projected paths and explanations. Selecting real library items enables local verification of saved files, compatibility and lineage. Artifact paths can be copied. Verification reads existing local data and tool/model identities without starting inference. Output destinations and readiness are resolved again when executing a real job.

## 5. Video/Image OCR

This dedicated workspace combines the shared library filters with OCR-specific controls:

- Filename, comma-separated tags, match-all-tags (AND), provisional suggestions, All media/Videos/Still images and All OCR results/OCR complete/OCR unfinished.
- Recommended and matching media selection, clear selection and reset OCR options.
- Per-video sampling interval overrides tied to the current source revision. Default restores the configured interval; approved recommended intervals can be applied explicitly to selected videos.
- Counts and status for OCR availability; still images are recognized once. Enable still-image discovery in Options and refresh the library first. Still images require mounted input or caching.
- Run OCR on selected media executes independent OCR. Whole-library processing requires explicit confirmation and hidden selection checks.
- Review classification links to the review workspace; text results can be searched in Text & timeline.

Recommendations are advisory and never discard media automatically.

## 6. Options ribbon

| Screen | Controls and purpose |
| --- | --- |
| Diagnostics | Readiness checks for platform, source, output, tools, models and engines; run diagnostics and inspect failures. |
| Whisper | Six configuration categories and custom preset save/load. Per-control help describes CLI parameters, supported values and compatibility. |
| Settings | Source WebDAV URL/account/Keychain, mounted source, direct streaming, still discovery, tool/fixture paths, audio/sound/classification options, automatic scan and stage preferences, benchmarks. |
| PhotoPrism | HTTPS API URL, separate read-only Keychain token and originals prefix. Verify one approved record and save a local preview of existing/proposed labels. |
| Storage | Primary root, mounted SMB requirement, bound directory identity, overflow folders, available capacity, reserve and artifact/job limits. |
| Qwen | Selected-frame analysis, native Vision/local model options, source folder hints, local backend/server/model/projector and contact sheet choices. |
| OCR | Default sampling interval, language correction, decoding/file transport and screenshot retention preferences, advisory recommendation rules and interval validation. |
| Thermal & GPU | GPU-first policy, permitted CPU fallback, Serious cooling delay and stable Nominal/Fair recovery duration. Critical or unavailable telemetry holds dispatch. |

Appearance toggle switches light/dark mode. Options presents the current configuration path and **Save new config** path. **Save configuration** writes a new TOML file; launch using that file to retain the settings. Existing configurations are preserved.

### Whisper settings categories

| Category | Controls |
| --- | --- |
| Model Selection | Model file, optional SHA-256, language, translation. |
| Performance & Hardware | Metal/GPU, flash attention, CPU threads, processors. |
| Transcription Accuracy | Beam/best-of, context and decoding accuracy settings. |
| Speech & Audio Detection | VAD model and thresholds, speech/silence durations and padding. |
| Text & Timestamp Formatting | Output segmentation, timestamp and text presentation parameters. |
| Decoding & Context | Prompt, context reuse, temperature/fallback and suppression settings. |

All six categories retain their existing explanations and validation. Custom presets save/read named local profiles with the existing file protection rules.

### Storage and automatic rollover

1. Select or retain the primary output folder and bind its intended directory identity. Set a minimum free-space reserve.
2. Connect additional SSDs or network shares using Finder. Under **Overflow output folders**, click **Add drive folder…** or **Add SMB folder…** and choose a dedicated existing folder.
3. Reorder overflow folders using Move up/Move down. Rebind explicitly if a mount identity changes. Remove from pool unregisters the folder; its files remain on the drive.
4. Run diagnostics to refresh available/unavailable status. Save configuration.
5. Start a small selected batch. Automatic rollover checks registered destinations at media boundaries, chooses eligible capacity, and may retry a space failure on another registered root. When moving partial work, validated stage lineage can be carried forward while retaining original artifacts.
6. If no eligible folder fits, the batch pauses with unfinished work retained. Reconnect storage, rerun diagnostics and use Retry / resume batch.

New control records prefer the connected volume with most free space. A pinned control-volume failure still stops safely. A positive Maximum job writes MiB allowance confines the batch to one volume. External/SMB folders must pass identity verification. Unknown scratch and output sizes can still prevent a file from fitting.

## 7. Development and verification

Implemented controls are mapped to `src/main.rs`, `src/ribbon.rs`, `src/examples.rs`, `src/library.rs`, `src/index.rs`, `src/queue.rs`, `src/storage_pool.rs` and respective stage modules. The warning-free signed ARM64 release has 132 passing standard Rust tests, 0 failures and 24 ignored. Accessibility/render checks cover navigation, stage dispatch, title/Info and retry actions. Live mounted-storage rollover, interactive playback/seek, cold Vision recognition, physical thermal changes and classifier accuracy still require acceptance testing. See [development checkpoint](DEVELOPMENT_CHECKPOINT.md).
