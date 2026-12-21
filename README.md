<!-- current-pilot-status -->
> **Current status (2026-12-21):** Signed warning-free macOS build, 134 tests passed, 24 ignored. Both previously failing MP4s passed after the Vision runtime was warmed; cold-runtime and physical storage/thermal acceptance remain open. [UI guide](docs/UI_GUIDE.md) · [Remaining work](docs/REMAINING_WORK.md) · [Checkpoint](docs/DEVELOPMENT_CHECKPOINT.md).

> **Current source status (2026-12-16):** See the [pilot validation and journal follow-up](docs/PILOT_VALIDATION.md) and [development checkpoint](docs/DEVELOPMENT_CHECKPOINT.md). The dated reports below describe earlier revisions.

> **Round 5 development checkpoint (2026-12-04):** Per-revision OCR intervals, immutable forecast/observed receipts, retained-byte aggregation, identity fault latching and opt-in selected-frame PNG encoding added in source. Portable transport and scoring tests passed; Rust and macOS checks blocked. All five priority gates remain open. See [current audit](docs/DEVELOPMENT_ROUND5_AUDIT.md) and [Codex continuation prompt](docs/CODEX_MAC_NEXT.md). Earlier results below are historical; acceptance requirements remain unchanged.

> **2026-12-04 round 4:** Cancellation-aware WebDAV transport and per-attempt retained-storage observations implemented in source; new Rust tests not run. No priority release gate accepted. See [round 4 audit](docs/DEVELOPMENT_ROUND4_AUDIT.md) and current `TEST_RESULTS.txt`. Previous results below are historical.


> **2026-12-04 round 3 development status:** See [current implementation audit](docs/DEVELOPMENT_ROUND3_AUDIT.md) and the current `TEST_RESULTS.txt` at the repository root. New cumulative logical write controls, saved output identity, opt-in still-image OCR, advisory OCR rules and configurable thermal dispatch are implemented in source but not Rust-compiled or native-verified. Earlier results below are historical. All detailed acceptance requirements remain in force; 0/5 priority release gates accepted.

> **2026-12-04 continuation checkpoint (not a release):** Subsequent source edits add partial storage write guards, an optional per-artifact cap, expanded forecasts, thermal dispatch checkpoints and experimental FFmpeg screenshot-file OCR/retention. Independent portable tests passed; Rust compilation and native macOS verification remain blocked. None of the five priority release gates is accepted. See the [continuation audit](docs/DEVELOPMENT_CONTINUATION_AUDIT.md) and root `TEST_RESULTS.txt` for current status. Historical descriptions/results below are retained; acceptance requirements remain in force. Do not enable unattended processing.

## Next development priorities

> **2026-12-04 development status (unverified):** Development handoff: four-tab UI, preliminary storage estimates, shared thermal dispatch, configurable timestamped OCR and tag-first selection have partial source implementations. The production application is unverified; standalone images and actual screenshot-file extraction remain open. [Current implementation audit](docs/IMPLEMENTATION_AUDIT_2026-12-04.md).


See [priority implementation handoff](docs/PRIORITY_HANDOFF.md): storage forecasting, GPU-first thermal protection, OCR screenshot retention and standalone image OCR. These are proposed completion tasks; the current code has not changed in this documentation update. Use a small pilot, not an unattended full-library run.

# Media Label 0.4.4 — existing results and local/NAS output

Library processing filters separate unprocessed, partial and all-stages-saved videos. Stages show saved/N/A counts and dim when all selected videos have a validated saved result; current settings are rechecked during Run. Select unfinished videos to continue existing work. In Options → Storage, choose a dedicated primary output folder and register external or Finder-mounted SMB overflow folders for automatic storage rollover. See [development and install guide](docs/DEVELOPMENT.md). Legacy Vision OCR exports remain searchable with explicitly labeled scheduled timestamps. Named Whisper presets and the Apple Vision-only toggle are restored, with optional LM Studio runtime discovery and Qwen image/prompt safeguards. See the [complete desktop UI guide](docs/UI_GUIDE.md) for current controls, navigation and storage setup.

Examples can explicitly verify saved files and compare local processing fingerprints and prerequisite lineage, reporting reuse candidates, new runs, blocked stages and conditional cases. By default, FFmpeg OCR streams decoded frames in memory to a persistent Apple Vision worker, without intermediate image files or repeated batch decoding. An opt-in file workflow (`ocr_file_extraction`) creates PNG screenshots with timestamp mappings and optional retention (`ocr_keep_screenshots`). Synthetic native parity passed; the release acceptance matrix remains open. The native path avoids extra image conversion for unrotated frames. See [source audit and performance notes](docs/SOURCE_AUDIT_v0.4.3.md). Examples shows synthetic and selected-library projected export paths, expandable file descriptions, support files and reuse/force policy. Enable **Include required WAV** to explicitly add audio extraction before speech or sound classification, including automatic jobs. No preview creates media artifacts or starts processing jobs. Explicit verification reads local files and checks local tool capabilities; execution still rechecks source identity and runtime readiness. See [future development](docs/FUTURE_DEVELOPMENT.md) for outstanding validation.

> **New in v0.3:** optional per-second on-screen text recognition, local evidence search and refresh controls. See [Text from Video](docs/video-ocr.md) for behavior, limitations and verification.

## Previous v0.3 features

macOS-first Rust/egui desktop application under development. Earlier revisions have Apple Silicon test infrastructure; this revision has not been compiled or run on macOS. Production deployment still requires the safety and live-server checks listed below. This repository does not provide a signed installer.

## Implemented source

- Startup dependency checks: FFmpeg/FFprobe, WebDAV, output and free space, Whisper model file presence and CLI capabilities from `--help` (hashes and inference are checked during transcription or benchmarking), Metal GPU command, SoundAnalysis initialization and analysis, optional Ollama inventory and optional read-only PhotoPrism API. Stage-specific readiness means an unavailable Whisper model does not block scanning or a verified audio stage. API readiness is separate. User-selected settings are not silently changed.
- Recursive Depth:1 PROPFIND with successful property status, self-collection and child-boundary checks; strict URL/path validation, ETag-based change detection and externally removed-file reporting. Weak/missing ETags conservatively trigger new revisions. Source snapshots are immutable and keyed by source URL plus account. Malformed snapshots fail closed; an explicit recovery scan ignores old snapshots and creates a fresh one without deleting old data or automatically processing media.
- In-memory SQLite for change queries, rebuilt from immutable snapshots; append-only job start/end receipts; interrupted attempts identified on restart. Retry by running the applicable stage; validated manifests are reused. The app reconstructs interrupted batch plans for explicit resume.
- Three explicitly selected input modes: read-only mounted original, retained verified HTTP download cache, or experimental direct WebDAV range streaming. No automatic fallback. Strong-ETag cache entries can be reused after checksum and remote revision checks. Mounted inputs require a strong WebDAV revision and a streamed SHA-256 match before extraction or reuse.
- Direct streaming binds a random-token HTTP resource on 127.0.0.1 only; upstream uses authenticated GET/HEAD with If-Match, validates response ETag, range, Content-Length and encoding. No full local video copy in direct mode. Requires strong quoted ETag, known positive size and range-capable server. The token is not a WebDAV credential. Input demuxers and protocols are restricted; macOS confines FFmpeg outbound connections to the job’s loopback port. Requests have a 90-second upstream deadline and bounded socket deadlines; slow connections may fail. The mode is disabled by default. The Rust bridge passes synthetic WebDAV and real FFmpeg integration tests; live PhotoPrism remains unverified.
- Mono 16 kHz PCM16 WAV conversion, no-clobber flags, unique version directories, exact RIFF/RF64 physical container and sample count validation, FFprobe metadata check and complete second decode pass. Compares duration to audio-stream duration when available (not the longer video container duration). Multi-track audio selection currently uses first audio stream. No-audio recordings receive a separate state and are not transcribed; reliable no-audio revisions may be skipped on later attempts unless forced.
- Whisper TXT/SRT, checks for UTF-8, cue numbering, bounds, timing order and whitespace-normalized text agreement; empty results require review. This conservative validation may reject some legitimate CLI formatting variations and does not prove transcription accuracy. Model and settings fingerprints checked before/after processing. Six approved settings categories, additional processor, prompt, VAD, word threshold, regex and grammar controls, initial presets, one-file prefix benchmark (1–600 seconds) with retained outputs and timing. Compatible local builds retain one Whisper model across jobs.
- SoundAnalysis timestamped results, local Ollama suggestions from transcript excerpt, engine identity fingerprints. Manual local tag review checks current audio/transcript/classification lineage before saving a separate immutable review. Inferred labels are suggestions, not factual proof of emotions or activities.
- Optional read-only PhotoPrism integration: separate Keychain bearer token, HTTPS same-origin API URL, full original streamed through SHA1/SHA256 hashing (no cache created), exact original-relative path and file-hash match, rejects ambiguity and checks audio source hash where available. Saves local proposed label preview; **no PhotoPrism mutation endpoint is implemented**. API server behavior/version must still be tested. The preview compares existing labels with proposed additions.
- Retained cross-process lock sentinel, no explicit deletion/rename of media or output files, exclusive creation, output checksum manifests, bounded subprocess output, deadlines/cancellation, periodic disk-reserve checks. Job-level failures logged; no output automatically cleaned up. The lock is advisory. Media tools run with OS-enforced write restrictions, and artifact reads reject symlinks and hard links.

## Run Media Label on macOS

The app requires macOS 12 or newer, FFmpeg, FFprobe, Whisper.cpp and its model files. Building also requires Xcode Command Line Tools and Rust. Apple Silicon is recommended.

For a Finder launch, use an existing configuration at `~/Library/Application Support/PhotoPrism Organizer/config.toml`. If you need a new configuration, copy `config.example.toml` there. Set the WebDAV URL, account and an existing local output directory. Select your cached Keychain credential in the configuration. HTTP requires `allow_http = true` and sends credentials in plaintext.

From the repository root, build the production app:

```sh
./scripts/build-prod.sh
```

Open `target/prod/Media Label.app`, or run:

```sh
open "target/prod/Media Label.app"
```

For development, pass the same configuration to the launcher:

```sh
./scripts/launch-dev.sh "$HOME/Library/Application Support/PhotoPrism Organizer/config.toml"
```

Without an argument, the development launcher looks for `config.toml` in the repository. An explicit path overrides the Finder configuration. The launcher builds the Swift helper as needed.

In the app, run diagnostics and scan the network. Select recordings in **Stages**, check the desired stages, and click **Run**. With no recordings selected, Run requires explicit confirmation for the entire library. Use **Options** to adjust settings. Open **Examples** to preview the configured output paths and artifact descriptions for three synthetic videos without starting processing. See [future development](docs/FUTURE_DEVELOPMENT.md) for remaining stage-dependency and preview work.

## Search, progress, and music

- Media Library filters combine filename/path text, folder, extension, date range, file size in MiB, and missing outputs. Filename dates come from patterns such as `20261128_230828000_iOS.mp4`, `VID_2026-11-28.mp4`, or `2026_11_28.mp4`. Unknown sizes and dates fall outside bounded filters. Choose **Select matches** to limit processing to the current results across all pages. Changing a filter does not clear existing selections.
- Scans show the number of videos found while WebDAV enumerates the library. Processing shows separate batch and current-stage bars.
- With Apple SoundAnalysis enabled, **Classification Review → Load selected review** shows when music was first detected and the approximate intervals. It can read earlier runs that saved sound events. The reported start is the beginning of a classifier window, and confidence is the peak within an interval. Sustained music in two or more distinct detection windows adds `[music]` to a separate TXT/SRT pair during classification. For an older run, use **Save / show transcript with [music]** in the review panel. The generated Whisper files remain available.

## Vision and classification

For journal suggestions, run **Transcribe**, **Analyze selected frames**, then **Classify**. With a working local Qwen backend, the source uses timestamped speech near the selected frames. A firsthand observation or stationary diary can qualify. Brief greetings, a selfie alone, and known short-form videos do not establish a journal. Review the local result before approval.

1. Under **Stages**, select your videos, check **Analyze selected frames**, and click **Run**. Apple Vision samples up to six frames, including from direct WebDAV streams.
2. Check **Classify** to combine saved visual evidence with any available transcript and SoundAnalysis results. Silent videos can use visual evidence alone.
3. Use **Run all** to run audio extraction, transcription, selected-frame analysis, Text from Video, and classification in order. Enable **Analyze frames during automatic classification** to include vision in scheduled jobs.
4. Use **Classification Review** to inspect the category, short-form status, suggested tags, and supporting evidence.

Set **Short-form source folder** or **Non-short-form source folder** only for a verified collection. Paths are relative to the scanned WebDAV folder. Enter `.` to trust the entire scanned collection. Leave both blank for a mixed collection. Repeated platform branding and a creator handle can establish short form. Clip length and orientation do not determine it.

For optional multimodal review, create `models/` in the checkout with `mkdir -p models`. Save both files there under these names:

- `models/Qwen3.5-4B-Q4_K_M.gguf`
- `models/mmproj-Qwen3.5-4B-Q8_0.gguf`

Git ignores this folder. Builds from this checkout use the pair when both model fields are blank. Use a compatible local Metal build of `llama-server` on your `PATH` or in a standard Homebrew location. **Application settings → Vision** still accepts explicit paths for a different runtime, model and projector. Use those fields for LFM3-VL-2B comparisons or when you move the models. The app opens local files and never downloads weights.

Apple Vision runs first. Optional inference uses at most three images per clip. Under low memory, Apple Vision samples four frames. The local process stops after each clip or when its sampled physical footprint reaches 10 GB. The watchdog samples process memory at intervals.

A visual tag identifies observed content. A piano or organ playing tag also requires visible key interaction that overlaps sustained SoundAnalysis evidence for that instrument. Classifications and evidence remain local.

### Benchmark vision

Analyze and classify each approved video first. Choose **Benchmark vision** with one video selected and a candidate configured. Repeat with the same retained frames and classification for each candidate. The report compares individual images with a contact sheet. Each variant records three process-cold runs, one warm-up, and three warm measurements. The report includes speech/audio, native vision, conditional, and candidate predictions. It records sampled process footprint and startup and inference times.

Run `python3 scripts/score-vision.py /absolute/path/to/manifest.json` to score an approved set. The manifest has a `clips` array. Each clip includes `id`, `expected` with `primary_category`, `sf_status`, and `tags`, and a `reports` array. Each report includes `candidate`, `condition` (`W0`, `W1`, or `W2`), and `path` to the saved benchmark JSON. Supply ground truth and arrange the Whisper workload separately for each condition. Reports describe process-cold runs with uncontrolled disk cache. Combined Apple Vision, Metal, and Whisper memory still requires platform measurement.

## Review and recovery

- Open **Classification Review** for suggested tags, structured sound intervals, raw observations, and searchable original or annotated subtitles.
- Approve or reject locally. The library shows the latest decision for the current classification. Earlier records remain in review history. Optional apparent transcript tone uses cited words and stays local.
- Sound profiles configure onset, continuation, sustained coverage, window count, and merge gaps. Very short recordings cap minimum coverage at half their duration. Confidence measures the classifier's evidence for a sound.
- Annotated exports add sustained music and instrument sounds. `transcript.timeline.json` preserves event times that overlap speech or fall at the end.
- Choose **Pause after current videos** or cancel mid-batch. **Retry / resume batch** in the global status toolbar loads the latest unfinished batch with matching settings and source revisions.
- Set one to four audio workers for audio-only batches. Inference runs serially. Audio extraction uses the first audio stream.
- Without a compatible persistent worker, a transcription-only run reuses one Whisper model load for up to four eligible WAVs when the CLI advertises multiple inputs and the profile uses one processor. Each WAV gets its own validated output version. Failed groups retry files separately with the same profile.
- Set an optional **Alternate Whisper benchmark profile** to compare two profiles on the same WAV prefix. Provide a TOML file containing the settings from `[whisper_settings]` without that table header.

## Output layout

```
output/
  .organizer.lock                         # persistent sentinel, never removed by app
  scans/<time>-<uuid>.json
  diagnostics/write-probes/<uuid>/probe.txt
  cache/<source-key>/<uuid>/source.video, receipt.json
  audio/<source-key>/<uuid>/audio.wav, source.json, manifest.json
  transcripts/<source-key>/<uuid>/transcript.txt, transcript.srt, whisper.log, manifest.json
  metadata/<source-key>/<uuid>/classification.json, sound-events.jsonl, manifest.json
  ocr/by-source/.../<uuid>/samples.jsonl, intervals.jsonl, ocr.csv, manifest.json
  content-index/snapshots/<uuid>/index.sqlite, manifest.json
  jobs/<source-key>/<uuid>/start.json, end.json
  reviews/<source-key>/<uuid>/review.json
  benchmarks/<source-key>/<uuid>/sample.txt, sample.srt, whisper.log, benchmark.json
  sync-previews/<source-key>/<uuid>/preview.json
  logs/<uuid>.json
```

`source-key` is SHA-256 of source URL; original relative path remains in metadata. New media artifacts live under `<stage>/by-source/` with readable path components, collision suffixes, and unique run directories. Legacy hash-only artifacts remain readable. Unique run directories prevent collisions across names/revisions/settings. Invalid/partial outputs are retained. An artifact is only eligible for reuse when manifest identity and file hashes validate. Existing files are not intentionally overwritten, renamed or deleted. Lock files are opened without truncation. No cleanup action. A corrupt v0.2 snapshot is not silently migrated; use recovery scan to create a new v0.3 snapshot if needed. User has not deployed earlier versions.

**Safety limits:** The macOS media sandbox uses the deprecated `/usr/bin/sandbox-exec`. If macOS removes it, media jobs fail until the launcher is replaced. FFmpeg, FFprobe, Whisper, and the native helper may write only their named new artifacts and cannot fork. Direct FFmpeg streaming permits outbound connections only to its loopback port. This is a child-process policy with filesystem write restrictions. Keep the app and credentials on a trusted Mac and use a dedicated output directory. Concurrent path replacement by a process running as the same user remains a risk. Free-space monitoring does not reserve storage. Network reads can delay cancellation.

## macOS app bundle

See [DEVELOPMENT.md](docs/DEVELOPMENT.md) for the complete build, configuration, Finder installation in `/Applications`, upgrades, and troubleshooting instructions.

`./scripts/build-prod.sh` builds the standalone executable and `target/prod/Media Label.app`. The bundle contains the native helper and the diagnostic WAV. For Finder launches, place a configured copy of `config.example.toml` at `~/Library/Application Support/PhotoPrism Organizer/config.toml`. An explicit config path overrides it.

## Verification and next work

See `TEST_RESULTS.txt`, `CODEX_TEST_HANDOFF.md`, and `CHANGELOG.md` for current evidence and limitations.
The baseline contained 12 passing Rust tests and a Swift Metal compile failure.
The helper now compiles and passes Metal and SoundAnalysis checks on Apple M3 Max.
Rust integration tests exercise WebDAV scanning, conditional ranges, audio extraction, cache reuse, immutable outputs, and recovery records.
The GitHub Actions workflow runs build, regression, media, and native compilation checks on macOS.
Real model tests require a provisioned Mac and run separately from the default suite.

### Whisper defaults

The supplied command remains the reference for defaults:

```sh
for wav in *.wav; do [ -f "$wav" ] || continue; "$HOME/whisper.cpp/build/bin/whisper-cli" -m "$HOME/whisper.cpp/models/ggml-large-v3.bin" -f "$wav" -l en -otxt -osrt -pp -bs 8 -mc 128 -tp 0 -sns --vad -vm "$HOME/whisper.cpp/models/ggml-silero-v6.2.0.bin" -vt 0.35 -vsd 400 -vp 300; done
```

New configurations match the supplied folder command:
English, beam size 8, text context 128, temperature 0, non-speech token suppression, and VAD.
The VAD threshold is 0.35, minimum silence is 400 ms, and speech padding is 300 ms.
TXT, SRT, and progress output remain mandatory for transcription.
The default executable is `$HOME/whisper.cpp/build/bin/whisper-cli`.
The default models are `$HOME/whisper.cpp/models/ggml-large-v3.bin` and `$HOME/whisper.cpp/models/ggml-silero-v6.2.0.bin`.
The application resolves these defaults from HOME; it does not expand shell variables in explicitly configured paths.
Existing saved values override defaults. Missing models fail diagnostics; the app never downloads or substitutes models.
Executable SHA-256 identifies builds without `--version` and detects executable changes between runs.
Metal validation distinguishes the main Whisper backend from Silero's separate CPU backend.

Run additional integration checks with:

```sh
cargo test --locked real_media -- --ignored --nocapture
ORGANIZER_NATIVE_HELPER=/absolute/path/to/diagnostics cargo --config 'profile.test.package.sha2.opt-level=3' test --locked real_native -- --ignored --nocapture
```

For an authenticated collection probe, set `ORGANIZER_LIVE_CONFIG` to a local config and run:

```sh
cargo test --locked live_read_only_webdav_collection_probe -- --ignored
```

The probe issues one depth-zero `PROPFIND`. With a cached Internet password, set `use_internet_keychain = true` and use a source URL without credentials. HTTP sends credentials in plaintext and requires the explicit `allow_http` setting.

The native test uses synthetic silence, the default local models, and disposable output directories.
It validates transcript artifacts, a separate benchmark, SoundAnalysis classification, and local review.
It does not measure speech recognition accuracy or modify a PhotoPrism server.

The [feature checklist](docs/FEATURE_CHECKLIST.md) tracks release verification and remaining limitations.

### Whisper worker and release signing

The development and production scripts build a persistent worker when the supported local Whisper.cpp sources and libraries are present. Set `WHISPER_CPP_DIR` for a checkout outside `$HOME/whisper.cpp`. The worker uses the CLI parser, decoder and subtitle formatters from that checkout. It requires those local Whisper.cpp libraries at runtime. Builds for other CLI versions use the configured CLI. Multi-processor profiles also use the CLI.

The worker keeps one model for the active profile across files and jobs. It exits after 120 seconds without another request. Changing profiles replaces the worker on the next transcription. A benchmark or competing model inference releases the worker. Each recording gets separate TXT, SRT and log artifacts. The sandbox denies worker filesystem writes and network access. The Organizer validates and saves its outputs.

For a release configured with your Apple credentials, run `scripts/sign-release.sh "target/prod/Media Label.app"` with `DEVELOPER_ID_APPLICATION` and `NOTARY_PROFILE` set. This signs the bundle, submits it to Apple, staples the ticket and checks Gatekeeper. Local builds require no submission.

References: https://github.com/ggml-org/whisper.cpp/blob/master/examples/cli/README.md ; https://developer.apple.com/documentation/soundanalysis/ ; https://docs.photoprism.app/user-guide/sync/webdav/ ; https://docs.photoprism.app/developer-guide/api/search/ ; https://docs.photoprism.app/user-guide/search/filters/


**Next implementation (proposed, not current behavior):** see [Video/Image OCR and tagging design](docs/VIDEO_IMAGE_OCR_AND_TAGGING.md) for the authoritative configurable frame extraction, tag-first workflow, UI order, and file modification map. See the priority handoff for storage and thermal gates.

Developer navigation: [Session instructions](AGENTS.md) · [Current work queue](docs/DEVELOPMENT_CHECKPOINT.md)


## OCR pilot follow-up (2026-12-16)

Two additional MP4s failed native OCR (`unsupportedVideo`) and raw OCR (`unknownError`). Other stage artifacts validated; categories remained Unknown. See [detailed pilot output](docs/PILOT_VALIDATION.md). Real-video OCR acceptance remains open.
