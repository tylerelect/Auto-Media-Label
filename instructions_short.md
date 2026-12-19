# Media Label quick guide

<!-- current-pilot-status -->
> **Current status (2026-12-16):** Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other artifacts validated; both categories were Unknown. Earlier results below may describe historical runs. [Pilot output](docs/PILOT_VALIDATION.md) · [Next work](docs/DEVELOPMENT_CHECKPOINT.md).


## Start

1. Connect the Samsung SSD and PhotoPrism server.
2. Open **Applications → Media Label**.
3. In **Stages → Media Library → Locations**, check the WebDAV originals URL and output folder. Use **Choose output folder…** to select the SSD folder. Open **Storage settings** to check the storage mode and bind the chosen directory if required.
4. Select **Run diagnostics**. Resolve failed checks before running their stages.
5. Open **Stages → Media Library** and select **Library**.

The installed app is a development build. Start with a small selection and check the results.

## Select and run

1. Choose **Library folder**, search or filter, and click a filename to select one, or use Command-click and selection boxes for multiple files. Use **Select matches** for the folder or **Select unfinished** for incomplete results. Clear old selections before changing targets.
2. Select videos and click **Estimate storage**. The estimate can contain unknowns and does not yet cover all scratch and overhead reliably.
   For a year's footage, filter by filename date, then start with a small supervised batch. Check actual output growth and available space before expanding. A year's footage is not automatically safe to run unattended.
3. Check the stage buttons at the top:
   - **Extract WAV** prepares audio.
   - **Transcribe** produces Whisper text and subtitles. It needs a validated WAV.
   - **Analyze selected frames** creates visual evidence from a few frames.
   - **Text from Video** recognizes on-screen text. It can run separately later.
   - **Classify** suggests categories and tags.
4. Click **Run** for checked stages. **Run all** runs all five stages.
5. Watch **Activity & Logs** for progress and errors. Use **Cancel active job** to request cancellation.

With no rows selected, Run targets the whole discovered library after explicit confirmation. Compatible results can be reused. **Create a new version** creates separate outputs and keeps prior ones.

## Find results

- Select one file. **Selected file · locations and results** shows its original URL, mounted path when configured, and exact validated output folders. Open or copy any saved path.
- The file table shows WAV, speech, frames, OCR and classification separately. **Done** means compatible, **Saved** means validated with reuse rechecked at execution, **Legacy** means earlier OCR, **Pending** means no current result, and **N/A** means the stage does not apply.

- **Classification Review → Load selected review** shows the category and approval controls.
- **Journal entry:** run **Transcribe**, **Analyze selected frames** with a working local model, then **Classify**. Firsthand observations and stationary diaries can qualify. Check the result before approving.
- **Text & timeline** searches saved speech, OCR, and sound evidence.
- **Activity & Logs** shows output locations and errors.
- **Results** reloads results without scanning PhotoPrism.
- **Examples** previews output paths and prerequisites without processing media.

## OCR and settings

The **Video/Image OCR** tab provides OCR selection, filters, intervals, and **Run OCR on selected media**. Default video sampling is once per second. Text shown between samples can be missed. Some resolution changes can recover by retrying in software.

For screenshots, enable still-image discovery, refresh the library, select images and run **Classify** only. Exact 1206 × 2622 and 2622 × 1206 dimensions suggest the `screenshot` tag unless camera metadata conflicts. Filter **Tag contains** by `screenshot` or use **Text & timeline → Image tags**. To find screenshot suggestions in the OCR tab, enable provisional tags. Classify does not repeat OCR.

OCR works without speech. Search its text or open **OCR food evidence** in Classification Review. OCR alone does not assign journal categories or apply labels to PhotoPrism.

**Options** contains source, Whisper, storage, Qwen, OCR, thermal/GPU, diagnostics, and PhotoPrism settings. The active configuration path appears on the settings screen. **Save configuration** creates a new configuration file; follow the on-screen launch instruction to use it later.

PhotoPrism access is read-only. Full-library output size and unattended operation remain unverified. Keep the output drive connected during jobs and review a small batch before scaling up.

Developer navigation: [Session instructions](AGENTS.md) · [Current work queue](docs/DEVELOPMENT_CHECKPOINT.md)
