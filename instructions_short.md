# Media Label quick guide

<!-- current-pilot-status -->
> **Current status (2026-12-16):** Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other artifacts validated; both categories were Unknown. Earlier results below may describe historical runs. [Pilot output](docs/PILOT_VALIDATION.md) · [Next work](docs/DEVELOPMENT_CHECKPOINT.md).


## Start

1. Connect the Samsung SSD and PhotoPrism server.
2. Open **Applications → Media Label**.
3. Select **Options → Storage**. Confirm **Output root** is `/Volumes/Samsung PCIE 500g/Media Label Output` and **Local / other storage** is selected.
4. Select **Run diagnostics**. Resolve failed checks before running their stages.
5. Open **Stages → Media Library** and select **Library**.

The installed app is a development build. Start with a small selection and check the results.

## Select and run

1. Search or filter the library. Check the boxes beside the videos to process. Use **Clear selection** before changing targets if needed.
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

- **Classification Review → Load selected review** shows the category and approval controls.
- **Journal entry:** run **Transcribe**, **Analyze selected frames** with a working local model, then **Classify**. Firsthand observations and stationary diaries can qualify. Check the result before approving.
- **Text & timeline** searches saved speech, OCR, and sound evidence.
- **Activity & Logs** shows output locations and errors.
- **Results** reloads results without scanning PhotoPrism.
- **Examples** previews output paths and prerequisites without processing media.

## OCR and settings

The **Video/Image OCR** tab provides OCR selection, filters, intervals, and **Run OCR on selected media**. Default video sampling is once per second. Text shown between samples can be missed. Some resolution changes can recover by retrying in software.

OCR works without speech. Search its text or open **OCR food evidence** in Classification Review. OCR alone does not assign journal categories or apply labels to PhotoPrism.

**Options** contains source, Whisper, storage, Qwen, OCR, thermal/GPU, diagnostics, and PhotoPrism settings. The active configuration path appears on the settings screen. **Save configuration** creates a new configuration file; follow the on-screen launch instruction to use it later.

PhotoPrism access is read-only. Full-library output size and unattended operation remain unverified. Keep the output drive connected during jobs and review a small batch before scaling up.

Developer navigation: [Session instructions](AGENTS.md) · [Current work queue](docs/DEVELOPMENT_CHECKPOINT.md)
