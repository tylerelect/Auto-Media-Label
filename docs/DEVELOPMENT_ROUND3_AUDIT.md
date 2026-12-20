<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> Historical report. See the [current development checkpoint](DEVELOPMENT_CHECKPOINT.md) and [pilot validation](PILOT_VALIDATION.md) for later results.

# Media Label v0.4.4 — development round 3 audit

Date: 2026-12-04. **Development source, not a verified release.** This round extends the supplied continuation checkpoint, which itself extends the original partial archive. No previous source file has been removed. Version 0.4.4 is intentionally retained. No fully accepted priority release gate (0/5); this is a count of accepted gates, not a measure of implementation volume. Prior audit results are historical, not evidence for this revision.

## Implementation and remaining acceptance criteria

| Requirement | New implementation in this round | Verification and outstanding work |
|---|---|---|
| Accurate stage storage forecasts | `storage_plan.rs`, `main.rs`, `reuse_preview.rs`: kind-aware applicability, known per-stage artifact estimates, image estimates, distinct reuse candidates, observed free space and age, configured job allowance and preflight. | Authored Rust forecast tests, not executed. Metadata estimates cannot establish an exact scratch/cache/SQLite allocation budget; no calibrated per-stage prediction-versus-actual, persisted forecast, complete volume-specific fit, or verified aggregate peak-space model. |
| Enforceable storage limits | `safety.rs`, `process.rs`, `review.rs`, `index.rs`, `config.rs`: optional cumulative logical write allowance, shared across guarded writers and reserved external child outputs; sticky fault on lease/budget checks; pending child physical-space holds; per-file ceiling; SQLite page ceiling and memory journal/temp for bounded snapshots; configured root leases, job preflight and usage report. | New Rust tests not executed. Portable POSIX and SQLite mechanisms passed. Child allowance charged at full configured per-file ceiling, even if unused; no refund, including removed scratch. Deliberately conservative. This is not a volume quota: filesystem allocation overhead, pathname child writes, possible unaccounted writers and legacy mode remain risks. No actual disk-full, stalled network, cross-process budget or physical mount acceptance. |
| SSD/NAS protection | Stored canonical root path/device/inode; explicit bind for `/Volumes` or required SMB; checks on lease acquisition; pinned descriptor and no-follow exclusive sentinel; descriptor/name identity checks before guarded writes; safety fault stops queue. | New Rust directory replacement tests not executed. Portable openat analogue passed. Persistent device/inode is not a stable physical disk UUID or SMB server identity; legitimate remount may require manual rebinding. Child pathname check-to-open race, interruption and physical storage loss remain unresolved. |
| GPU-first thermal | Configurable Serious cooldown, safe recovery dwell and CPU fallback permission; shared existing dispatch controller across stages; added SoundAnalysis guard and still OCR guard; VLM requested/configured GPU-layer metadata and fallback flag; warm benchmark abort under pressure. | New controller tests authored, not run. Actual GPU utilization explicitly marked unverified. No guaranteed active-unit preemption, comprehensive model-server and native OCR intra-unit control, complete job telemetry, hardware recovery or proof of actual GPU offload. |
| Video OCR | Retains previous experimental FFmpeg PNG screenshot-file pipeline, PTS provenance, retention modes, native persistent worker and CSV/JSONL. Native image input validation strengthened. | Portable PNG and raw transport passed; Rust application and Vision recognition not run. All-frame PNG encoding before slot selection remains inefficient; per-item interval override and full retention/performance/native acceptance open. |
| Tag-first classification | `ocr_policy.rs` introduces seven advisory media-form tags and conservative reel/journal/unknown suggestions based on existing evidence. `classification-v9-media-form` profile distinguishes new results. Editable recommendation rules, multiple tag matching (AND/OR), explicit selection of recommendations, optional provisional tags. | No held-out labeled dataset, confusion matrix or demonstrated 99% accuracy. Screen recording, audio-only and other remain unresolved automatic classes; still form uses discovery type. Recommendation intervals advisory only. No automatic exclusion or unreviewed tag-based processing enabled. Existing approved tags are not edited; old artifacts remain readable, may not match new fingerprint. |
| Independent image OCR | `still_ocr.rs`, `webdav.rs`, `stage_plan.rs`, `pipeline.rs`, `index.rs`, `main.rs`, `native/diagnostics.swift`: opt-in discovery of JPEG/PNG/HEIC/HEIF/TIFF/WebP; bounded single-frame image validation (128 MiB encoded cap, native pixel/type checks), EXIF orientation, independent native Vision recognition, source and helper fingerprints; separate immutable image.json/ocr.txt/image.csv and manifest; alternative text indexed with image time basis; mixed selections only schedule OCR for stills, not audio/speech/classification/video vision. | Synthetic fixture generation/inspection passed; native recognition, Rust integration/search, real discovery and image type support not verified. Mounted or explicitly cached input only, no still direct stream. No separate background scheduler, complete still-image category classifier or real inventory/quality pilot. |
| Four tabs and Options | Existing tabs retained. Storage controls and capacity/binding status, Application still discovery, media kind filter, recommendation table, thermal settings, stage applicability/selection. | Native UI build, layout, accessibility, saved config migration, Examples matrix and installed-app checks unexecuted. |

## Safety and compatibility decisions

- New cumulative limit and still discovery are opt-in for legacy settings compatibility. Zero job allowance does **not** make processing storage-safe. A job cap requires a nonzero per-artifact cap no greater than the job cap. Jobs may conservatively stop before all requested stages complete; do not lower guard strength to make a test pass.
- Existing stage IDs and default video media kind are retained; queue identity excludes the new safety/advisory/thermal settings. New native helper and classifier fingerprints may require new runs, never overwrite old artifacts. Old OCR readers retained. Backward compatibility remains an untested intent, not certification.
- External output locations must be explicitly bound. Rebinding requires the operator to independently confirm the intended disk/share; never rebind automatically to bypass a fault.
- Existing experimental file OCR remains opt-in. Still images are supported only by the OCR stage. An image's internal SQL time sentinel is not a real media timestamp; the UI identifies image time basis.
- No automatic model downloads, upload, PhotoPrism writes, private library requests or production artifact overwrite. Automatic refresh remains discovery-only and unattended processing remains held. No real SSD/NAS disconnected. Only disposable synthetic test data used.
- All new Rust source is uncompiled. Formatting, type errors, race conditions and runtime regressions may remain. Swift parse is not type checking or Apple framework linking. A Linux machine cannot verify the installed macOS app or its helpers.

## Current execution evidence

Complete command output: `TEST_RESULTS.txt` and `evidence/round3-execution.txt`. The earlier log is preserved in `evidence/previous-continuation-TEST_RESULTS.txt`.

| Check | Actual result |
|---|---|
| cargo fmt --all -- --check | BLOCKED, 127: cargo absent |
| cargo check --locked --all-targets | BLOCKED, 127: cargo absent |
| cargo clippy --locked --all-targets | BLOCKED, 127: cargo absent |
| cargo test --locked --all-targets | BLOCKED, 127: cargo absent; zero Rust tests executed |
| external_smoke.py | PASS, 0: FFmpeg WAV conversion, decode, no-overwrite, exclusive create, SQLite analogue |
| edge_cases.py | PASS, 0: six external groups, HTTP ranges, RIFF/RF64, no-audio, advisory lock |
| score_vision.py | PASS, 0: scoring test only |
| ocr_fixture.py | PASS, 0: synthetic fixture generation only |
| ocr_raw_transport.py | PASS, 0: five synthetic video variants |
| ocr_png_transport.py | PASS, 0: five variants, 36 sampled slots, temporary/retained PNG cases |
| still_ocr_worker.py (no helper) | PASS, 0: synthetic fixtures, EXIF and animation inspection, unchanged input hashes; recognition NOT RUN |
| storage_budget_primitives.py | PASS, 0: POSIX descriptor/exclusive creation, SQLite page ceiling/rollback, child file ceiling |
| Swift frontend parse | PASS, 0: syntax only |
| Python/TOML/shell syntax | PASS, 0: syntax only |
| scripts/build-prod.sh | BLOCKED, 1: requires macOS |
| Native runtime, all ignored Rust integration suites, live model/thermal/SSD/NAS, installed app | NOT RUN: unavailable hardware/tools or authorization |

Host: x86-64 Linux, FFmpeg 7.1.5, Swift 6.2.1 Linux. Cargo/rustc/rustfmt absent; Rust download endpoint resolution failed. No actual Mac, Apple Vision runtime or GPU utilization telemetry available. No requirement was promoted to accepted based solely on implementation or portable analogues.

## Regression additions and target verification

New Rust tests cover cumulative guarded writers and child reservation, saved root replacement, old serialized media kind, image discovery and stage combinations, still OCR artifact validation/search/corruption, forecast applicability, queue identity, conservative recommendation conflicts and configurable thermal controller. These have not executed. Start by compiling and formatting the exact source, then run all required Cargo checks and the native/ignored suites in `CODEX_TEST_HANDOFF.md`. Run `python3 tests/still_ocr_worker.py --helper /absolute/path/to/built/diagnostics` (Pillow and actual native helper required) to exercise the persistent image protocol and rejection fixtures. `python3 tests/storage_budget_primitives.py` independently checks OS primitives but cannot replace Rust storage tests.

A production acceptance run must measure storage predictions against actual allocations for every stage and combinations, test a disposable physical SSD/SMB mount and disk-full/cancellation/interrupted writes, verify thermal behavior and GPU utilization on Apple Silicon, evaluate classification on independent labeled examples, verify native video/still OCR and search, and build/sign/install and test the real application. No unattended processing until the storage and thermal gates and representative OCR pilot are accepted. This document does not supersede the original detailed specifications or acceptance criteria.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)
