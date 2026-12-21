<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> See [current pilot validation](PILOT_VALIDATION.md) for December 15–16 OCR and classification evidence. The acceptance requirements below still apply.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.

> **2026-12-04 round 4:** Cancellation-aware WebDAV transport and per-attempt retained-storage observations implemented in source; new Rust tests not run. No priority release gate accepted. See [round 4 audit](DEVELOPMENT_ROUND4_AUDIT.md) and current `TEST_RESULTS.txt`. Previous results below are historical.


> **2026-12-04 round 3 development status:** See [current implementation audit](DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# P0 — Output storage planning and mount safety

## Registered overflow output folders — 2026-12-21

Options > Storage accepts multiple explicitly chosen output directories, including Finder-mounted SMB shares. The primary folder retains first priority for new media. Each registered folder has a saved directory identity and optional SMB requirement; disconnected or replaced folders are excluded. Rebind a changed mount explicitly. Processing checks available space above the configured reserve at each media dispatch, and retries a space failure on another eligible folder when the batch control root remains healthy. If all eligible folders are exhausted, the queue pauses with unfinished items retained. Files are processed serially when overflow is enabled. A positive cumulative job write allowance restricts the job to one output volume to retain its existing accounting guarantee.

New batch control records and derived indexes prefer the connected volume with the most free space. Resume finds unfinished plans across registered roots. Discovery uses the newest available snapshot; the library and evidence search resolve each media record through its validated current artifact lineage. When unfinished media moves to another folder, validated prior stage files may be copied there, with verified hashes and manifests published last; source artifacts remain immutable. A full forced run can create a fresh lineage at the destination. Existing outputs on an offline folder become accessible on reconnection after identity verification.

The dispatch threshold includes known source cache size, known audio payload, observed carry-forward bytes and headroom. It is not an allocation guarantee for unknown scratch or retries. Mount loss affecting the queue's control volume still stops the job safely. Physical SMB and removable-drive rollover require an actual mounted-volume pilot.

> **2026-12-04 development status (unverified):** Partial implementation: metadata-only shared forecast and in-process mount lease. No enforced budgets, per-volume fit, calibrated scratch/output estimates, or physical mount acceptance yet. [Current implementation audit](IMPLEMENTATION_AUDIT_2026-12-04.md).


Status: proposed. Baseline `2d38b17` shows source bytes (via `library::known_source_bytes` and `source_size`), a configured output root, SMB guard and `safety::free` checks. These are not a generated-output budget. `webdav::Media` has optional source bytes but no duration; a listing cannot predict WAV, OCR or screenshots from original file sizes alone.

## User experience

Before any inference or full original download, display a shared batch storage plan in Stages and Examples. Refresh Library discovers metadata only; a separate explicit **Estimate storage** action may obtain bounded read-only FFprobe metadata (range reads, no analysis or media caching). Show progress, cancellation, unknown counts and last scan time. No remote probes merely by opening Examples. Permit inspecting each video's planned/reused outputs and paths. A small approved calibration batch is optional, not a hidden prerequisite or automatic processing.

Options: output root local folder, mounted external SSD or mounted SMB share. Suggested existing user-created folder: `/Volumes/Samsung PCIE 500g/Media Label Output` (confirm and save in UI; do not hardcode a private path into shipped defaults or claim it is selected). Keep one centralized tree for outputs, manifests, review, job state and index snapshots using existing layouts; scratch location and cache explicitly configurable with their own budgets. Do not silently fall back to internal disk or source path when the mount vanishes. Display actual selected volume, available space, expected new outputs, temporary peak, reserve, projected remaining space, and whether plan fits. MB below 1 GB, GB at or above 1 GB, decimal units; byte counts internal, precision/rounding clearly labelled.

Latest user-provided scan: 6,282 videos, 587.853 GB listed originals (earlier snapshot 6,269). Prior SSD free-space report 218.67 GB is historical, not current capacity. Direct streaming does not need all 587.853 GB locally. Caching the full library could exceed that drive's available space. Do not treat listed original bytes as output estimate or actual network traffic.

## Planner contract

Extend `stage_plan.rs`, `inventory.rs`, `reuse_preview.rs`, `examples.rs`, `main.rs`, `config.rs`, `safety.rs`, `pipeline.rs`, and `webdav.rs`; prefer a small `storage_plan.rs` for typed arithmetic, no independent stage resolver. Use current source revision + metadata + stage settings + artifact fingerprints. Reuse validated artifacts without charging their bytes as new writes; their allocated space is already reflected in volume free space. Force versions create additional bytes, old runs retained. Record existing output logical/allocated bytes separately, not deducted twice. Forecast remote/cache reads independently of storage. Re-evaluate when target set, settings, root, revision, or free space changes.

Store integer counts and checked arithmetic (u128 for sums). For each component expose exact known, estimated range, conservative enforced cap (if one exists), or unknown. Missing sizes/durations are not zero; do not claim a bound for unbounded data. Proposed model: per-media inputs with identity, duration/audio samples if known, dimensions/codec, selected/resolved stages, reuse decision, known bytes, estimate low/high, cap, reason, metadata provenance; aggregate per-volume totals and plan fingerprint. Persist job plan locally with source revision and estimated vs actual metrics. Do not rely on a cached forecast for a changed source.

| Component | Calculation / policy |
|---|---|
| Original source | Sum exact listed byte lengths when known; metadata may be stale. Direct stream/mounted input no full cache unless explicitly requested. |
| Cached video | Known source bytes for missing cache plus staging/retry overhead; count concurrent writes and retained historical cache. |
| WAV | 16 kHz mono signed PCM16: 32,000 bytes per decoded output second plus actual WAV/RF64 headers; exact only when output sample count/header known. Probe duration is an estimate, not exact decoded samples. Silent input no WAV. |
| Whisper / sound / classification | Unknown text/JSON/log lengths before inference; use representative calibrated bytes/minute ranges and explicit enforceable output limits where feasible. Include optional annotated subtitles. |
| Per-second OCR | Expected slots = ceil(video presentation duration / configured sampling interval) for positive known duration; use calibrated bytes/slot for samples + intervals + CSV + manifest. Actual line count/text lengths vary. |
| Extracted screenshots | Required scratch input in the proposed file-based OCR path; final retention off by default (proposed). Estimate selected sample count × measured compressed bytes/frame by resolution/content; charge retained files to final output and bounded working batches to peak scratch, without double-counting simultaneous copies. Uncompressed pixel payload = width × height × bytes/pixel (not PNG size). No universal exact PNG/JPEG length. |
| Other | Selected-frame images, index snapshots, logs, receipts, old versions, partial/failed attempts, temporary images or transfers, database sidecars and filesystem allocation overhead. |

Illustrative 6,282-video WAV scenario at one minute each: 12.06144 GB payload; five minutes each: 60.3072 GB payload; excludes headers and assumes audio exists. Screenshot scenario at one minute each and 1.0 s interval: 376,920 slots; 0.25 MB per image would be 94.23 GB; 1 MB per image would be 376.92 GB. These are scenarios, NOT measurements or predictions for the user's library. Calibrate actual durations/resolutions and output sizes before suggesting the entire batch fits.

## Runtime safety

- Pin output root and volume identity through existing safe path/descriptor code; check mount type/identity for SMB and external SSD, including before creating any directories, before and during writes, and before publishing success. Account for scratch on a different volume. Canonical path alone is insufficient. Use existing root lock and prohibit overlapping jobs on the same root.
- Reserve configurable minimum free space and account for concurrent writers, retries, actual allocated size and temporary peak, not just final expected size. Unknown/unbounded or insufficient estimates block unattended execution until a safe capped plan or explicit bounded pilot is chosen. A forecast is not a reservation; recheck actual free space before and during work.
- Enforce write limits using bounded writers or monitored subprocesses and cancel before exhausting reserve; document bounded overshoot and filesystem/SMB reporting limitations. Handle ENOSPC, short writes, read-only filesystem, mount loss, path replacement and permission errors. Stop safely, no fallback directory, no success manifest or indexing for incomplete runs. Retain completed artifacts; no destructive cleanup of saved results. Reconnection must revalidate identity and revision before retry/resume.
- Avoid placing mutable shared SQLite databases directly on SMB where locking semantics are uncertain; preserve immutable snapshot architecture; build local scratch if needed then validate/publish to selected root. Test on actual share and account for both volumes.
- Report actual per-stage generated bytes, allocated delta, peak scratch, duration and error state for future calibration. Log without private prompts or credentials.

## Acceptance gates

1. Known/unknown metadata, zero/short duration, audio absent, 4K/VFR, overflow, GB threshold, mixed cached/direct input, reuse and forced versions produce accurate labelled plans. All 32 stage combinations agree with Examples and actual inventory.
2. No inference/download before explicit Run/approved probe; metadata probe bounded and cancellable. Test original source read-only via request logs.
3. Low space, unknown cap, disconnected SSD, missing SMB, mount replacement at startup and mid-write, disk full, concurrent workers and recovery tested in disposable environments. No writes to fallback root or originals; no completed artifact on failure.
4. Approved representative pilot measures projected vs actual storage, including screenshot on/off, scratch peaks, cache and reuse. Report error ranges; reject exact-output promises for data-dependent formats.
5. UI persists root and budgets across restart, clear full-library confirmation, current free space visible and refreshed at Run; no accidental 6,282-file processing. Validate migration and search after copying an existing output tree.

## Updated sampling and tag-planning requirements

See [VIDEO_IMAGE_OCR_AND_TAGGING.md](VIDEO_IMAGE_OCR_AND_TAGGING.md). At 0.5 s expect about twice the slots of 1 s, at 0.7 s about 1.43 times (use per-video ceiling, not aggregate rounding). The explicit image extraction workflow needs a bounded scratch budget even when no final screenshots are retained. Show per-tag planned counts and recalculate after classification/review or manual overrides. No auto OCR for unapproved uncertain tags. Include `ocr.txt`, sample CSV, frame mapping and retained screenshots in shared inventory. Distinguish exact listed source bytes from generated estimates and enforced limits.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)


### 2026-12-19 implementation evidence

Current forecasts include a repeated-cache scenario and possible retry file count, a temporary OCR screenshot cap for the active worker, output-volume identity and guarded write allowance, and compatible prior saved-artifact size ranges across the library (separate for video and still images). The values are retained logical-byte scenarios, with missing or incompatible measurements excluded. Observed receipts aggregate reported allocation and logical bytes by filesystem device and record the lowest free-space sample from the existing safety guard. See [five-stage pilot measurements](PILOT_VALIDATION.md#fresh-five-stage-rerun-of-the-same-approved-clips--2026-12-19). A separate 96 MiB mounted disk image verified the guard stopped writes and blocked subsequent publication under a faulted lease. Exact peak scratch, real SSD/SMB failure and representative forecast fit remain open.

### v5 processing workstream (source changes, tests pending)

Transcript forecasts now include the original raw TXT/SRT, verification report and the maximum configured number of bounded retry candidate TXT/SRT/log files. Candidate file count is a scenario across all allowed outer retries; actual transcript sizes and scratch/allocated peaks remain unknown. Immutable stage completion receipts identify a validated artifact so a dispatcher can retain a completed stage when a subsequent stage fails. Physical control-root ownership transfer, live NAS/removable-drive rollover and quantitative calibration still require mounted-volume and representative media acceptance. No existing output or original is deleted.
