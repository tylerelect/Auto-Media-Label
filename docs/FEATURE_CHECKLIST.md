# v0.4.4 source additions

Named Whisper presets, Apple Vision-only switch, PATH-first LM Studio discovery, minimum 1024 image tokens and abstention prompt restored from the separately tested Mac branch. Independent OCR remains intact; validated legacy OCR is searchable with scheduled timestamps. Library status filters, select unfinished, and dimmed saved-stage indicators use validated current-revision artifacts. One local or mounted SMB output root with optional SMB startup guard. Native runtime verification pending; older checklist below is historical.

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
- SF – other
- Other

Use visual, transcript, sound, and source evidence as available. A short or vertical clip alone does not establish short-form content. Keep instruments such as piano and organ as secondary tags. Use `SF – other` when short-form content is established but no listed topic fits, `Other` for supported out-of-scope content, and `Unknown` when evidence is insufficient.

## Vision implementation and model evaluation

The app uses Apple Vision first. Qwen3.5-4B with Q4_K_M weights and a Q8_0 projector is the first optional candidate. LFM3-VL-2B is the speed challenger. The supervised process accepts only loopback requests and consumes at most three selected frames. It uses local GGUF files and has a macOS memory watchdog. The app falls back to Apple Vision if optional inference fails or is deferred.

Native vision samples at 5%, 23%, 41%, 59%, 77%, and 95% of the duration. It records actual FFmpeg timestamps and reduces sampling to four frames under memory pressure. Vision and classification results are immutable. PhotoPrism access remains read-only.

The integration test uses a synthetic silent video, actual FFmpeg and Apple Vision, and a simulated local model server. It verifies direct streaming, artifact reuse, silent classification, and the two benchmark image formats. Benchmarks record the sampled peak sum of the Organizer and local vision server physical footprints. The sum excludes external processes. Real Qwen and LFM3 results, accuracy on the approved clips, and measured combined Whisper and vision memory remain open.

Current release verification is incomplete; see [FINAL_AUDIT.md](FINAL_AUDIT.md).
