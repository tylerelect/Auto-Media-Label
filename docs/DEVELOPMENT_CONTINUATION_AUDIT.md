<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> Historical report. See the [current development checkpoint](DEVELOPMENT_CHECKPOINT.md) and [pilot validation](PILOT_VALIDATION.md) for later results.

# Media Label 0.4.4 — development continuation audit

> **2026-12-04 round 3 development status:** See [current implementation audit](DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.


**2026-12-04 | Disposition: uncompiled development checkpoint; not release-ready.**

Continues the supplied `Media-Label-v0.4.4-development-partial(1).zip` without replacing the architecture or changing the version. The previous audit and execution results are retained in `evidence/`. The existing specifications, including `PRIORITY_HANDOFF.md`, remain the acceptance authority. **0 of 5 priority release gates fully accepted.** This is a count of independently accepted gates, not an estimate of implementation effort.

## Implementation and verification matrix

| Priority | New source changes | Verification and remaining acceptance work |
|---|---|---|
| Storage forecasts | Per-stage attempt/reuse and named-file counts; cache/WAV cap conflict indicators; separate Run-all preview; known-duration retained screenshot worst-case bound, active temporary screenshot explanation. | Metadata-only, not a capacity guarantee. No calibrated bounds for all stage outputs, retry artifacts, total scratch/cache, per-volume fit or persistent predicted/actual allocation records. Unknown durations and outputs remain explicitly unknown. UI and Rust untested. |
| Storage enforcement | Optional `max_artifact_mib` (0 preserves previous unlimited default); descriptor-backed Rust artifact writer checks lease, reserve and logical byte cap on writes and sync; FFmpeg output child file-size resource limit; cache length/cap validation; SQLite page cap and commit guards; stage/worker boundary guards. Entire-library selection is explicitly confirmed and materialized; no empty selection sent as a full-library job. | New Rust safety tests authored, not executed. Not a job-wide quota; not universal enforcement of reserve or cap. Some legacy paths use uncapped leases, subprocess writes have pathname race and can overshoot reserve between checks, filesystem allocation/SQLite auxiliary files can differ from logical sizes, and blocked SMB or WebDAV I/O can delay cancellation. No physical mount test, persisted mount identity, guaranteed disconnect handling, or interrupted-write acceptance. |
| GPU-first thermal | Shorter thermal probe timeout; shared thermal dispatch before individual Vision sample extraction/native inference and periodic OCR slot checkpoints, worker dispatch lease guard. Existing shared sustained-Serious fallback, Critical/Unknown hold and recovery policy preserved. | No Rust thermal simulations executed in this session; no native Apple Silicon thermal or actual GPU utilization evidence; active units cannot be reliably preempted, checkpoint coverage incomplete, policy configurability and telemetry incomplete. Existing process-local dispatch is not proof of actual Qwen GPU offload or safe CPU fallback. |
| Configurable FFmpeg screenshot-file OCR | Opt-in `ocr_file_extraction`, default false; existing `sample_interval_ms` 100–60000 and presets preserved. FFmpeg PNG image2pipe with original PTS/time base; per-observed-slot exclusive screenshot creation, persistent native Vision image-file worker, `frames.jsonl`, `samples.csv`, timestamped existing outputs. Optional `ocr_keep_screenshots` default false; temporary file removal after successful processing and identity checks; retained file validation by hash/size/count. | Independent portable FFmpeg PNG test passed five synthetic media cases (not Rust or Vision). Swift syntax only. End-to-end application, missing-slot behavior, retention/reuse regression, native recognition quality, interval accuracy, stage combinations and performance not verified. Encodes all decoded frames before selecting slots; potentially expensive and not the requested optimized bounded batch workflow. No per-run override or certified screenshot pipeline. Existing AVFoundation/raw-frame workflow stays default. |
| Classification/tag-first | Existing classification-before-OCR stage order and existing/reviewed tag selection preserved; stage IDs untouched. | No new taxonomy, validated recommendation matching or held-out classification accuracy corpus. 99% requirement not demonstrated; no model-only automation authorized. |
| Independent still-image OCR | Native file-worker path can recognize individual screenshot files in the video OCR workflow. | No application standalone screenshot/still-image discovery, queue, inventory, or independent searchable still-image indexing. Not complete. |
| Four tabs / Options | Existing four tabs and eight Options categories retained. Added artifact limit and experimental OCR/retention controls; updated inventory/example descriptions and separate Run-all forecast. | No native UI, accessibility, actual configuration round-trip or production app testing; expanded storage and thermal controls remain incomplete. |

## Implementation decisions and safety caveats

- Preserved the default raw/native video OCR behavior. File mode is experimental and explicit opt-in; its new profile is `video-ocr-file-v6`. Do not enable on production media before compiling and verifying on a disposable pilot. Existing OCR output versions/readers are retained. Screenshot files belong to a fresh run; no existing artifact is intentionally overwritten. Failed attempts may retain partial screenshots. Per-slot image size is bounded by the 128 MiB transport limit and applicable artifact cap; this does not bound total job size or memory.
- The new config fields default to previous behavior; the durable queue hash omits these fields when default-valued to preserve existing saved batch compatibility. Compatibility is intended, not verified. Existing stage flag identities remain unchanged. No dependency manifest changes.
- Storage reserve and cap checks use logical bytes and current filesystem observations. They cannot reserve physical capacity against other writers. The guarded writer serializes checks and Rust writes under the lease mutex; a blocked filesystem write may also delay other checks. Existing pathname-based native/subprocess paths still have a check-to-use window. The temporary-file identity check likewise is not proof against an adversarial concurrent rename. Do not treat these as mount-loss guarantees. Legacy review paths and some external/SQLite writes do not share full cap enforcement.
- The optional cap is deliberately disabled by default to avoid changing saved settings. It is per artifact, not a total job budget; even when set it cannot certify storage safety. No unattended stage processing enabled. The existing discovery-only automatic refresh remains. Manual library-wide processing is not storage-certified either.
- PhotoPrism remains read-only by design; no new source mutation, upload, model download or live library access performed. Only generated synthetic media and disposable local paths used in tests. No production artifacts overwritten or physical disk disconnected.
- All Rust changes are uncompiled. There may be compiler errors, rustfmt differences, race conditions and regressions despite source inspection. Swift parse is not native typecheck, linking or execution. No version bump or release distribution claim.

## Actual verification

See `TEST_RESULTS.txt` and `evidence/current-*.txt` for exact command output and exit statuses. Environment: x86_64 Linux, FFmpeg 7.1.5, Swift 6.2.1 Linux; no Cargo or rustc. Rust toolchain download host resolution timed out. No target Mac is accessible. No Apple Vision frameworks, Metal inference, signing or installed macOS application verification available.

| Check | Result |
|---|---|
| External smoke suite (real FFmpeg/FFprobe, no-clobber, invalid WAV, exclusive-create and SQLite analogues) | PASS exit 0 |
| External edge suite (six groups: local HTTP ranges, RIFF/RF64, truncation, no-audio, advisory lock) | PASS exit 0 |
| Vision score script unit test | PASS exit 0; not classification accuracy evaluation |
| OCR fixture generation and raw transport | PASS exit 0; five synthetic media variants |
| New `tests/ocr_png_transport.py` | PASS exit 0; five variants, intervals 500/700/1000 ms, timestamp/PNG validation, temporary/retained paths and source hashes; independent Python harness, not Rust integration |
| Swift syntax parse; Python and shell syntax checks; git whitespace check | PASS exit 0; syntax/whitespace only |
| `cargo fmt --all -- --check` | BLOCKED exit 127 (command not found) |
| `cargo check --locked --all-targets` | BLOCKED exit 127 |
| `cargo clippy --locked --all-targets` | BLOCKED exit 127 |
| `cargo test --locked --all-targets` | BLOCKED exit 127; zero Rust tests executed |
| Production build script | BLOCKED exit 1, explicitly requires macOS and Apple Swift toolchain |
| Native Apple Vision OCR, native helpers, 32 stage combinations, Rust storage failure and thermal simulations, integration/regression tests, real GPU utilization, installed app | NOT RUN; native environment/toolchain or approved test resources unavailable |

Prior session and baseline test counts remain historical; do not combine them with these results. All previously ignored Rust integration tests remain unrun. No macOS app or DMG is included.

## Remaining release gates / verification sequence

1. Compile and format on the Apple Silicon target using the locked commands, fix errors and execute the entire Rust suite, including all 32 stage combinations and new storage/thermal tests. Inspect compatibility with actual saved configs, batches, stage manifests and legacy OCR data.
2. Complete accurate pre-run volume-specific forecasts, measurements and hard aggregate job/cache/scratch budgets. Add durable mount identity, descriptor-safe native output strategy, cancellation for stalled connections, interrupted-write and disk-full recovery. Use only explicitly authorized disposable SSD/NAS mounts, test remount and root rotation; never disrupt production shares.
3. Verify GPU-first execution with actual Whisper/Qwen offload and utilization telemetry. Validate cooling, Critical hold, fallback limits, controlled CPU operation, cancellation and automatic GPU recovery across stages.
4. Run native screenshot-file OCR on fixtures for both sampling and retention modes, real timestamp provenance (including VFR/rotation/missing slots), readable and searchable exports, validated reuse and safe interruption. Optimize extraction/batching, complete independent still-image pipeline, taxonomy and held-out accuracy validation before any model-only selection automation.
5. Complete native UI/Options validation and follow `CODEX_TEST_HANDOFF.md` for actual build, signing, installation, helper verification and explicitly authorized small pilot with measured storage, thermal, timing and backend evidence. No unattended processing or release until P0 and representative OCR pilot gates pass.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)
