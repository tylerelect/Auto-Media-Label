# Media Label instructions

<!-- current-pilot-status -->
> **Current status (2026-12-16):** Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other artifacts validated; both categories were Unknown. Earlier results below may describe historical runs. [Pilot output](docs/PILOT_VALIDATION.md) · [Next work](docs/DEVELOPMENT_CHECKPOINT.md).


Media Label finds videos in a PhotoPrism library and creates local audio, transcripts, text recognition, and classification results. The current app is a development build. Begin with a small batch and review its results before processing a large library.

## Open and prepare

1. In Finder, open **Applications**, then **Media Label**.
2. Connect the output drive and the PhotoPrism server.
3. Open **Stages → Media Library → Locations**. Check the WebDAV originals URL. **Edit source URL** opens the source settings, and **Choose source folder…** selects a mounted folder matching the WebDAV originals. A favorites page is not a WebDAV folder.
4. Use **Choose output folder…** to select an existing separate folder on the desired drive. For this Mac, the intended folder is `/Volumes/Samsung PCIE 500g/Media Label Output`. **Storage settings** opens the storage mode and binding controls. Select **Local / other storage** for this USB drive.
5. If the app asks to bind the output directory, verify the path and choose **Bind intended output directory**. Follow the on-screen instructions to save the configuration.
6. Click **Run diagnostics** and check the stages you want show as available. Keychain may request permission to read the saved credential.

**Saving settings:** The screen shows the active configuration path and a **Save new config** path. **Save configuration** creates a new file and preserves existing configurations. Launch with that new path as instructed on screen to use it later. Changing fields alone does not prove they will persist after restart.

HTTP sends credentials and media without encryption. Use it only on a trusted network.

## Find media

Open **Stages → Media Library** and select **Library**. This reads the source listing. Choose a discovered **Library folder** to filter that folder and its descendants, then use search and filters to narrow by filename date, size, category, tag, and processing status. Dates depend on recognizable filenames. Click a filename to select one file, use Command-click or selection boxes to select multiple files, or use **Select matches** and **Select unfinished**. Changing a filter does not clear earlier selections; use **Clear selection** when needed.

Select exactly one file to see **Selected file · locations and results**, including its actual WebDAV URL, mounted original path when configured, and validated output folders by stage. Use Finder or copy-path buttons. The table shows the completion state of each stage independently and the saved-result counts for the current filter. Done means a compatible result, Saved means a validated result whose reuse is checked at execution, Legacy means earlier OCR, Pending means no validated current result and N/A means the stage does not apply.

**Results** reloads saved results. **Recover scan** rebuilds a scan without using the previous snapshot. **Resume batch** resumes an interrupted batch when available. **Benchmark Whisper** and **Benchmark vision** measure a selected item with their configured tools.

## Estimate storage

Select videos and click **Estimate storage**. The app reads limited metadata to improve its estimate. Review unknown values, the selected stages, and available space before starting. The forecast is preliminary: scratch space, overhead, and complete per-volume estimates are not fully verified. Output size and processing time vary with duration, settings, and media content.

For a year's footage, filter by filename date and start with a small supervised batch. Check actual output growth and free space before expanding. A year's footage is not automatically safe to run unattended.

## Run stages

Check the desired stage boxes and click **Run**. The current selection determines the targets. With no selection, the app requires confirmation before targeting the whole discovered library. **Run all** selects every processing stage. Progress and errors appear in **Activity & Logs**. **Cancel active job** requests cancellation; **Pause after current videos** pauses an eligible batch at its boundary.

- **Extract WAV** creates audio for later processing.
- **Transcribe** uses Whisper to create text and subtitles. It needs a validated WAV. Select **Extract WAV** or enable the required-audio option when needed.
- **Analyze selected frames** samples a few video frames for visual evidence. Optional Qwen settings control local model analysis.
- **Text from Video** recognizes visible text at scheduled intervals. The default is one second. It can run later, independently of transcription.
- **Classify** suggests categories and tags using available evidence. Review suggestions before relying on them.

Compatible completed results can be reused. **Create a new version** or **Reprocess completed stages**, where shown, keeps previous results and creates another version. Silent videos may not produce a transcript. Review empty or inaccurate transcripts.

## Review and search results

- **Activity & Logs** shows progress, errors, and output locations. Use **Copy error** when asking for help.
- **Classification Review → Load selected review** opens the local result for approval or rejection. Music annotations can be exported when supported evidence exists.
- **Journal entry** can include a narrated everyday observation or a stationary diary. Run **Transcribe**, **Analyze selected frames** with a working local model, then **Classify**. Check the suggestion and change it if the evidence is ambiguous.
- **Text & timeline** searches saved speech, OCR, and sound evidence. Select a video to inspect its timeline.
- **PhotoPrism integration** verifies a selected record and saves a local label preview. It does not apply labels to PhotoPrism.

## Video/Image OCR

Use the **Video/Image OCR** tab to filter media, select items, adjust applicable intervals, estimate storage, and choose **Run OCR on selected media**. The OCR settings control sampling and optional screenshot retention. Still-image discovery must be enabled in **Options → Application settings**, followed by a library refresh.

OCR can miss text that appears between samples or is unclear. Some changes in video resolution can recover by retrying in software. Unsupported inputs can still fail safely. Inspect results before depending on them.

For screenshots, enable still-image discovery, refresh the library, select images and run **Classify** only. Exact 1206 × 2622 and 2622 × 1206 dimensions suggest the `screenshot` tag unless camera metadata conflicts. Filter **Tag contains** by `screenshot` or use **Text & timeline → Image tags**. To find screenshot suggestions in the OCR tab, enable provisional tags. Classify does not repeat OCR.

OCR works without speech. Search recognized text or use **OCR food evidence** in Classification Review to inspect timestamped cues and manually approve **Food** or **SF – food**. OCR alone does not assign journal categories or apply labels to PhotoPrism.

## Examples and options

**Examples** previews stage combinations, prerequisites, and projected output paths without starting a processing job. Its selections are separate from the running stages.

**Options** contains application and source settings, Whisper configuration and presets, storage, Qwen, OCR, thermal/GPU settings, diagnostics, and PhotoPrism integration. Use the explanations beside Whisper controls when changing settings. Qwen requires locally available model files and a compatible runtime. The app does not download models automatically. Thermal controls set cooling and recovery behavior; real hardware transitions remain under validation.

## Troubleshooting

- **Source unavailable:** Check PhotoPrism, the URL, network, account, and Keychain access. Run diagnostics again.
- **Output unavailable:** Reconnect the selected drive, confirm the exact output path, and rerun diagnostics. Check available space before retrying.
- **Run disabled:** Select a stage and media, verify diagnostics, and satisfy any WAV prerequisite. Confirm the whole library only when intended.
- **Job failed or interrupted:** Open **Activity & Logs**, review the error, reconnect any required storage, and use **Resume batch** or retry the affected stage. Existing results are retained.
- **Unexpected transcript or tags:** Review the source and saved evidence. Speech recognition, music detection, OCR, and classification can make mistakes.

Keep PhotoPrism originals and the output drive connected during processing. Do not disconnect the output drive during a job. Full-library storage forecasts, physical interruption recovery, and unattended operation are still being validated.

Developer navigation: [Session instructions](AGENTS.md) · [Current work queue](docs/DEVELOPMENT_CHECKPOINT.md)
