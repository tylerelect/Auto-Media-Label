# Feature development checklist

| Area | Status and evidence |
| --- | --- |
| Read-only discovery, source revisions, WAV validation, Whisper defaults, music exports | Existing functionality retained. Covered by the Rust suite and local media integration tests. |
| Sound aggregation | `classification::aggregate` merges overlapping detections per label, distinguishes sustained and incidental sounds, and reports unique duration, coverage, and longest interval. Classification saves `sound-summary.json`. An aggregation regression covers duplicates, continuation confidence, and isolated false positives. |
| Semantic classification | Bounded timed cues, response schema, verified citations, and measured token counts. Startup checks an actual schema response when Ollama is configured. Local HTTP fixture covers the request and context limit. Live Ollama model results remain unverified. |
| Category and tags | Library shows suggested, approved and rejected status. The review inspector shows current and earlier decisions, sound evidence, and searchable original or annotated subtitles. |
| UI audit | Rust source audit covered diagnostics, library, Whisper settings, settings, activity, review, and PhotoPrism preview. All seven screens have headless light and dark render smoke coverage at two window sizes. Full interaction and accessibility testing remains open. |
| Sound | Stream raw SoundAnalysis detections to an exclusive file while validating ordered windows, duplicate labels, bounds and completion. Keep the actual classifier inventory, configurable hysteresis, coverage, weighted confidence, and timed annotation files. Real instrument accuracy remains unmeasured. |
| Startup and visual pipeline | Apple Vision and optional local model paths remain available from Analyze frames. Direct WebDAV range sampling uses the conditional loopback bridge. Silent media can be classified from visual evidence. |
| Jobs and output layout | Mirrored versioned media outputs, legacy reads, durable batch plans, pause/resume, short transient HTTP backoff, and up to four concurrent audio-only workers. Inference remains serial. Whisper benchmark supports two profiles. Activity shows per-file progress and errors. Transcribe-only batches reuse a loaded Whisper model for up to four files in compatible single-processor profiles. The installed build passed byte-for-byte transcript comparisons after speech and silence. Reuse across separate jobs remains open. |
| Protection and sync | Output folder creation uses pinned directory descriptors. Read-only preview shows verified identity and label differences. Concurrent same-user path replacement across files and subprocesses still requires wider verification. Additive writes remain out of scope while the live server is read-only. |
| Packaging | Production script creates a macOS app bundle with the helper and diagnostic WAV. Intel execution, Developer ID signing, and notarization remain open. |

Validation on Apple Silicon macOS: 41 local Rust tests passed, including real FFmpeg, Whisper/Metal/SoundAnalysis, and Apple Vision integrations. The Ollama HTTP path passed against a simulated service. Both Python smoke suites passed. Rust formatting and all-target compilation passed. Clippy reported the existing argument-count warning in the artifact commit helper. The ARM64 bundle built and launched with an isolated configuration. The authenticated PhotoPrism collection probe failed, and an unauthenticated metadata request reproduced a connection timeout on port 2342. Tests issued read-only requests.

## Topic taxonomy

Use `SF` for short-form content, including TikTok videos and Instagram Reels. The classifier uses these categories and preserves Unknown when evidence is insufficient.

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

The app uses Apple Vision first. Qwen3.5-4B with Q4_K_M weights and a Q8_0 projector is the first optional candidate. LFM3-VL-2B is the speed challenger. The supervised process accepts only loopback requests and consumes at most three selected frames. It uses local GGUF files and has a macOS memory watchdog. The app falls back to Apple Vision if optional inference fails or is deferred.

Native vision samples at 5%, 23%, 41%, 59%, 77%, and 95% of the duration. It records actual FFmpeg timestamps and reduces sampling to four frames under memory pressure. Vision and classification results are immutable. PhotoPrism access remains read-only.

The integration test uses a synthetic silent video, actual FFmpeg and Apple Vision, and a simulated local model server. It verifies direct streaming, artifact reuse, silent classification, and the two benchmark image formats. Real Qwen and LFM3 results, accuracy on the approved clips, and measured combined Whisper and vision memory remain open.
