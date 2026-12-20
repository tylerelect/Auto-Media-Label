<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> See [current pilot validation](PILOT_VALIDATION.md) for December 15–16 OCR and classification evidence. The acceptance requirements below still apply.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.


> **2026-12-04 round 3 development status:** See [current implementation audit](DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# P1 — Configurable video/image OCR completion

> **2026-12-04 development status (unverified):** Standalone image discovery and processing remain unimplemented. Video OCR interval and timestamp text output have partial source changes only. [Current implementation audit](IMPLEMENTATION_AUDIT_2026-12-04.md).


**Updated requirement:** [VIDEO_IMAGE_OCR_AND_TAGGING.md](VIDEO_IMAGE_OCR_AND_TAGGING.md) is authoritative for the tag-first workflow, configurable sampling, actual screenshot extraction as an OCR processing step, artifact schema, exact file map, UI and tests. The existing 1 Hz implementation is the baseline, not the finished feature.

FFmpeg is already integrated. Extract sampled screenshots into a safe per-video, per-run directory, then process every image with the persistent Apple Vision worker. Use bounded batches and actual original PTS mapping. Default interval 1.0 s, presets 0.5/0.7/2.0 s and custom milliseconds. Keeping screenshots after OCR is a separate setting; extraction itself is not optional in the requested file-based path. Maintain native compatibility and measure both approaches. No automatic full cache or model download.

Keep independent OCR, accurate full-resolution recognition, confidence and alternatives, literal search, conservative merged observations, source-labelled timeline and immutable results. Add readable timestamped `ocr.txt`. OCR is last after Classify when both selected; manual OCR-only runs remain independent. Tags/review precede automated recommendations; never claim 99% tag accuracy without held-out evaluation.

## Standalone screenshots and images (separate missing feature)

The user also requires OCR of original screenshot/image files, not just screenshots extracted from videos. Add image discovery via read-only WebDAV MIME/extension and validated decode (PNG, JPEG, HEIC, TIFF and WebP where native support exists; do not claim support without tests). Distinguish MediaKind with backward-compatible defaults for old video records. Reuse media keys/revisions, cache/mounted/direct policy, native Vision image request, artifacts and local index; no Qwen requirement or audio conversion. A still image is a single observation with no video timestamp (display **Image**, not a fabricated time range), optional capture date separately. Animated images require a separate policy; mark unsupported or explicitly first-frame-only, never silently treat as full animation OCR. Bound bytes, decoded pixels and metadata; handle EXIF orientation, malformed files, unsupported types. Keep stage applicability clear; image OCR stage/option alongside Text from Video, disable nonapplicable audio stages for images and handle mixed batches. Use separate schema or media kind discriminator; search across image/video text, open source metadata/local permitted preview, preserve legacy records and index. Include image output and scratch in storage budget, read-only source and same thermal/cancellation rules.

## Acceptance gates

1. Synthetic six-second video: ALPHA 100 from 0–2 and 4–6, ALPHA 101 from 2–3, blank at slot 3, FLASH 3.2–3.5, overlapping speech and sound. Six slots, two ALPHA 100 intervals, distinct ALPHA 101, FLASH may be missed; actual decoded timestamps recorded. Speech and sound remain separately labelled; original TXT/SRT unchanged.
2. Native/fallback parity for VFR, gaps, duplicates, rotation, nonzero/negative PTS, subsecond, audio tail, format failures and direct-stream/cached input. No fabricated samples; exact duplicate reuse preserves slots. Test literal usernames and small text. Full-resolution OCR remains lossless and orientation-correct.
3. Temporary mode extracts and processes each observed image but retains no final screenshot exports; keep mode publishes one validated file per observed slot in the correct per-video folder. Same basename in two source paths cannot collide. Cancel/ENOSPC/disconnect leaves no successful partial manifest, no unintended output root. Budget includes actual file count, scratch and retry growth.
4. Standalone PNG/JPEG/HEIC screenshots with known text, rotated EXIF, corrupted/oversized input, mixed image/video batches, no audio, reuse and legacy search. Text search finds both image and video and opens appropriate evidence; damaged artifact cannot block unrelated valid search.
5. Verify Examples and artifact inventory, output paths, screenshots controls, refresh, timeline, progress/cancellation and all stage combinations and configurable intervals. Measure approved real clips on M3 Max: OCR quality (known expected strings), seconds/video minute, sampled frames/sec, peak memory, transfer, output size with temporary/retained screenshots, native vs fallback. Verify actual GPU use only with instrumentation. No complete-library unattended run before P0 gates and pilot pass.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)


## OCR pilot follow-up (2026-12-16)

Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other stage artifacts validated; categories remained Unknown. See [detailed pilot output](PILOT_VALIDATION.md). Real-video OCR acceptance remains open.
