> **Remaining features and acceptance:** [Current work order](REMAINING_WORK.md) · [Requirements matrix](REQUIREMENTS_TRACEABILITY.md).

> **Current redesign:** [UI redesign handoff](UI_REDESIGN_HANDOFF.md) records the implemented playback/review/timeline redesign, OCR repairs, storage and thermal gates, and ordered acceptance work.

<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> **Current next work:** [Development checkpoint](DEVELOPMENT_CHECKPOINT.md#current-work-queue). [Pilot](PILOT_VALIDATION.md) records the 8/8 development result; held-out accuracy remains open. Dated status below describes its original revision.

> **macOS development continuation:** ARM64 build and synthetic checks passed. Review the [current audit](FINAL_AUDIT.md) and [requirements matrix](REQUIREMENTS_TRACEABILITY.md) before using the app unattended.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.

> **2026-12-04 round 4:** Cancellation-aware WebDAV transport and per-attempt retained-storage observations implemented in source; new Rust tests not run. No priority release gate accepted. See [round 4 audit](DEVELOPMENT_ROUND4_AUDIT.md) and current `TEST_RESULTS.txt`. Previous results below are historical.


> **2026-12-04 round 3 development status:** See [current implementation audit](DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

# Current outstanding requirements (2026-12-04)

> **2026-12-04 development status (unverified):** Historical checklist below must not be treated as verification of the current revision. See current audit for partial implementations and open acceptance gates. [Current implementation audit](IMPLEMENTATION_AUDIT_2026-12-04.md).


See [PRIORITY_HANDOFF.md](PRIORITY_HANDOFF.md) for current priority and test gates. Generated output forecast, complete thermal control, optional per-second screenshot export and standalone image OCR are not complete. Existing 1 Hz video OCR remains implemented; runtime validation is separate.

# v0.4.4 source additions

Named Whisper presets, Apple Vision-only switch, PATH-first LM Studio discovery, minimum 1024 image tokens and abstention prompt restored from the separately tested Mac branch. Independent OCR remains intact; validated legacy OCR is searchable with scheduled timestamps. Library status filters, select unfinished, and dimmed saved-stage indicators use validated current-revision artifacts. One local or mounted SMB output root with optional SMB startup guard. Native runtime verification pending; older checklist below is historical.

## Source map for Codex

For the implemented desktop controls and workflows, see the [UI guide](UI_GUIDE.md). Use the [current work queue](DEVELOPMENT_CHECKPOINT.md#current-work-queue) for priority. Use the [requirements matrix](REQUIREMENTS_TRACEABILITY.md) for acceptance evidence.

| When changing | Start in | Specification or evidence |
| --- | --- | --- |
| Desktop controls, labels, options | `src/main.rs`, `src/ribbon.rs`, `src/config.rs` | [UI rules](rust-clean-ui.md); preserve Whisper categories and validation |
| Stages, dependencies, examples, resume | `src/stage_plan.rs`, `src/pipeline.rs`, `src/queue.rs`, `src/waiting.rs`, `src/waiting_ui.rs`, `src/examples.rs`, `src/journal.rs`, `src/reuse_preview.rs` | [Feature specification](VIDEO_IMAGE_OCR_AND_TAGGING.md) |
| Video or still OCR, search and filters | `src/ocr.rs`, `src/still_ocr.rs`, `src/ocr_policy.rs`, `src/index.rs`, `native/diagnostics.swift` | [Video OCR](video-ocr.md), [OCR completion](OCR_COMPLETION.md) |
| Journal, short form, food, calls, meetings or tags | `src/vision.rs`, `src/vlm.rs`, `src/classification.rs`, `src/review.rs`, `src/sound.rs` | [Pilot evidence](PILOT_VALIDATION.md); recheck categories and tags separately |
| Whisper, transcripts, music markers | `src/whisper_worker.rs`, `src/wav.rs`, `src/subtitles.rs`, `src/sound.rs`, `native/whisper-worker.cpp` | [Development guide](DEVELOPMENT.md) |
| Output estimates, storage identity, safety and registered overflow folders | `src/storage_plan.rs`, `src/storage_observation.rs`, `src/storage_pool.rs`, `src/safety.rs` | [Storage planning](STORAGE_PLANNING.md); use disposable roots |
| Thermal dispatch and subprocesses | `src/thermal.rs`, `src/process.rs`, `src/stream.rs` | [Thermal protection](THERMAL_PROTECTION.md); simulated and physical evidence differ |
| PhotoPrism, WebDAV, discovery | `src/photoprism.rs`, `src/webdav.rs`, `src/dav_transport.rs`, `src/inventory.rs`, `src/library.rs` | [Development guide](DEVELOPMENT.md); read-only requests only |
| Build, signing, Finder launch | `scripts/build-prod.sh`, `scripts/sign-release.sh`, `native/Info.plist` | [Development guide](DEVELOPMENT.md), [handoff](../CODEX_TEST_HANDOFF.md) |
| Regression and model evaluation | `src/integration_tests.rs`, `tests/`, `scripts/score-media-form.py`, `scripts/score-vision.py` | [Pilot validation](PILOT_VALIDATION.md), [requirements](REQUIREMENTS_TRACEABILITY.md) |

# Feature development checklist

| Area | Status and evidence |
| --- | --- |
| Read-only discovery, source revisions, WAV validation, Whisper defaults, music exports | Existing functionality retained. Covered by the Rust suite and local media integration tests. |
| Sound aggregation | `classification::aggregate` merges overlapping detections per label, distinguishes sustained and incidental sounds, and reports unique duration, coverage, and longest interval. Classification saves `sound-summary.json`. An aggregation regression covers duplicates, continuation confidence, and isolated false positives. |
| Semantic classification | Bounded timed cues, response schema, verified citations, and measured token counts. Startup checks an actual schema response when Ollama is configured. Local HTTP fixture covers the request and context limit. Live Ollama model results remain unverified. |
| Category and tags | Library shows suggested, approved and rejected status. The review inspector shows current and earlier decisions, sound evidence, and searchable original or annotated subtitles. |
| UI audit | Rust source audit covered diagnostics, library, Whisper settings, settings, activity, review, and PhotoPrism preview. All seven screens have headless light and dark render smoke coverage at two window sizes. All seven screens passed navigation tests using AccessKit clicks or focus followed by Enter. Interactive VoiceOver acceptance remains open. |
| Sound | Stream raw SoundAnalysis detections to an exclusive file while validating ordered windows, duplicate labels, bounds and completion. Keep the actual classifier inventory, configurable hysteresis, coverage, weighted confidence, and timed annotation files. A synthesized acoustic piano melody produced music detections above the default threshold. Piano appeared in four windows below that threshold. Instrument accuracy on labeled recordings remains unmeasured. |
| Startup and visual pipeline | Apple Vision and optional local model paths remain available from Analyze frames. Direct WebDAV range sampling uses the conditional loopback bridge. Silent media can be classified from visual evidence. |
| Jobs and output layout | Mirrored versioned media outputs, legacy reads, durable batch plans, pause/resume, short transient HTTP backoff, and up to four concurrent audio-only workers. Inference remains serial. Whisper benchmark supports two profiles. Activity shows per-file progress and errors. Transcribe-only batches reuse a loaded Whisper model for up to four files in compatible single-processor profiles. The installed build passed byte-for-byte transcript comparisons after speech and silence. Compatible local builds also retain a sandboxed model across separate jobs. An idle worker exits after 120 seconds. |
| Protection and sync | Artifact reads, exclusive writes, locks and run directory creation walk pinned ancestor descriptors. Read-only preview shows verified identity and label differences. Open artifact descriptors pass a folder-rotation regression with distinct replacement files. The media runner pins output directories and checks their identities before launch, during execution and before accepting completion. A real FFmpeg job rejected a rotated directory and left its replacement empty. Sampling cannot detect every transient replacement between checks. Additive writes remain out of scope while the live server is read-only. |
| Packaging | Production script creates a macOS app bundle with the helper and diagnostic WAV. The production build verifies every bundled executable against the selected architecture. The ARM64 app, diagnostic helper, persistent worker, FFmpeg, FFprobe and Whisper CLI ran natively. The Intel suite and SoundAnalysis helper ran under Rosetta. Physical Intel hardware remains unverified. Signing and notarization have a release script and require Apple credentials. |

The authenticated live WebDAV collection probe passed after the server restarted. The favorites page returned HTTP 200. The live checks used read-only requests. Live PhotoPrism API label preview requires a separately configured HTTPS endpoint and read token.

## Topic taxonomy

Use `SF` for short-form content, including TikTok videos and Instagram Reels. The classifier uses these categories and preserves Unknown when evidence is insufficient.

- Journal entry
- Journal-programming ideas
- SF – strength training
- SF – health advice
- SF – motivation
- SF – sin/religion
- SF – politics
- SF – food
- SF – other
- Food
- Facetime/Call
- Meeting
- Other

Use visual, transcript, sound, and source evidence as available. A short or vertical clip alone does not establish short-form content. Keep instruments such as piano and organ as secondary tags. Use `SF – other` when short-form content is established but no listed topic fits, `Other` for supported out-of-scope content, and `Unknown` when evidence is insufficient.

Facetime/Call covers informal voice or video calls. Meeting covers organized sessions. Both are non-short-form categories. Detection uses call or meeting controls in selected frames, or transcript evidence of an ongoing session. A mention alone does not establish the recording type.

Journal entry includes firsthand documentation of ordinary experiences, including brief personal check-ins and reactions to an activity the recorder is showing. The local vision model uses bounded, timestamped excerpts from a validated transcript near the selected frames. A visual journal suggestion requires speech evidence and yields to confirmed short-form or call evidence. A focused journal retry reuses the loaded model when the first result has no subject and the recording has suitable speech. A selfie or casual greeting alone is insufficient.

The **SF – health advice** category includes substantive health education, such as psychology explanations about emotions and behavior. Apply an SF category only when short-form source or visual evidence supports it.

An MP4 can support a short-form suggestion when selected frames show an on-screen creator handle and two distinct captions that match speech at their timestamps. An MP4 extension alone leaves the format undecided. Trusted non-short-form folders and detected call or meeting controls still take precedence.

For confirmed short-form media with speech, Qwen can classify the topic from transcript excerpts and cite the supporting words. If the text pass abstains, Qwen uses selected frames alongside the transcript. The current transcript revision reviews long recordings in sections and reserves the opening and closing speech in the final context. See [pilot validation](PILOT_VALIDATION.md) for measured results and limitations.

Strength tags require native corroboration. Short-form branding must be accompanied by aligned captions; topic phrases can support a fallback. Journal versus meeting decisions require evidence of an actual session. Long transcript selection retains personal passages. The eight-clip development pilot matched all categories; independent accuracy remains unverified.

## Vision implementation and model evaluation

The app uses Apple Vision first. Qwen3.5-4B with Q4_K_M weights and a Q8_0 projector is the first optional candidate. LFM3-VL-2B is the speed challenger. The supervised process accepts only loopback requests and consumes at most three selected frames. It uses local GGUF files and has a macOS memory watchdog. The app falls back to Apple Vision if optional inference fails or is deferred.

Native vision samples at 5%, 23%, 41%, 59%, 77%, and 95% of the duration. It records actual FFmpeg timestamps and reduces sampling to four frames under memory pressure. Vision and classification results are immutable. PhotoPrism access remains read-only.

The integration test uses a synthetic silent video, actual FFmpeg and Apple Vision, and a simulated local model server. It verifies direct streaming, artifact reuse, silent classification, and the two benchmark image formats. Benchmarks record the sampled peak sum of the Organizer and local vision server physical footprints. The sum excludes external processes. The [development pilot](PILOT_VALIDATION.md) includes real Qwen3.5 4B through standalone llama.cpp. LFM3 comparison, broader held-out accuracy, and measured combined Whisper and vision memory remain open.

Current release verification is incomplete; see [FINAL_AUDIT.md](FINAL_AUDIT.md).


**Next implementation (proposed, not current behavior):** see [Video/Image OCR and tagging design](VIDEO_IMAGE_OCR_AND_TAGGING.md) for the authoritative configurable frame extraction, tag-first workflow, UI order, and file modification map. See the priority handoff for storage and thermal gates.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)

## Additional pilot: OCR blocked

Two additional user-run videos failed native and raw OCR (`unsupportedVideo`, `unknownError`). Other artifacts validated; both categories were Unknown. See [pilot results](PILOT_VALIDATION.md#two-additional-clips-user-terminal-output-2026-12-16). OCR acceptance remains open.

## Screenshot detection — 2026-12-17

- [x] Exact 1206 × 2622 and landscape equivalent; near-match dimensions abstain.
- [x] Read bounded actual pixel metadata; contradictory camera evidence suppresses screenshot proposal. Explicit screenshot metadata supports other resolutions.
- [x] Independent Classify stage for still images, stable stage IDs, metadata before OCR in combined plans; no media model needed.
- [x] Immutable classification report, reuse, separate topic and screenshot tag, library and content-index search.
- [x] Synthetic native regression with matching portrait and landscape and a non-matching image; existing OCR artifacts preserved.
- [ ] Real-library screenshot precision/recall and installed UI acceptance.

See [screenshot rule](VIDEO_IMAGE_OCR_AND_TAGGING.md#standalone-screenshot-dimension-rule--2026-12-17).

## Library performance — 2026-12-17

- [x] Buffered scan/manifest JSON reads and in-memory key/revision comparison with duplicate-key rejection.
- [x] Share cache verification digest with stage preparation and previews; share validated row results within one library refresh.
- [x] Paired 6,269-record benchmark and corruption/reuse regressions passed.
- [ ] Representative end-to-end timings and installed UI refresh measurement.

See [development checkpoint](DEVELOPMENT_CHECKPOINT.md#library-and-processing-performance--2026-12-17).

## Library location and completion controls — 2026-12-19

- Source URL, mounted originals and output root are visible at the top of Media Library.
- Native folder choices are available from the Library and relevant Options pages. Output rebinding and diagnostic checks remain explicit.
- A component-aware library folder filter, filename selection and existing bulk selection actions narrow targets.
- Selected-file details show actual validated stage folders, original URL and mounted location, with copy and Finder actions. Stage status distinguishes compatible, validated, pending, legacy and inapplicable results.
