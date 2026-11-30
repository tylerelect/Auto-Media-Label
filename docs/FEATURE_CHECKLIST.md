# Feature development checklist

| Area | Status and evidence |
| --- | --- |
| Read-only discovery, source revisions, WAV validation, Whisper defaults, music exports | Existing functionality retained. Covered by the Rust suite and local media integration tests. |
| Sound aggregation | `classification::aggregate` merges overlapping detections per label, distinguishes sustained and incidental sounds, and reports unique duration, coverage, and longest interval. Classification saves `sound-summary.json`. An aggregation regression covers duplicates, continuation confidence, and isolated false positives. |
| Semantic classification | `classification::classify` submits ordered, bounded transcript cues to local Ollama, supplying overlapping sound evidence. It checks category and tag vocabularies, cue references, and verbatim excerpts, and leaves conflicting or unavailable primary categories Unknown. A deterministic test reaches decisive evidence in a later chunk and rejects a fabricated quote. Live Ollama generation, full model-context accounting, and HTTP-level Ollama acceptance tests remain open. |
| Category and tags | The library displays and filters primary categories and secondary tags. Review can save an approved category independently of classifier suggestions, with backward compatibility for prior review records. Review history and approved status in the library remain open. |
| UI audit | `src/main.rs` was reviewed at the source level across diagnostics, library, Whisper settings, application settings, logs, classification review, and PhotoPrism preview. Simplified repeated headers and descriptions while keeping parameter help and processing scope. Comprehensive rendered interaction, accessibility, appearance, and resolution checks remain open. `AGENTS.md` requires the supplied skill for future UI work. |
| Remaining sound features | Stream large detection logs, validate raw event ordering and coverage, expand canonical instrument mapping, add configurable thresholds, expose raw and timed evidence in the inspector, and generalize annotations to end and instrument markers. |
| Startup and visual pipeline | Library → Analyze frames saves six sampled frame observations with actual decode timestamps, local object classification and fast OCR. Works without an audio track. Supports verified mounted files and retained downloads. Direct streaming, visual evidence fusion, optional-model startup probes, and VLM execution remain open. |
| Jobs and output layout | Mirrored versioned outputs, durable queue/resume, retries, bounded worker pools, persistent Whisper inference, and benchmark comparison remain open. |
| Protection and sync | Existing read-only preview retained. File race defenses, live compatibility, and disposable-server acceptance tests remain open. Additive writes require live contract and permissions verification. No live mutation was performed. |
| Packaging | Existing macOS build scripts retained. Application bundle, Intel validation, and signing remain open. |

Validation on Apple Silicon macOS: Cargo formatting and all-target compilation passed. Clippy completed with the existing argument-count warning in the artifact commit helper. Python smoke and edge-case suites, native Swift compilation, and the real FFmpeg and Whisper/SoundAnalysis suites passed. The broader run used synthetic local media.

## Planned topic taxonomy

Use `SF` for short-form content, including TikTok videos and Instagram Reels. These are planned categories for classification research and evaluation.

- Journal entry
- Journal-programming ideas
- SF – strength training
- SF – health advice
- SF – motivation
- SF – sin/religion
- SF – politics
- SF – other
- Other

Use visual, transcript, sound, and source evidence as available. A short or vertical clip alone does not establish short-form content. Keep instruments such as piano and organ as secondary tags. Use `SF – other` when short-form content is established but no listed topic fits, `Other` for supported out-of-scope content, and `Unknown` when evidence is insufficient.

## Vision implementation and model evaluation

The vision v2 recommendations establish Apple Vision as the first pass. Qwen3.5-4B with Q4_K_M weights and a Q8_0 projector is the first optional VLM candidate, with LFM3-VL-2B as the speed challenger. Neither candidate has been benchmarked on this Mac. The app does not launch a VLM or download models.

Native vision samples at 5%, 23%, 41%, 59%, 77%, and 95% of the video duration, using FFmpeg's actual decoded timestamps. Apple Vision processes the retained sample images locally. Use the existing launch/build scripts to rebuild the helper. Result files are immutable under `vision/` and contain OCR text and object suggestions. They do not establish that an instrument was played or determine SF status. Later VLM work will select a few relevant images from the samples, with targeted additional frames only when useful.

The native integration test uses a synthetic silent video, verifies six timestamped frames and no audio output, and checks artifact reuse. A separate benchmark with approved real clips is still needed for accuracy and peak-memory measurements.
