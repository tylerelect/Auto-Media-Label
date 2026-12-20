<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> See [current pilot validation](PILOT_VALIDATION.md) for December 15–16 OCR and classification evidence. The acceptance requirements below still apply.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.


> **2026-12-04 round 3 development status:** See [current implementation audit](DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# Video/Image OCR, tag-first planning and interface changes

> **2026-12-04 development status (unverified):** Partial implementation: reordered stages, local tag selection, configurable interval and timestamped text export; four tabs and Options. Actual FFmpeg screenshot files, standalone images, taxonomy and accuracy acceptance remain open. [Current implementation audit](IMPLEMENTATION_AUDIT_2026-12-04.md).


**Status:** proposed implementation, not completed code. Baseline: Media Label v0.4.4, source archive commit `2d38b17e1243eb2a88f6b651e112c8a71d89efc9`. This specification supersedes earlier recommendations that made in-memory OCR the default or placed OCR before classification. Keep all existing data-protection requirements. Storage planning and thermal protection remain P0 release gates.

## 1. User workflow and navigation

Top-level tabs, in this exact order:

1. **Stages** — discovery, selection, processing, review and activity.
2. **Examples** — independent stage preview, actual/projected paths and descriptions, no Run buttons.
3. **Video/Image OCR** — choose media by existing tags/categories, see OCR recommendations, configure sampling, estimate storage, run OCR and search/view its outputs.
4. **Options** — settings only, with a second navigation row (Application, Storage, Whisper, Qwen, OCR, Thermal & GPU, PhotoPrism, Diagnostics). Keep existing appearance control and all six Whisper categories/presets. Separate Qwen from general application settings. Persist settings, do not create conflicting copies. Preserve current controls for Apple Vision only, SoundAnalysis, local models, tools and automatic processing.

Use consistent refresh icons/actions: Library (refresh icon; read-only discovery), Results (refresh icon; validate saved artifacts), Refresh Tags (reload local reviewed tag state), Refresh Evidence (rebuild/refresh validated search), and diagnostics. Opening tabs or refreshing saved results must not trigger inference, downloads or new versions. Keep cancellable background jobs and clear target counts. Explicit confirmation for entire-library jobs. Use compact sentence-case labels, keyboard focus, accessible help and light/dark themes.

### Stage order

`Extract WAV → Transcribe → Analyze selected frames → Classify / suggest tags → Video/Image OCR`

Classification must be able to run without full-video OCR. The user should see previously approved tags, existing source tags (if accessible read-only), or newly suggested tags before deciding which media deserves full OCR. OCR-only selection remains valid; do not require WAV, Whisper or Qwen. A combined run can execute OCR last for an explicitly selected set; if it uses a tag-based policy, evaluate after classification and pause for review when tags are uncertain. Automatic jobs follow the same dependency order, and should not silently enable OCR or tagging. For legacy plans preserve stage identities rather than changing the meaning of persisted numeric/positional flags. Keep old run IDs/artifacts.

### Clarify the two stage checkboxes (Stages and Examples)

| Existing | Proposed label | Help text / behavior |
|---|---|---|
| Include required WAV | Automatically extract required audio | If a selected speech or sound stage needs audio, use a compatible saved WAV or create one if missing. Does not create audio for OCR-only processing. Without permission, show missing WAV as a blocked dependency. Silent media is not applicable. Applies to automatic jobs where configured. |
| Create a new version | Reprocess completed stages | Run the selected stages again even if compatible saved results exist. Save a separate version; never overwrite prior files. Off = reuse validated compatible outputs. Show additional storage and dependent-stage consequences. |

Keep the existing default behavior unless deliberately migrated. Both controls have a short always-visible explanation or accessible info tooltip; show resolved per-file decisions underneath. Examples uses independent preview state. A valid saved WAV can be reused when prerequisites are needed; explicitly explain how forced runs affect prerequisites, rather than silently regenerating them.

## 2. Tag-first OCR recommendations

Existing tags should lead the decision, not full OCR. Keep distinct provenance: approved local tags/review decisions, source tags retrieved read-only if supported and authorized, and provisional suggestions. Do not treat a model suggestion as an approved tag or modify PhotoPrism labels. Persist provenance, revision, evidence and version of policy. New suggestions must not overwrite user corrections. Stale or conflicting tags are flagged.

Use already available source metadata, audio/speech (if selected/available), SoundAnalysis, selected-frame Vision and optional selected-frame Qwen. Reuse `classification.rs` and existing evidence validation. Add a media-form classification/tag vocabulary alongside existing topical categories: e.g. Reel/short social video, Journal entry, Screen recording, Screenshot/still image, Audio-only recording, Other, Unknown. Preserve existing journal-programming and topic labels. Do not assert journal entries based on file size alone: size depends on duration, resolution, bitrate and codec. Long duration, speech-dominant diary-style reflection, sparse selected-frame text and stationary visual evidence may support a journal suggestion; portrait layout, short duration, caption-rich frames and social UI may support a reel suggestion. Audio-only cannot contain video text but is not necessarily a journal. Use missing evidence as unknown, never negative proof. Cite actual metadata or evidence snippets for each suggestion and abstain when ambiguous.

In Video/Image OCR tab:
- Filter by approved/existing tag, provisional tag (explicit opt-in), media kind, processing status, filename/date/size, text search, and current OCR status. Support multiple selected tags and clear AND/OR semantics. Display counts before Run.
- Per-tag recommendation table editable by user, with interval, action and explanation. Suggested initial policy: reels/screen recordings/screenshots = Recommend OCR; journal = Review/optional OCR; actual audio-only = OCR not applicable; unknown/untagged = review. Never exclude journal videos outright because some contain text. Manual selection overrides a recommendation without changing tags.
- Default to recommendation-only; show the exact affected media, estimated outputs and rationale, then user chooses Run. Optional predetermined policies may run on approved tags only after explicit enablement. Model-only automated eligibility decisions remain disabled until the acceptance gate below is met for the relevant tag classes. No automatic destructive action, deletion, retagging or original modification.
- Allow review/correction of tags before OCR. Provide optional post-OCR suggestion refinement using validated on-screen evidence, as a separate opt-in review action; it must not create a circular Classify→OCR→Classify loop or silently change prior approved labels. Preserve speech vs visible text provenance. If added, fingerprint refinement with the OCR artifact version.

### 99% tagging accuracy gate

99% is the user's target, not a measured result or a guarantee. Establish a user-approved, manually labeled representative test corpus, split into development/calibration and held-out evaluation by recording/source group to avoid leakage. Include each class, ambiguous examples, unusual codecs/orientations, reels with speech, long captions, journals with text, silent videos, audio-only recordings, and screenshots. Compare predictions with human reference; show per-class precision, recall, confusion matrix, coverage/abstentions, sample counts, confidence intervals and false-exclusion rate. Measure OCR recommendation errors separately, especially actual text-rich videos wrongly skipped. Accuracy alone on an imbalanced library is insufficient. Aim for ≥99% overall accuracy and ≥99% precision for any tag that autonomously drives a decision, with adequate class support and confidence intervals; do not represent a small perfect sample as statistical proof. For autonomous exclusion, also require a validated ≥99% recall for OCR-worthy items and explicitly accepted risk; prefer no autonomous exclusion. Report both evaluated and abstained items. Threshold calibration, held-out tests and user approval are required before enabling model-only automation. If gate not met, keep review-only/manual behavior; do not fabricate probabilities or reduce coverage silently to claim success. Record model/heuristic version and revalidate after changes.

## 3. Configurable screenshot extraction → OCR

The requested simple pipeline is concrete: FFmpeg extracts the sampled images into a per-video folder, then Apple Vision reads **every extracted image** in chronological order. Frame extraction is a real processing step, not merely an optional export feature. Final text is timestamped and searchable. Retaining the intermediate files after successful processing is a separate storage choice.

- Default interval **1.0 seconds**; presets **0.5**, **0.7**, **1.0**, **2.0** seconds and custom positive integer milliseconds (proposed UI bounds 100–60,000 ms; display seconds). Store integer `sample_interval_ms`; no cumulative floating-point drift. Use Options → OCR default, with per-run override in Video/Image OCR and the stage plan; Examples previews effective settings without changing them. Do not hardcode one-second counts in helper, profile, writer, validator, fingerprint or UI. Old 1 Hz artifacts retain their original meaning.
- For video presentation duration D and step S, requested slots are k×S for k≥0 while k×S<D; expected slots = ceil(D/S) when duration known and positive. Example 2.1 seconds at 0.7 seconds: 0, 0.7, 1.4; 2.1 excluded. A positive short clip has slot zero. Use actual decoded presentation timestamp/time base (and media-relative origin) separately from requested slot. Never call a rounded or regenerated FFmpeg timestamp the exact original PTS. Store integer ticks and rational time base where available, plus normalized milliseconds for UI. VFR, duplicates, offsets, rotation, gaps, truncated input and audio tails require explicit handling. Missing slots have explicit status; repeated presented frame may have multiple observations; exact-pixel duplicate OCR may be reused, but each slot/image remains accounted for. Fixed-rate sampling misses brief text between samples, and recognition may fail even for sampled text.
- Reuse existing FFmpeg/FFprobe and sandboxed local/cache/mounted or read-only WebDAV bridge. Prefer single sequential decode, VideoToolbox when verified/supported, software fallback; avoid seeking once per image or launching Vision once per image. Do not start a second full video decode just to extract the same images. Retain current native AVFoundation as tested alternative or compatibility path; both must honor identical sampling contract. FFmpeg `fps` is useful to prototype image extraction but rewrites timestamps; production must pair selected images with original decoded PTS and presentation bounds using current sampler or proven equivalent. Verify exact pairing, not just file count. Do not infer timestamps from numbered filenames.
- Use lossless full-resolution PNG (or measured equivalent lossless format) and correct orientation. OCR with existing persistent Apple Vision worker, `.accurate`, literal and corrected candidates, confidence and bounding boxes. Do not downscale small text silently, apply fuzzy correction to usernames, or run Qwen per image. User-visible final text should remain simple; preserve raw evidence separately. File-based worker can consume images in bounded batches as they are written; use a simple sequential folder reader with sidecar order. No unnecessary duplicate recognition or process/model initialization. If an in-memory fast path is offered later, it is a distinct explicit alternative with identical outputs and benchmarks, not a replacement for this requested workflow.
- Dedicated scratch folder named for video, with safe source identity and immutable run ID. Use bounded chunked extraction/recognition when full-video intermediate images do not fit. Process each complete image once; release only current-job scratch after consumption/checkpoint when retention off. Default proposed retention **remove temporary screenshots after validated use** to protect storage; expose **Keep extracted screenshots** separately and preview cost. If user keeps them, publish them as validated artifacts, never remove previously saved images. Scratch deletion is restricted to newly created job-owned files; no cleanup of prior exports/originals. Pause/cancel between bounded units, clean up or mark partials according to existing journal, no success for incomplete runs. On mount loss stop, no fallback local writes. Preserve read-only source access and no downloads of models.

### Output layout and simple final text

Use existing `safety::mirrored_parent` / `new_media_run`; schematic (source name included, source hash/run ID protect collisions):

```text
<output-root>/ocr/by-source/<mirrored-source>/<media-key>/<run-id>/
  manifest.json
  profile.json                 # use existing profile artifact name if different
  samples.jsonl
  intervals.jsonl
  ocr.csv
  ocr.txt                      # new readable timestamped text
  frames.jsonl                 # image/slot/PTS mapping
  frames/<sanitized-video-name.mp4~hash>/
    000000000ms.png
    000000700ms.png
    000001400ms.png
```

If retention is off, images are staged in bounded job scratch and not in the final artifact; mapping indicates removed scratch, never links to nonexistent evidence. File name uses requested timestamp for deterministic ordering; sidecar includes original PTS, actual normalized time, sample ID, source identity, image path or retained=false, hash/size if retained, status. Keep manifest and validator consistent. Example `ocr.txt` for a 0.7 s run:

```text
[00:00:00.000] Registration opens Friday
[00:00:00.700] Registration opens Friday
[00:00:01.400] Registration closes Monday
[00:00:02.100] (no text detected)
```

Illustrative only; timestamps displayed here are actual normalized frame PTS when equal to slot time. Otherwise show actual plus requested slot (e.g. `00:00:00.683 (sample 00:00:00.700)`). Use one readable timestamped block per slot, including blank/missing states; preserve all recognized lines in reading order. Keep existing interval CSV/JSONL and offer sample CSV with requested/actual timestamp, text, confidence, status; CSV formula-injection protection. Do not mix OCR into Whisper TXT/SRT. Search supports literal substrings, punctuation, usernames, case handling, tag filters, source/time, jump to media, and opening retained screenshot if present. Merged observations remain optional readable view, never claim continuous visibility between samples. Reuse legacy OCR evidence; new interval/retention settings invalidate new-run reuse where incompatible without deleting older results.

## 4. Standalone screenshots and still images

Separate real library image OCR (not just frames from a video). Extend read-only discovery to supported PNG/JPEG/HEIC/TIFF/WebP etc with verified actual decoding, media kind and orientation; distinguish animated files (explicit first-frame-only or unsupported until implemented), actual audio-only media (if discovered by new media kind), and videos. Preserve backwards compatibility for old Media records. OCR still image once using same Vision worker; no fake video time or FFmpeg conversion when not necessary, capture date separately. No audio, Whisper, or Qwen requirement. Same tags, storage preflight, per-media artifacts, immutable runs, progress, validation and search; mixed batches respect stage applicability. Size/pixel limits, corruption handling and cancellation mandatory. Add standalone audio discovery only if implemented/tested; otherwise clearly state unsupported, not a journal tag inferred from an unavailable file.

## 5. Exact files to modify in baseline

Paths below exist in the supplied archive unless marked new. Functions/structs are orientation points; inspect call sites before changing. No source code modified in this documentation package.

| Files | Required change |
|---|---|
| `src/main.rs` | `RUNNABLE_STAGES`, `selected_stages`, header, `show_stage_controls`, current options routing and UI tests: four top tabs; OCR page with tag filters/review, interval and retention, preflight, job controls; classification before OCR; replace fragile parallel positional stage/readiness arrays or map by stage identity; clear checkbox labels. Update scheduling, resume, stage status, readiness and source counts. |
| `src/ribbon.rs` | Existing `MENUS`, `navigation`, `stage_checkbox_saved`, `refresh`: subnavigation, icons and keyboard behavior, dynamic interval tooltip; keep PhotoPrism and Diagnostics. |
| `src/config.rs`, `config.example.toml` | Backward-compatible OCR interval, retention, policy, options and default storage settings; validate bounds, preserve Whisper/Qwen profiles; no user-specific absolute path in shipped default. |
| `src/stage_plan.rs`, `src/queue.rs`, `src/journal.rs` | `automatic`, `resolve`, `needs_wav`; canonical stage order for manual/auto, approved-tag gating, snapshot settings and policy, compatible legacy resume, per-media skip/review states and bounded checkpoints. |
| `src/ocr.rs` | `Profile`, `validate_profile`, `validate_sample`, `Writer`, `ToolProfile::fingerprint`, `analyze`, `FrameSampler`, `fallback_decode`, `validate_saved`, legacy readers: remove fixed 1000ms, implement actual PTS sidecar, image staging/reader, readable TXT/sample CSV, validation/reuse and bounded scratch. |
| `native/diagnostics.swift` | Existing image OCR and persistent worker protocol: accept interval/slot metadata, read sampled images or equivalent buffer, preserve full resolution/orientation/candidates; keep selected-frame path independent. Bump protocol only if required and test. |
| `src/process.rs`, `src/stream.rs`, `src/webdav.rs` | Sandbox FFmpeg/image I/O, bounded stdout/sidecar, cancellation-aware streaming, format/media-kind discovery and metadata. `webdav::Media`, `is_video`/scan must support stills without breaking old serialized media. |
| `src/classification.rs`, `src/pipeline.rs`, `src/review.rs`, `src/vision.rs`, `src/vlm.rs`, `src/photoprism.rs` | Preserve classification/suggestion evidence, add media-form tags/provenance, metadata and review-before-OCR; optional post-OCR refinement is separate. Verify read-only source tags if available, no label writes. Qwen remains selected frames, no model download. |
| `src/library.rs`, `src/index.rs` | Tag/media-kind and OCR-status filters, validated existing results, timestamped text search (including legacy), image result display; no stale index after policy or root change. |
| `src/inventory.rs`, `src/examples.rs`, `src/reuse_preview.rs`, `src/safety.rs` | Shared output inventory and plan, correct frame/scratch paths and counts, new files/conditional retention, version compatibility, mount pinning, disk budgeting and validation. Examples same header with no Run. |
| `src/thermal.rs`, `src/whisper_worker.rs`, `src/pipeline.rs`, `src/vlm.rs` | Implement P0 thermal spec; GPU-first pause/safe fallback/resume; frame extraction and OCR cooperate at bounded boundaries; do not claim Apple Vision backend control if unsupported. |
| `src/storage_plan.rs` (proposed new), `src/ocr_ui.rs` or `src/tag_policy.rs` (optional new) | Small pure planner/policy or UI module only where it removes complexity; do not duplicate pipeline, UI settings, or stage resolver. |
| `src/integration_tests.rs`, `tests/ocr_fixture.py`, `tests/ocr_raw_transport.py`, `tests/ocr_worker.py`, `tests/score_vision.py`, `tests/edge_cases.py`, `tests/external_smoke.py` | Interval, PTS, actual frame mapping, tagging, stills, storage, thermal, UI, cancellation and regression coverage. Add held-out tag evaluator and fixture manifest if needed; no private media in source ZIP. |
| `scripts/build-prod.sh`, `.github/workflows/ci.yml`, `native/Info.plist` (if required), `launch_build_release` | Verify native worker/protocol/build dependencies and installed app; preserve successful launch workflow. |
| `README.md`, `docs/DEVELOPMENT.md`, `docs/FEATURE_CHECKLIST.md`, `docs/FINAL_AUDIT.md`, `docs/FUTURE_DEVELOPMENT.md`, `docs/video-ocr.md`, `CODEX_TEST_HANDOFF.md`, `TEST_RESULTS.txt`, `CHANGELOG.md` | Update actual behavior, settings, install/upgrade, legacy support, tested status, performance and unresolved checks after implementation. |

## 6. Acceptance tests and priority order

1. P0 storage and thermal specifications first: projected final and peak scratch fit, user approval for unknowns, no unexpected disk writes, mount loss cancellation, GPU-first pause/fallback/resume and actual measured behavior. Include new interval/frame count and image retention in storage estimator. Never start full-library inference automatically.
2. UI: exact tab order, Options categories, preserved all settings and controls, clear WAV/version help, preview with no side effects, all 32 combinations and mixed selection, forced versions preserve old artifacts, tag filters and safe target counts. Confirm user can classify first, review tags, choose OCR later; OCR-only works with no tags.
3. Synthetic 6-second captions + speech, intervals 1000/700/500 ms and custom, fractional duration/subsecond/VFR/rotation/duplicate/gap/offset/audio-tail/invalid format; verify requested slots, actual PTS, frame folder and sidecar mapping, every extracted image OCR'd or explicitly error/reused. Compare existing native and FFmpeg sample selection. Verify no repeated full decode, no per-image worker launch, safe memory/scratch limits. Short flash can be missed. TXT/CSV and search correct. Test retained and temporary images, cancellation, ENOSPC, SMB/SSD removal in disposable environments, no index publication for incomplete outputs.
4. Tag accuracy gate above, including confusion and false-exclusion metrics. No audio-only OCR, no size-only journal assignment; explicit unknowns, reviewed tags preserved; stale and conflicting evidence handled; no unapproved automatic decisions. Separate optional refinement validated against OCR provenance. Still images including orientation, corrupted/oversized input, mixed batches and source-read-only behavior.
5. Run all unit, external, ignored native tests with actual prerequisites; measure on M3 Max representative approved clips for per-stage wall time, OCR precision/recall, tag quality, memory, output/scratch bytes and thermal pressure. Compare screenshot transport and existing in-memory path without claiming fastest absent measurements. Verify app installed in Applications. Document all results and blockers; no 99% claim before evidence.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)


## OCR pilot follow-up (2026-12-16)

Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other stage artifacts validated; categories remained Unknown. See [detailed pilot output](PILOT_VALIDATION.md). Real-video OCR acceptance remains open.

## Standalone screenshot dimension rule — 2026-12-17

With still-image discovery enabled, Classify reads metadata from the verified mounted or cached original through the native ImageIO helper. Standard WebDAV listings do not supply pixel dimensions and scanning still does not download images simply to obtain them. The immutable classification report records actual width and height, screenshot/camera metadata flags, source SHA-256 and evidence-backed tags. PNG, JPEG, HEIC/HEIF, TIFF and WebP use the existing single-image format, byte and pixel bounds.

Exactly 1206 × 2622 or 2622 × 1206 pixels is strong screenshot evidence. Explicit screenshot metadata can also support other dimensions. Camera make/model, exposure time or focal length are contradictory evidence and suppress the screenshot proposal. The rule runs without OCR, Qwen, Whisper or SoundAnalysis. Still images already supported OCR; there was no separate standalone screenshot visual classifier. Existing video classification and visual heuristics remain independent.

Classify generates `media-form:still-image` and, when supported, the secondary `screenshot` tag. The topic stays Unknown. These are provisional proposals, not proof of screenshot provenance or approval to change PhotoPrism. Select Classify alone to backfill existing stills without repeating completed OCR. Compatible metadata runs are reused; forcing a run creates a separate immutable version. In Library filter Tag contains `screenshot`, or search Text & timeline → Image tags. In Video/Image OCR enable provisional tags and filter by `screenshot`. Manual still-image tag review is still open.
