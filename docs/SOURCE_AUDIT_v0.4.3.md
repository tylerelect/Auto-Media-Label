<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

> Historical report. See the [current development checkpoint](DEVELOPMENT_CHECKPOINT.md) and [pilot validation](PILOT_VALIDATION.md) for later results.

# Source audit — v0.4.3

## Scope and verification boundary

This revision extends v0.4.2. Review focused on the cross-module paths for discovery, stage planning/resume, validated artifacts, selected-frame analysis, OCR, audio/speech alignment, search, Examples and Options. Module contracts and comments at important integration boundaries were added throughout the Rust source and native helpers. This is not a certified exhaustive line-by-line security audit; it does not establish that every line or dependency is defect-free. Rust compilation, Rust tests, native Apple SDK type checking, actual macOS UI verification and the formal Rust UI skill compliance review are not performed in this delivery (compilation and skill review deferred by request).

## Changes and why they interact safely

| Area | Change / invariant |
|---|---|
| Native OCR | Reuses Vision requests and JSON encoder; for identity transforms, uses the decoded pixel buffer directly; keeps existing transform path for rotated/mirrored video. Tracks constant metadata once; disables sample copying and bounds autoreleased temporaries. |
| Repeated frames | Same decoded frame ID or exact SHA-256 pixel digest reuses OCR; retains separate sample slots. Tightly packed buffers are hashed in a single call. No approximate perceptual deduplication. |
| FFmpeg | Removes unused showinfo pixel checksums in both selected-frame and per-second paths. Integer PTS metadata remains; artifact/source SHA-256 is unchanged. |
| Persistent Vision | One sandboxed worker per fallback attempt, launched lazily on the first uncached sampled frame. Protocol 2: big-endian dimensions, bounded BGRA payload, one JSONL response, clean EOF, cancellable writes/reads, timeout and process-group cleanup. No temporary image files or network. Rebuild the native helper with the application. |
| Frame timing | Native and fallback cap each presentation window at the earliest known explicit frame end or following PTS (and native track end). Missing samples remain explicit; old artifacts remain readable but are not reused under a changed processing fingerprint. |
| Timeline | Original speech and SoundAnalysis times remain WAV-relative. Derived search index may estimate media-relative positions using the first audio stream's start minus container start. If unavailable/negative, keep WAV-relative and avoid a video-position jump. Estimated offsets are not precise edit-list or discontinuity correction. |
| Queue and receipts | Prevent duplicate legacy selected-frame scheduling, reject duplicate saved stages, constrain no-audio receipts to valid media/run identities. |
| Cancellation / review | Reject canceled Whisper outputs; parse legacy SoundAnalysis metadata separately from detections; select current valid classification lineage instead of accepting damaged newest run. |
| Examples / Stages | The same five stages are presented; independent preview WAV/force checkboxes start from actual selections. No Run, Run all or Run diagnostics in Examples. Active job cancellation remains available; leaving Examples cancels its verification worker. Actual stage settings are unaffected by preview edits. OCR tooltip reflects direct stream capability; OCR-only library row uses OCR duration if audio/selected frames are absent. |
| Options | Preserved existing four settings sections, all six Whisper groups, OCR language correction, explicit WAV prerequisite and model path controls. No settings defaults removed. |

## Research and performance decisions

- Apple AVAssetReaderOutput: https://developer.apple.com/documentation/avfoundation/avassetreaderoutput — disabling unnecessary sample copies when buffers are read-only.
- Apple Vision image request handler: https://developer.apple.com/documentation/vision/vnimagerequesthandler — direct pixel buffer input and orientation.
- Apple text recognition: https://developer.apple.com/documentation/vision/recognizing-text-in-images — keep `.accurate` and full resolution; raw-only mode is optional, not silently forced. Increasing minimum text height or downscaling would risk missing small text.
- Apple track output: https://developer.apple.com/documentation/avfoundation/avassetreadertrackoutput — decoder-native YUV/NV12 may avoid conversion for H.264; not enabled here without comparing OCR accuracy and color/rotation handling on Apple Silicon.
- FFmpeg documentation: https://ffmpeg.org/ffmpeg.html — hardware decoding may incur copy overhead. VideoToolbox success is not proof of hardware usage. Measure native, hardware fallback and software fallback on the target Mac.
- FFmpeg showinfo: https://ffmpeg.org/ffmpeg-filters.html#showinfo — checksum calculation is unnecessary for timestamp metadata. The actual source and artifact integrity hashes remain mandatory.

No claim of absolute fastest performance is made. Full-resolution fallback still transfers every decoded BGRA frame to Rust (only sampled frames go to Vision), which is expensive for long/4K/high-FPS clips. Avoid replacing that transport with an FPS filter until exact source PTS and gap/repeat semantics are verified. Repeated sparse selected-frame seeks remain intentional for local files, where decoding the whole clip for six samples may be slower; remote sparse access depends on codec, keyframe layout and network conditions. Benchmark before changing. Qwen stays on at most selected frames. Repeated verification hashes may also dominate on large files; do not remove them blindly.

## Executed checks

captions.mp4 decoded 180 frames, 373248000 bytes, sample PTS [0, 1000, 2000, 3000, 4000, 5000] dimensions (960, 540)
captions.mkv decoded 180 frames, 373248000 bytes, sample PTS [0, 1000, 2000, 3000, 4000, 5000] dimensions (960, 540)
short.mp4 decoded 12 frames, 24883200 bytes, sample PTS [0] dimensions (960, 540)
vfr.mp4 decoded 43 frames, 89164800 bytes, sample PTS [0, 1000, 2000, 2900, 3967, 4900] dimensions (960, 540)
rotated.mov decoded 180 frames, 373248000 bytes, sample PTS [0, 1000, 2000, 3000, 4000, 5000] dimensions (540, 960)

FFmpeg Linux fixture microbenchmark; 6-second 960x540 H.264 clip, software decode, raw output to /dev/null, 3 trials per setting.
showinfo checksum=1: median 0.4639 s; runs 0.5177, 0.4639, 0.4574
showinfo checksum=0: median 0.2233 s; runs 0.2519, 0.1406, 0.2233
Raw output equality: SHA256=eb67bdf15f6e17a4a55670f0fa3009d75e87d9fe4f2ff83829fe1c902111961b in both paths.
Not an Apple Silicon or end-to-end OCR benchmark.

Swift frontend syntax, Python syntax, shell syntax and version metadata verified. An earlier fixture lacking rotation metadata was rejected by the test; rerun on the verified rotated MOV passed. These are external transport checks, not execution of the Rust pipeline or Vision. No model downloads, live WebDAV calls or media uploads were made in this revision.

## Required Mac-side follow-up

Run existing regression tests and `python3 tests/ocr_worker.py /absolute/path/to/diagnostics /path/to/captions.mp4` after generating fixtures with `tests/ocr_fixture.py`. Test both OCR modes, rotated media, missing/repeated frames, interrupted/truncated worker protocol, cancellation, source/worker identity changes, 4K and VFR clips, and the three UI tabs. Compare throughput, memory, time to first OCR sample and accuracy against v0.4.2 using the same clips. Use the new UI tests for preview isolation and render smoke tests; they are written but not executed here. Verify color/rotation behavior, real audio start offsets, and that existing user settings and read-only protections are preserved. Library status summaries remain manifest-based; full integrity verification is performed for processing/reuse/search/Examples. Do not treat a summary as proof of current file hashes.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)
