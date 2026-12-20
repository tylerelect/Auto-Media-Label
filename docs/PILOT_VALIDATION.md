# Local pilot validation — 2026-12-16

<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).


This page records the latest development evidence. See the [development checkpoint](DEVELOPMENT_CHECKPOINT.md) and [requirements matrix](REQUIREMENTS_TRACEABILITY.md) for remaining work.

## Journal classification

**Journal entry** covers firsthand documentation of ordinary experiences. A narrated walkthrough and a stationary diary can both qualify. A greeting, passing reaction, or selfie alone supplies insufficient evidence. Existing call and meeting rules and confirmed short-form status still apply.

Run **Transcribe**, **Analyze selected frames** with a working local Qwen backend, then **Classify**. The model receives up to three selected frames and bounded, timestamped excerpts from the validated transcript near those frames. Vision artifacts record the transcript version, so rerunning transcription can invalidate the vision result. A generic portion of a transcript does not cancel an otherwise supported journal category.

### Verified cases

| Case | Result |
| --- | --- |
| One user-confirmed narrated walkthrough | Journal entry, with no spurious piano tag. |
| Two short casual clips | Unknown. |
| One bowling clip without speech | Unknown. |
| Stationary diary control | Journal entry. Reused selfie frames with a synthetic firsthand reflection. The original brief spoken reaction on those same frames stayed Unknown. |
| Timestamp and category regressions | Passed. Later speech was included, duplicate cues were omitted, and distant cues were skipped. Journal evidence survived a generic earlier transcript chunk. |

The recheck used the actual Qwen inference client and category logic with standalone llama.cpp and saved artifacts. It is a targeted source check on a small set, with one human-confirmed positive. Installed app behavior, configured oMLX inference, and held-out accuracy remain open.

## User reference follow-up

The user later supplied eight clip descriptions and categories. The references include three journals, two short-form topics, and three ordinary or performance clips. In these references, a personal check-in and a short first-person reaction count as journals. Short-form psychology education belongs in the health category.

The revised source uses up to three frames and timestamped speech. A focused journal retry runs on the same local model only when the first pass abstains and there is suitable speech. Instrument tags require agreement with the native vision evidence. Strength tags require corroboration. Repeated native bowling evidence supports Other and suppresses contradictory activity tags on those frames.

For a confirmed short-form source, the local model first receives bounded transcript excerpts distributed across the recording. A recognized topic must cite an exact excerpt. The app uses a frame request when the text pass cannot support a topic. The topic pass does not establish whether a source is short-form.

Local Qwen3.5 4B matched all six non-short-form references using the saved pilot evidence, including all three journals. With the user's short-form status supplied to the test, both topics also matched. The religion clip took 1.575 seconds of measured inference on the text path. The psychology clip used the frame fallback and took 7.448 seconds of measured inference. Both omit server startup. The classifier returned Unknown for both clips when scored without the user's short-form confirmation. These are development results on the clips used to refine the prompts. The installed application and oMLX vision inference remain unverified. Model discovery on the configured oMLX server listed only text models during the recheck.

## File type evidence

The classifier considers an MP4 extension alongside an on-screen creator handle and two distinct captions that agree with speech near the corresponding frame timestamps. The extension alone is insufficient. Configured non-short-form provenance, conflicts, and detected session controls retain priority. The rule reuses existing transcript and selected-frame OCR evidence.

The eight-clip local Qwen retest improved from five to seven category matches without reference labels or manual format hints. Both MP4s received the expected SF categories. The six MOV categories stayed the same, including one journal still labeled Other. The religion clip no longer received the incorrect strength-training tag. These recordings were used to develop the rule and do not measure performance on a separate corpus.

## Fresh stage integration test

Run `cargo test --locked real_pilot_labels_use_fresh_stage_artifacts -- --ignored --nocapture --test-threads=1` with these environment variables set:

- `ORGANIZER_PILOT_INPUT` points to a folder of explicitly approved MOV and MP4 test files.
- `ORGANIZER_NATIVE_HELPER` points to the compiled macOS diagnostics helper.
- `ORGANIZER_PILOT_LLAMA_SERVER`, `ORGANIZER_PILOT_VISION_WEIGHTS` and `ORGANIZER_PILOT_VISION_PROJECTOR` point to the installed llama.cpp runtime, weights and projector.

The test exposes each clip through a read-only loopback WebDAV server and gives the classifier an anonymous filename with the original extension. It runs WAV extraction, transcription, selected-frame analysis, video OCR and classification in fresh temporary roots. It validates all published artifacts and rechecks the original hashes. Each clip has a local summary with stage failures and suggestions. Human labels are compared separately. This test uses the app's default OCR interval, independently of the earlier all-frame experiment.

The fresh eight-clip integration took 421.64 seconds. WAV, Whisper with Silero VAD, Apple Vision selected-frame analysis and SoundAnalysis classification all validated on eight clips. Local Qwen through llama.cpp ran on seven clips. The eighth used the native bowling evidence. Seven categories matched the reference labels, with one journal still classified as Other. One-second video OCR published validated FFmpeg fallback artifacts for two clips and failed for six. AVFoundation reported `unsupportedVideo` for those cached inputs. The fallback reported five Vision recognition errors and one invalid detection. No partial OCR run passed validation. All original hashes matched. The standard suite passed 109 tests with 14 ignored, including this opt-in integration when not explicitly selected. The running oMLX API advertised two text models and no vision model.

The synthetic Whisper CLI versus persistent worker comparison passed, as did Qwen's blank-frame abstention test. The two synthetic native OCR integration tests failed with `Raw video OCR: unknownError`. The same sandbox and a correctly named synthetic MP4 got through AVFoundation setup, then Vision returned `unknownError`. A synthetic still image returned the same recognition error. OCR remains unverified for the full pilot.

## OCR and end-to-end pilot

- Processed eight authorized videos with WAV extraction, Whisper, SoundAnalysis, Apple Vision, and Classify. Source hashes matched.
- Full-frame OCR covered all **11,102 playback frames**. The three extra stored frames were outside the playback timeline because of an edit list in one file. Full-frame OCR used a temporary harness. The app still defaults to one sample per second.
- Default app OCR published validated artifacts for five videos. The production Vision helper completed direct retries for the other three. Those streams are separate from the app artifacts.
- The configured oMLX service listed models but returned HTTP 404 for inference. Local standalone llama.cpp and existing Qwen3.5 4B weights completed review on all eight. The app's initial classifications were Unknown. Reviewed pilot labels are separate from those original artifacts.
- The pilot used about 716 MB including cached videos and temporary runtime files. This does not establish library-wide storage or overnight runtime. No full-library run or production release was approved by this check.

Private filenames, source material, and raw review artifacts are kept outside the repository.

## oMLX vision recheck

After reloading the oMLX model inventory, `/v1/models` reported
`Qwen3.5-4B-MLX-4bit` as `vlm`. A generated image test returned the correct
shapes and colors. The existing classifier then rechecked the eight clips
using saved evidence and the local oMLX backend. Seven clips invoked Qwen;
one used native bowling evidence. Four of eight categories matched the user
references exactly. The two missed journals returned Other; the religion clip
returned SF – health advice. The organ performance returned Unknown with
music and organ tags. This is a development check on the same clips used
for tuning, not held-out accuracy.

The test supplied `OMLX_API_KEY` to the process. Finder launches do not
automatically inherit that variable; authenticated oMLX requires it in the
app's environment. The recheck did not rerun OCR or Whisper.

## Transcript coverage and classification follow-up

The last completed oMLX recheck matched seven of eight primary categories in
20.54 seconds using saved evidence. Both short-form topics, all three journals,
bowling and the organ performance matched. A social introduction was mistaken
for a journal. Requiring a description before the speech category corrected
that example in a separate prompt experiment. The integrated change awaits a
new run. These clips informed development and cannot establish accuracy on
unseen recordings.

The current source keeps complete short transcripts. Longer transcripts go
through local text requests in chronological order. Qwen selects source lines
by index. The final context includes the opening, closing passage, speech near
the selected frames and the retained lines. Each piece of a long cue keeps
its original time range. The vision report records the number of selection
passes. An SRT over 2 MiB produces an explicit speech review error.

This applies to existing Whisper cues. It cannot recover speech missing from
the transcript or captions missed by OCR. Selection can still miss an
important point. Review long recordings for latency and accuracy before a
library run.


## Current classifier recheck — 2026-12-16

A focused Rust harness compiled the current source and exercised the local oMLX client, native sound analysis, evidence fusion and tag generation on the eight approved clips. It reused validated saved frames and transcripts; it did not rerun Whisper or video OCR. Seven clips invoked Qwen; the bowling clip used native evidence. Runtime: 28.61 seconds, excluding compilation.

| Reference group | Correct categories |
| --- | --- |
| Journals | 1/3 |
| Short-form topics | 1/2 |
| Other | 3/3 |
| Total | 5/8 (62.5%) |

Two journals returned Unknown with false strength-training tags. The psychology short returned SF – other. The prior recheck reported 7/8; these runs do not establish the cause of the regression. Investigate model evidence and fusion before changing prompts. These are development clips, not an independent accuracy estimate. Raw clip results stay outside the repository.

## Classifier safeguards — 2026-12-16

Source now requires native corroboration for strength tags and branding plus aligned captions for short-form evidence. Topic phrases can support a fallback. Long transcript selection retains personal passages; a meeting requires evidence of an actual session.

The final development pilot matched 8/8 categories: three journals, two short-form topics and three other videos. No false strength tags appeared. Local oMLX and native SoundAnalysis used saved frames and transcripts; Whisper and OCR were not rerun. These clips are not held out. Independent accuracy remains unverified.

For a subset of a pilot folder, set `ORGANIZER_PILOT_FILES` to comma-separated filenames. Set `ORGANIZER_PILOT_BACKEND=oMLX` to use the local oMLX API. The ignored pilot test writes fresh artifacts to a disposable temporary output directory.

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)

## Two additional clips: user terminal output, 2026-12-16

Command: `ORGANIZER_PILOT_BACKEND=oMLX` with `ORGANIZER_PILOT_FILES=20261128_230828000_iOS.mp4,harder_to_detect.MP4` and native helper at `target/prod/native/diagnostics`. Full run: `real_pilot_labels_use_fresh_stage_artifacts`, 64.29 s. One test failed, 131 filtered out; two OCR stage failures. Temporary output: `/private/var/folders/hr/zw2gz69j4f1g083l39v6x5nc0000gn/T/organizer-integration-8f969fbe-adc7-41d2-865c-d03056e178b9`. oMLX reachable at localhost:8000/v1, model Qwen3.5-4B-MLX-4bit. Discovery did not independently test image inference.

| Clip | WAV / transcript / vision | OCR | Classification |
| --- | --- | --- | --- |
| 20261128_230828000_iOS.mp4 | Validated | Failed | Unknown; media-form:reel, music_present, cow_moo, humming, music, singing_bowl, speech |
| harder_to_detect.MP4 | Validated | Failed | Unknown; media-form:unknown, music_present, music, rapping, singing, speech |

First clip SoundAnalysis: speech 61.5 s (100%), music 25.5 s (41%), cow_moo/humming/singing_bowl 4.5 s each (7%). Reel evidence: format or repeated branding, handle and two captions matching speech. Second: music 9 s (55%), rapping/singing 12 s each (74%), speech 4.5 s (28%); insufficient or conflicting form evidence. Tags are model detections, not ground truth. Category artifact validation does not establish correct labels.

Both native decode attempts returned `Video OCR: unsupportedVideo`; raw fallback returned `Raw video OCR: unknownError` (helper exit 1). No validated OCR result. Investigate native Vision recognition and raw transport on these inputs; do not infer no text. Test failed with `2 stage failures`. Results supplied by user; not independently rerun.


## OCR-only recheck of two additional clips — 2026-12-19

Reproduced `unsupportedVideo` on both approved cached `source.video` files. Correctly named MP4 aliases decoded in AVFoundation. Updated native OCR to pass the original format via the macOS 14+ MIME override; the cache and originals were preserved. `harder_to_detect.MP4` also reproduced a Vision `e5rtError("e5rt_e5_compiler_compile call failed", 11)` after five slots under the strict sandbox. A fresh CPU compute request did not resolve the cold compilation error. A direct read-only diagnostic completed, then the identical read-only sandboxed run completed. The warm runtime is a condition of the measured result; the compiler/cache behavior on a fresh host remains open.

`ORGANIZER_OCR_PILOT_INPUT` pointed to two temporary copies of the previously approved pilot caches. `ORGANIZER_NATIVE_HELPER` pointed to the revised native helper. `cargo test --locked real_approved_mp4_ocr_only -- --ignored --test-threads=1 --nocapture` passed in 12.56 seconds. The mock DAV server supported only read operations; source hashes were verified and both full artifact sets passed `pipeline::validate_saved`.

| Clip | Decoder | Validated slots (1 s interval) | Recognized lines |
| --- | --- | ---: | ---: |
| 20261128_230828000_iOS.mp4 | AVFoundation | 64 | 212 |
| harder_to_detect.MP4 | AVFoundation | 19 | 84 |

Both sets contained recognized text and valid decoded presentation timestamps. This recheck did not run Whisper, Qwen, or classification. It provides no independent accuracy or cold-runtime guarantee. Data and labels from prior pilot runs remain historical evidence.


## Fresh five-stage rerun of the same approved clips — 2026-12-19

`ORGANIZER_PILOT_BACKEND=llama.cpp` with the already installed Qwen3.5-4B weights/projector and a local llama-server, `ORGANIZER_PILOT_FILES=20261128_230828000_iOS.mp4,harder_to_detect.MP4`, and the revised native helper. `cargo test --locked real_pilot_labels_use_fresh_stage_artifacts -- --ignored --test-threads=1 --nocapture` passed in 168.13 s. All ten stage results validated, Qwen completed on both clips, and source checksums matched. Both OCR artifacts used AVFoundation with 64 and 19 one-second slots. The runtime was warmed by the preceding recheck.

| Clip | Predicted category | Generated tags |
| --- | --- | ---: |
| 20261128_230828000_iOS.mp4 | SF – sin/religion | 7 |
| harder_to_detect.MP4 | Unknown | 6 |

These are model outputs. No independent reference category or tag labels were available for either additional clip. Record category and tag accuracy separately once the user provides the held-out corpus.

Measured retained logical bytes from the new pilot output tree (filesystem allocation is reported separately below). Cache bytes include the cache receipt and OCR includes all retained named files; stage directories did not contain screenshot files in this in-memory run. No output-volume scratch peak was instrumented for this direct integration.

| Component | 20261128_230828000_iOS.mp4 logical / allocated bytes | harder_to_detect.MP4 logical / allocated bytes |
| --- | ---: | ---: |
| Cache | 121,089,734 / 121,094,144 | 28,690,455 / 28,696,576 |
| WAV | 1,977,483 / 1,986,560 | 524,320 / 532,480 |
| Speech | 16,490 / 24,576 | 12,719 / 24,576 |
| Selected frames | 4,407,402 / 4,431,872 | 5,283,839 / 5,312,512 |
| OCR | 80,583 / 90,112 | 30,568 / 45,056 |
| Classification | 65,786 / 86,016 | 29,724 / 57,344 |

These two measurements support local storage scenarios for comparable settings. They cannot establish library-wide size/duration distributions, scratch peaks, held-out model accuracy, or actual thermal backend transitions.
