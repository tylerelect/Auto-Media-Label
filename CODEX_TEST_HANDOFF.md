<!-- current-pilot-status -->
> **Current status (2026-12-16):** Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other artifacts validated; both categories were Unknown. Earlier results below may describe historical runs. [Pilot output](docs/PILOT_VALIDATION.md) · [Next work](docs/DEVELOPMENT_CHECKPOINT.md).

> See [current pilot validation](docs/PILOT_VALIDATION.md) for December 15–16 OCR and classification evidence. The acceptance requirements below still apply.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](docs/DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](docs/CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.

> **2026-12-04 round 4:** Cancellation-aware WebDAV transport and per-attempt retained-storage observations implemented in source; new Rust tests not run. No priority release gate accepted. See [round 4 audit](docs/DEVELOPMENT_ROUND4_AUDIT.md) and current `TEST_RESULTS.txt`. Previous results below are historical.


> **2026-12-04 round 3 development status:** See [current implementation audit](docs/DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](docs/DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# Next-session priorities

> **2026-12-04 development status (unverified):** This older handoff is historical. The current revision has not been Rust-compiled or tested on macOS. Run the acceptance sequence and fix regressions before production installation. [Current implementation audit](docs/IMPLEMENTATION_AUDIT_2026-12-04.md).


Start with [docs/PRIORITY_HANDOFF.md](docs/PRIORITY_HANDOFF.md) and its three specifications; these supersede older status statements, not existing safety rules. Implement and test P0 before full-library processing.

# v0.4.4 verification handoff

Build with `cargo check --locked --all-targets` and run `cargo test --locked`, then opt-in native tests. Verify `legacy_ocr_is_searchable_and_corrupt_saved_results_are_not_complete`, `smb_required_rejects_local_test_root`, named presets, LM Studio discovery, Qwen mock flags/prompt and deferred-model behavior. On the Mac use a dedicated test SMB share outside originals; verify diagnostics, immutable writes, locks, refresh, disconnect and reconnection. Copy a test existing root and compare saved status and search. Check selected/mixed/all stage counts, no-audio N/A, force and filters. Keep all older test results labeled historical.

# v0.4.3 verification handoff

Read `docs/SOURCE_AUDIT_v0.4.3.md`. Rebuild the native helper; OCR diagnostics require raw-frame protocol 2. Execute Rust tests, native worker protocol test (`python3 tests/ocr_worker.py HELPER FIXTURES/captions.mp4`), native OCR fixtures, external FFmpeg transport, and the Examples isolation/UI matrix. Check cancellation while writing/recognizing, clean EOF, truncated and oversized frames, direct-stream failure/retry, rotated VFR, and audio/video timeline alignment. Benchmark each decoder and OCR mode on the target Mac, using the same video and reporting actual measurements separately from estimates. Preserve all file safety and read-only guarantees. The tests added in this revision are not yet executed on macOS.

# v0.4.2 verification handoff

Source changes are not compiled. Run the Mac checks below; earlier results do not validate this revision. Exercise `ocr-raw` with real BGRA frames, cancellation during raw transfer and stalled WebDAV ranges, native/software/VideoToolbox decode comparisons, variable-rate and rotated videos, short clips, source fingerprint changes, newer incompatible artifact lineage, silent clips and failed audio with independent OCR. Verify the Examples decision against real execution under force, changed tools/settings/models, missing cache, and new prerequisite IDs. Run `python3 tests/ocr_fixture.py /tmp/new-ocr-fixtures --helper /absolute/path/to/diagnostics` and `python3 tests/ocr_raw_transport.py /tmp/new-ocr-fixtures` (the latter verifies external FFmpeg transport only, not Rust or Vision). Do not relax validation to make tests pass.

# Latest handoff: per-second video OCR

Read [docs/video-ocr.md](docs/video-ocr.md) first. This source revision adds OCR, evidence indexing, refresh controls and tests. Do not treat earlier test results as validation of this revision.

# Current handoff status

Read TEST_RESULTS.txt for the latest executed checks.
The original checklist below remains a broader release gate, not a claim that every scenario passed.
Rust and the Swift helper now compile on macOS, and Cargo.lock is committed.
The current tests include synthetic Rust integration and separately invoked real media/model tests.
Use `cargo test --locked real_media -- --ignored` for FFmpeg integration.
Use `ORGANIZER_NATIVE_HELPER=/absolute/path/to/diagnostics cargo test --locked real_native -- --ignored` on a provisioned Mac.
Do not alter existing saved Whisper settings when updating defaults.

# Codex test handoff — v0.3 (Light Astra if actually available)

Codex and Light Astra were not callable from the delivery session. Use the requested model only if the product offers it. Do not claim testing ran until actual results exist.

## Safety contract

Work on an isolated copy or repo using synthetic media and a disposable output root. The running app may never delete, overwrite, rename or move source or existing outputs. No server mutation tests on a real library. Use read-only credentials; no silent fallbacks. External compilers may update build files; app runtime must not. Retain test artifacts. Do not resolve failures by disabling validation.

## Execute in order

1. Run `cargo check --all-targets`, `cargo test --all-targets`, then format (`cargo fmt`) and lint (`cargo clippy --all-targets`). Fix compiler errors first. Pin Cargo.lock and dependency versions. Verify Rust `process::run_guarded`, egui state/borrows, reqwest blocking range/timeout behavior, SHA1/SHA256 digest compatibility and JSON schema. The source is compact and not compiled yet. The included CI workflow has not executed.
2. `python3 tests/external_smoke.py` and `python3 tests/edge_cases.py`. These exercise real tools and protocol/OS analogues, not Rust itself. Add Rust integration tests through injected test credentials and mock WebDAV/API endpoints, without weakening production Keychain or HTTPS policy. No actual server writes.
3. Mock DAV: nested folders, encoded Unicode/spaces/percent paths, duplicate basenames, unrelated/foreign href, missing self collection, 404/missing properties, weak/missing/changed ETag, bad Content-Length, redirect, truncated GET, partial range, ignored Range (200), wrong Content-Range, missing ETag on 206, slow/blocked body, zero length, cancellation and large files. Verify direct bridge token scoping and no credentials in child args/logs; validate no local original cache in direct mode. Test bridge drop/cancellation deadlines and real FFmpeg seek requests. Ensure no external network access from child beyond loopback; add OS sandbox before production.
4. File safety: case/Unicode normalization collisions, path traversal, symlinks in each ancestor, hard links, concurrent processes and hostile path substitution, corrupted snapshots/manifests, stale locks, disk pressure, cancelled child with descendants, bounded output, invalid Unicode, no-clobber even when FFmpeg exits 0. Confirm original and preexisting output hashes after every test. Ensure no destructive runtime calls. Test no-audio skip, RF64 >4GiB (sparse/generated test fixture), exact sample counts, longer video than audio, multiple audio streams, truncated file whose FFprobe still succeeds.
5. Job recovery: crash before/after each receipt or manifest, malformed terminal record, corrupted prior scan and explicit recovery, restart and re-run stage, changed revision, changed model, stale selection, cancelled scan never published. Distinguish manifest validation from job history. Verify a missing source does not abort the batch; readiness failures block only relevant phases. Test no automatic processing during recovery. Exercise per-file state/GUI on large library.
6. On Mac: compile Swift helper with SDK/frameworks (syntax alone is insufficient). Verify Metal command and SoundAnalysis on synthetic WAV and instrument samples. Test Whisper CLI help/version and model hash, full inference, CPU explicit selection, real Metal proof, VAD/silence/music, invalid outputs, TXT/SRT legitimate formatting differences, failed model and missing CLI flags, benchmark separation from full transcript, prompt value starting `--`, grammar, model change mid-run. Add true model reuse and robust GPU/VAD validation as needed.
7. API preview: mock exact FileName/FileRoot/Hash/UID schema, duplicate hash matches, same basename different path, invalid UID, truncated result, expired token, unauthorized response, wrong origin, stale review, changed remote original, source hash mismatch, missing/incorrect prefix, large source timeout. Check only GET is sent, no label writes. Additive write-back is a future gated implementation; verify server API version, permission, read-back and preserve all existing metadata before enabling.
8. Report exact commands, platform, passed/failed/skipped tests, code changes, known limitations and remaining tasks. Only create signed/local Mac test build when compile/runtime and safety gates pass.

## Examples preview follow-up

Read `docs/FUTURE_DEVELOPMENT.md`. Initial synthetic preview is in `src/examples.rs`; no automatic prerequisite expansion has been implemented. Verify native navigation, artifact paths, stage selection isolation and WAV prerequisite handling on macOS.


**Next implementation (proposed, not current behavior):** see [Video/Image OCR and tagging design](docs/VIDEO_IMAGE_OCR_AND_TAGGING.md) for the authoritative configurable frame extraction, tag-first workflow, UI order, and file modification map. See the priority handoff for storage and thermal gates.

Developer navigation: [Session instructions](AGENTS.md) · [Current work queue](docs/DEVELOPMENT_CHECKPOINT.md)
