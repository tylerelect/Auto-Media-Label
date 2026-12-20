# Current extension proposal

<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).


> **Current decoder behavior:** If FFmpeg detects a resolution change, OCR can retry once with software decoding on a fixed square canvas. The canvas is bounded at 4,096 pixels per side. Frames keep their aspect ratio, are never enlarged, and are padded without cropping. The retry takes timestamps from before scaling and records the canvas in the manifest as `normalized_canvas_px`. Retained screenshots from that retry depict the canvas. An interrupted or invalid decode cannot publish a validated result.


See [OCR_COMPLETION.md](OCR_COMPLETION.md) for optional retained screenshots per video, standalone image OCR, FFmpeg alternatives, storage and thermal integration. The existing in-memory OCR path remains unchanged. The verification notes below describe the earlier source revision; see [FINAL_AUDIT.md](FINAL_AUDIT.md) for newer Mac evidence.

# Media Label — Text from Video (v0.4.3)

## Use

In **Stages**, select **Text from Video**. It is off by default. **Analyze selected frames** still does the existing small-frame object/text pass and optional local Qwen review; it does not run the full OCR scan. **Run all** includes OCR. In Settings, **OCR language correction** runs both literal and corrected accurate Vision passes; disable it for literal-only recognition. No external models are installed or downloaded.

- **Refresh Library:** read-only WebDAV discovery only; never starts automatic stages.
- **Refresh Local Results:** reload the saved library snapshot and local result metadata, without contacting PhotoPrism.
- **Refresh Evidence:** validate/rebuild the local derived index and reload the search or timeline.
- **Classification Review:** run video OCR, select one video, and choose **Load selected review**. Expand **OCR food evidence** to see timestamped recipe, cooking, or food review phrases. **Use Food** or **Use SF – food** fills the category for approval. The short form suggestion requires existing short form evidence. Silent videos can be approved using video OCR alone. **Refresh Review** loads newly saved evidence.
- **Video/Image OCR:** approved Food and SF – food videos are recommended at their current sampling interval. Turn on **Include provisional suggestions** to include unapproved food suggestions.
- **Text & timeline:** search filename, speech, OCR or sound; click a video match to open its time-ordered local evidence. The three timeline filters can be combined independently. OCR alternative readings are explicitly labeled and searched when a query is provided. OCR's decoded timestamps are shown separately from sampling slots (hover on a time). The timeline is an evidence table, not a video playback control.

## Pilot coverage

The [local pilot](PILOT_VALIDATION.md) processed 11,102 playback frames with a temporary harness using the native recognizer. The app's normal path still samples once per second by default. Full-frame evidence exposed brief text missed at 1 Hz.

## Sampling and artifacts

Sampling starts at zero and uses a 1 second interval by default. Change it in **Options → OCR**, or set a video override in **Video/Image OCR**. Clips shorter than their interval have one slot. AVFoundation sequentially decodes local frames and uses media presentation timestamps plus sample durations and bounded lookahead. Missing frame slots are explicit, not silently interpolated. The FFmpeg fallback probes container metadata, then sequentially decodes frames once per attempt, pairing full-resolution BGRA bytes with showinfo integer PTS and time base. The earliest explicit duration end, next presentation timestamp, or known track end establishes the presentation boundary; at EOF use a known frame duration or video-track end, not an audio tail. The original media is never transcoded or overwritten. Bounded pipes transfer sampled pixels to a persistent native Vision helper through stdin; neither decoder writes intermediate frame files. A new run directory is used for each failed/retried attempt. The same sampled frame or exact repeated decoded pixel digest can reuse recognition; each sampling slot retains its own evidence. No approximate perceptual deduplication.

Vision runs locally in accurate mode, full decoded resolution, orientation applied. It preserves literal and language-corrected candidates with confidence and bounding boxes, and performs automatic language detection on macOS 13+. Apple chooses the available compute devices; no measured claim of Neural Engine execution. When the corrected reading differs, the literal best reading is preserved as a candidate. Search includes alternative candidates but labels them as such. Recognizer errors fail the run; no successful partial manifest is published. A native failure can try the fallback, but cancellation never does.

Within the existing immutable media run structure (`ocr/by-source/.../<run-id>/`):

| File | Contents |
|---|---|
| `samples.jsonl` | requested_ms, actual timestamp_ms, frame_id, status, original/Unicode-normalized detection, confidence, normalized bounding box and alternatives |
| `intervals.jsonl` | text, first/last observed PTS, first/last requested sampling slots, observation count |
| `ocr.csv` | equivalent merged interval export; spreadsheet-formula prefix protection |
| `manifest.json` | media key/revision, source SHA-256, engine/tool hashes, OS build, settings, sample counts, measured timing, output hashes |

The merger requires consecutive samples, exact NFC/whitespace-normalized text, and overlapping compatible bounding boxes. Missing frames or different text end the interval. A recurring caption after a gap gets a new interval. **First/last observed are sample evidence, not proof of continuous visibility.** Raw records remain authoritative; alternatives never overwrite raw evidence. Existing Whisper TXT/SRT files are untouched; sound classifier windows remain their own source.

The SQLite index lives under `content-index/snapshots/<uuid>/`. It is derived lazily on evidence search from validated current-revision artifacts. Snapshots are immutable; reuse requires an input fingerprint and matching index hash. Search uses case-folded literal substrings (not SQL wildcards), paginates 200 results, and can be canceled between media/records. Validated results are never indexed from failed/incomplete OCR runs. Revalidation on large libraries can be expensive. No automatic deletion or cleanup of any user data or intermediate output.

## Input modes, compatibility, performance

- Cached WebDAV file: sequential native decode preferred; FFmpeg supports a broader container/codec set. Existing discovery already covers MOV, MP4, M4V, MKV, AVI, WebM, MTS/M2TS, MPG/MPEG, 3GP, WMV, FLV, TS and video MIME types. Extensions alone do not establish codec support. Some unsupported/damaged/DRM/encrypted files still fail with an error.
- Mounted file: uses the existing remote SHA-256 verification before processing; no local copy is created by the OCR stage.
- Direct WebDAV stream: uses the existing loopback range bridge, strong ETag and known size. FFmpeg reads through the range bridge once per decoding attempt (container seeks and metadata probes may request ranges again). The bridge forwards verified 4 MiB chunks with bounded write-stall deadlines. No implicit cache-policy switch; a stream identity is not a full content SHA-256.
- FFmpeg requests VideoToolbox first and retries with software on failure, in a new output directory. Native acceleration is automatic. Successful hardware-requested or software decoding attempts are recorded (historical manifest counter names are retained). Actual hardware utilization and throughput remain unmeasured. Full-resolution BGRA transfer can be expensive. Frame size is capped at 128 MiB. A detected resolution change can use the bounded retry described above.
- Manifest timing values are measured in the actual run (prepare, decode, recognition, processing wall time, total before commit). Native decode timing measures reader calls, not a pure GPU benchmark. FFmpeg decode timing is residual processing wall time minus measured OCR subprocess time; it includes transfer, hashing and other overhead, not pure decoding. OCR timing includes helper startup. Indexing progress reports actual media counts. No benchmark or peak-memory measurement on Apple Silicon is available yet.

## Test and verification handoff

On a Mac after building the helper:

```bash
cargo fmt
cargo check --all-targets --locked
cargo clippy --all-targets --locked
cargo test --all-targets --locked
python3 tests/ocr_fixture.py /tmp/media-label-ocr-fixtures --helper /absolute/path/to/native/diagnostics
# For just the resolution-change and still-image fixtures, use --mixed-only instead of --helper.
ORGANIZER_NATIVE_HELPER=/absolute/path/to/native/diagnostics \
ORGANIZER_OCR_FIXTURES=/tmp/media-label-ocr-fixtures \
cargo test --locked real_native_ocr -- --ignored --nocapture
ORGANIZER_NATIVE_HELPER=/absolute/path/to/native/diagnostics \
ORGANIZER_OCR_FIXTURES=/tmp/media-label-ocr-fixtures \
cargo test --locked real_native_video_ocr -- --ignored --nocapture
```

The fixture has ALPHA 100 during 0–2 and 4–6 s, ALPHA 101 during 2–3 s, blank at 3 s, FLASH at 3.2–3.5 s, overlapping spoken audio, and a synthesized chord. Native smoke tests check slots, actual timestamps and clear captions; Rust tests check separate intervals, candidate search, source separation, CSV safety, cache reuse, corruption, cancellation, and FFmpeg fallback. Positive-offset MOV passed. The variable-dimension MKV fixture verifies caption changes across the resolution boundary, original presentation timing and cancellation without publishing an artifact. Negative-offset native media, timestamp discontinuities, live PhotoPrism, accessibility/focus/resize, unsupported codecs, long VFR files, and cancellation during inference/indexing remain unverified. The synthetic chord is not guaranteed to receive a music classification; actual SoundAnalysis and Whisper inference need a provisioned Mac.

A 1 Hz sampler can miss any text that occurs entirely between slots (including FLASH). Longer text can also be missed due to blur, size, low contrast, OCR recognition errors, or missing decoded frames. For continuous text capture a future higher sampling rate would trade accuracy for runtime.

### Verification of this source revision

Linux: synthetic fixture generation, FFprobe timestamps, FFmpeg selection of six frames, and Swift parser syntax were checked. Rust compilation, formatting, Clippy and test execution, Swift linking/type checking against Apple SDKs, Apple Vision OCR accuracy, native UI rendering and macOS performance were **not** verified. Run the above checks before deployment. Previous `TEST_RESULTS.txt` belongs to the earlier revision and is not evidence of this implementation passing.


**Next implementation (proposed, not current behavior):** see [Video/Image OCR and tagging design](VIDEO_IMAGE_OCR_AND_TAGGING.md) for the authoritative configurable frame extraction, tag-first workflow, UI order, and file modification map. See the priority handoff for storage and thermal gates.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)

## User pilot failure — 2026-12-16

Both additional MP4 clips failed native OCR (`Video OCR: unsupportedVideo`) and raw fallback (`Raw video OCR: unknownError`). Neither produced validated OCR. See [pilot output](PILOT_VALIDATION.md#two-additional-clips-user-terminal-output-2026-12-16). Investigate recognition and transport before claiming end-to-end OCR success.
