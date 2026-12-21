<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> See [current pilot validation](PILOT_VALIDATION.md) for December 15–16 OCR and classification evidence. The acceptance requirements below still apply.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.


> **2026-12-04 round 3 development status:** See [current implementation audit](DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# P0 — GPU-first thermal protection

> **2026-12-04 development status (unverified):** Partial implementation: common dispatch controller and fake-time tests for cooling, fallback and recovery; tests unrun. Runtime, actual GPU provenance, complete boundaries and telemetry remain open. [Current implementation audit](IMPLEMENTATION_AUDIT_2026-12-04.md).


Status: partially implemented; completion proposed. `src/thermal.rs` parses the native helper's `thermal` command; `pipeline.rs::thermal_cpu_fallback` and `vlm.rs::thermal_gpu_layers` currently poll for up to ten seconds and then select CPU when serious/critical persists. This is boundary-based and does not establish actual GPU throttling, a true GPU utilization limit, all-stage protection or sustained recovery. The current code treats `Unknown` as not serious/critical; Critical can reach CPU fallback. Fix these safety gaps before unattended use.

## User requirement

Use GPU by default; do not move work to CPU simply to lower GPU percentage. Pause work if sustained thermal pressure indicates cooling is necessary, use CPU only if pressure persists and a CPU fallback is safe, return to GPU as soon as the system recovers. CPU also creates heat and is not a universal cooling solution. Keep Apple Vision/SoundAnalysis under framework-controlled device selection. Respect explicit CPU-only user settings and Qwen layer limits; no silent setting overwrites.

## Signals and Stats integration

Primary controller: Apple's `ProcessInfo.thermalState` (Nominal, Fair, Serious, Critical); register for thermal-state change notification in a long-lived native helper if practical, with bounded polling fallback and freshness/timeout checks. Avoid launching a new helper every 500 ms. This is system thermal pressure, not a direct measurement of GPU clock throttling. Treat `Unknown`, invalid/stale readings and monitor loss explicitly: hold new expensive work, report unavailable, retry; no silent assumption of Nominal.

Optional **Stats** integration: use a documented local API/export if available for the installed version; inspect its source/version before choosing an adapter. Stats is MIT licensed and has introduced minute-aggregated persistent history with 24-hour retention; history is useful for benchmarking but too coarse for immediate decisions. Do not assume a stable sensor database, sensor names, IPC or a live export API. Do not read another running application's internal database unsafely, force permissions, require Stats, upload telemetry, or change its settings. If no supported live interface, allow explicit CSV/JSONL import or omit the adapter. Do not depend on Stats for control. Record GPU utilization, GPU/CPU sensor temperature, clocks, fan RPM, sample age and source only when genuinely available; distinguish sensor identity and Celsius. Use optional user-run `powermetrics --samplers cpu_power,gpu_power,thermal -i 5000` for lab telemetry (verify supported samplers on target macOS); no background sudo prompts. A high GPU percentage alone is not throttling, and temperatures alone do not prove it. Compare sustained frequency/throughput under comparable workload, not unrelated tasks.

References: [Apple thermal states](https://developer.apple.com/documentation/foundation/processinfo/thermalstate-swift.enum), [Apple power notifications](https://developer.apple.com/documentation/xcode/responding-to-power-notifications), [Stats releases](https://github.com/exelban/stats/releases), [Stats source/license](https://github.com/exelban/stats). Actual installed Stats version and sensor API not verified in this documentation pass.

## Shared policy (proposed starting defaults, configurable after measurement)

| State | Action |
|---|---|
| Nominal | Normal GPU work; resume after recovery hold if previously paused. |
| Fair | Continue or reduce dispatch rate if needed; never switch automatically based solely on Fair. |
| Serious | Stop dispatching new heavy GPU work immediately; finish or safely cancel current bounded unit, then cool for at least 10 seconds. Re-evaluate. |
| Serious persists | If explicitly enabled (user requested automatic fallback), after cooling interval and only with valid telemetry/pressure not worsening, permit small supported CPU work units. Recheck frequently; pause again if heat persists/worsens. |
| Critical | Stop all new expensive work, safely cancel or drain active units, release model resources if needed, remain paused until recovery; never start CPU inference at Critical. |
| Unknown/stale | Hold new expensive work, show monitor unavailable and retry; require explicit decision if monitor cannot recover. |
| Recovery | Return to GPU at next safe boundary when Nominal/Fair is stable for a short configurable interval (e.g. 10 seconds); avoid flapping and log actual switch. |

Do not promise instantaneous preemption. A long Whisper request cannot be interrupted safely merely by switching device. Bound dispatch units where feasible without changing transcription quality; otherwise report waiting for current unit and offer supported cancellation/retry. Avoid SIGSTOP of arbitrary child processes (GPU resources may remain resident, pipes can stall). Use existing process supervision, cancellation, verified artifact and queue mechanisms. Thermal pause is distinct from user pause, cancellation and failure. No partial success manifests. Preserve completed results; do not lose queued work or start additional work while paused.

## Implementation

- Reuse `thermal.rs`, `native/diagnostics.swift`, `process.rs`, `pipeline.rs`, `whisper_worker.rs`, `vlm.rs`, `ocr.rs`, `vision.rs`, `sound.rs`, `queue.rs`, `journal.rs`, `config.rs`, `main.rs`. One job-wide controller with injectable clock/signal and clear state machine, not two diverging fallback loops. Check at every relevant stage and bounded processing boundary (OCR sample batches, selected frame batches, Whisper files/segments where supported, Qwen requests, SoundAnalysis and FFmpeg). Backpressure decoding/stream safely or close and retry from validated boundary; coordinate network timeouts. Respect user cancellation while paused.
- Whisper: switch to supported CPU CLI/worker arguments only at safe boundaries; invalidate/restart incompatible persistent worker, record actual backend and effective settings separately from desired GPU profile. Qwen: restart supervised server with appropriate GPU layers at request boundaries and preserve explicit configuration. Apple Vision/SoundAnalysis: pause or throttle dispatch; no claim of forcing CPU if unsupported. Decoder hardware fallback is a separate capability from thermal policy.
- Keep GPU/CPU output provenance and reuse fingerprints consistent; don't mark CPU-produced data as GPU or cause perpetual reruns from mismatched fingerprints. Define exact compatibility rules and test. No model downloads.
- Options → Performance/Thermal: GPU-first default, protection enabled, automatic CPU fallback when safe, cooldown/recovery intervals, optional Stats telemetry. Activity: current thermal state, actual backend, pause reason/duration, next action, resume/stop controls, local append-only thermal events. Record UTC and monotonic elapsed times, signal source/freshness, stage/job, backend before/after, decision reason, optional measurements. Avoid unnecessary polling or large logs; no credentials/media content.

## Acceptance gates

1. Fake monitor/clock tests: Nominal, Fair, short Serious, sustained Serious, Critical (no CPU work), Unknown/stale, malformed helper output, recovery and flapping; cancellation interrupts cooling and no further jobs dispatch.
2. Whisper and Qwen GPU → pause → supported CPU → GPU transitions, explicit CPU-only preserved, incompatible worker restarted, no false backend reporting, failures/cancellation and resume maintain artifact lineage. Apple Vision/OCR/SoundAnalysis/decoder honor pause at safe boundaries.
3. Simulate network stall during pause; no deadlock or orphan child, memory bounded, no false success. Check mount identity and disk reserve before resuming.
4. Stats absent, installed but unsupported, stale history and optional valid telemetry all work without weakening native controller. No sudo/network requirement or hidden dependencies.
5. On M3 Max, approved long-run pilot log temperature (identified sensor), thermal state, frequency if available, backend, stage speed, memory and cooling intervals. Compare GPU-first baseline versus protected run with same clip/settings. Do not induce unsafe thermal stress or claim actual throttle from pressure alone. Report measured response latency and limitations. No full overnight batch until these safety tests pass.

## Integration with configurable frame extraction

The updated [Video/Image OCR and tagging design](VIDEO_IMAGE_OCR_AND_TAGGING.md) uses bounded FFmpeg extraction batches and a persistent Vision image worker. Include extraction and recognition in thermal pause checkpoints; stop scheduling new work on serious/critical pressure, avoid leaving a producer running unbounded while OCR is paused, preserve verified checkpoints and output-mount safety. GPU preference is not permission to force unsupported Apple Vision backend selection. CPU fallback only for supported runtimes under the policy above. Validate resume at 0.5, 0.7 and 1.0 s intervals with no duplicate or missing slots.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)


### 2026-12-19 implementation evidence

The shared controller now resets sustained pressure and recovery timers on a gap exceeding five seconds. Active checks update the shared signal and the UI displays the latest sample or a stale indicator during jobs. Fake-clock stale-gap and recovery regression, supervised child interruption, synthetic real Whisper comparison, and local Qwen abstention passed. The fresh five-stage two-clip pilot did not establish actual GPU-to-CPU-to-GPU transitions or measured hardware cooling response. Those remain physical acceptance gates.


### Controlled runtime recovery — 2026-12-19

The installed llama-server supports `--no-mmproj-offload` and `--no-kv-offload`. These are now required for an explicit CPU-only or supported thermal fallback run. The process captures bounded startup placement evidence for model layers and projector, and discards subsequent logs. The runtime reports Qwen model offload and projector placement separately from the requested controls; GPU utilization remains unverified. Whisper validates CPU initialization in thermal fallback and retains the observed backend line with persistent model context.

The opt-in tests use a small Swift helper that simulates sustained Serious pressure and recovery while continuing to honor the Mac's actual Critical/Unknown/Serious signals. Real local Qwen completed CPU inference with zero reported GPU layers and CPU projector, then completed recovered GPU inference with 33 reported GPU layers and GPU projector (65.17 s). Real Whisper validated its CPU initialization log and a separate recovered Metal artifact (73.82 s); the prior CPU artifact remained valid. This establishes actual model/backend placement under simulated signals. Physical thermal threshold, utilization, frequency, temperature and measured cooling remain open.

### v5 cancellation handling (source changes, tests pending)

The general subprocess runner allows a 250 ms SIGTERM grace period on explicit user cancellation, then terminates its own process group. Thermal or output safety errors retain immediate termination. Per-recording cancellation tokens are independent of batch cancellation; the dispatcher may preserve concurrent audio work by targeting the exact active recording key. Native grouped transcription requires batch cancellation while a group owns the shared process. Physical thermal switching remains an acceptance gate.
