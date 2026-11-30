# Feature development checklist

| Area | Status and evidence |
| --- | --- |
| Read-only discovery, source revisions, WAV validation, Whisper defaults, music exports | Existing functionality retained. Covered by the Rust suite and local media integration tests. |
| Sound aggregation | `classification::aggregate` merges overlapping detections per label, distinguishes sustained and incidental sounds, and reports unique duration, coverage, and longest interval. Classification saves `sound-summary.json`. An aggregation regression covers duplicates, continuation confidence, and isolated false positives. |
| Semantic classification | `classification::classify` submits ordered, bounded transcript cues to local Ollama, supplying overlapping sound evidence. It checks category and tag vocabularies, cue references, and verbatim excerpts, and leaves conflicting or unavailable primary categories Unknown. A deterministic test reaches decisive evidence in a later chunk and rejects a fabricated quote. Live Ollama generation, full model-context accounting, and HTTP-level Ollama acceptance tests remain open. |
| Category and tags | The library displays and filters primary categories and secondary tags. Review can save an approved category independently of classifier suggestions, with backward compatibility for prior review records. Review history and approved status in the library remain open. |
| UI audit | `src/main.rs` was reviewed at the source level across diagnostics, library, Whisper settings, application settings, logs, classification review, and PhotoPrism preview. Simplified repeated headers and descriptions while keeping parameter help and processing scope. Comprehensive rendered interaction, accessibility, appearance, and resolution checks remain open. `AGENTS.md` requires the supplied skill for future UI work. |
| Remaining sound features | Stream large detection logs, validate raw event ordering and coverage, expand canonical instrument mapping, add configurable thresholds, expose raw and timed evidence in the inspector, and generalize annotations to end and instrument markers. |
| Startup and visual pipeline | Optional-model smoke generation, visual sampling/inference, no-audio classification, and visual-model selection remain open. |
| Jobs and output layout | Mirrored versioned outputs, durable queue/resume, retries, bounded worker pools, persistent Whisper inference, and benchmark comparison remain open. |
| Protection and sync | Existing read-only preview retained. File race defenses, live compatibility, and disposable-server acceptance tests remain open. Additive writes require live contract and permissions verification. No live mutation was performed. |
| Packaging | Existing macOS build scripts retained. Application bundle, Intel validation, and signing remain open. |

Validation on Apple Silicon macOS: Cargo formatting and all-target compilation passed. Clippy completed with the existing argument-count warning in the artifact commit helper. Python smoke and edge-case suites, native Swift compilation, and the real FFmpeg and Whisper/SoundAnalysis suites passed. The broader run used synthetic local media.
