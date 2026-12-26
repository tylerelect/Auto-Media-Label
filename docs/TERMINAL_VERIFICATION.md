# Media Label v5 manual verification

Run commands from the repository root:

```sh
cd "$HOME/dev/code_git/Auto-Media-Label"
```

## Build and inspect

```sh
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets
bash scripts/build-prod.sh
codesign --verify --deep --strict --verbose=2 'target/prod/Media Label.app'
open 'target/prod/Media Label.app'
```

The production build can fall back to the configured Whisper CLI when the local source revision does not match the worker build script. Check build output for that message.

## Rust unit and integration suite

```sh
cargo test --locked --all-targets
```

Focused commands, if needed:

```sh
cargo test --locked whisper_settings::
cargo test --locked transcript_verification::
cargo test --locked transcript_format::
cargo test --locked queue::
cargo test --locked stage_plan::
cargo test --locked storage_plan::
cargo test --locked storage_pool::
cargo test --locked storage_observation::
cargo test --locked journal::
cargo test --locked content_index_tracks_video_tags_visuals_and_deleted_media
cargo test --locked ui_tests::
cargo test --locked ui::commands::
cargo test --locked player::
cargo test --locked search_preferences::
cargo test --locked transcript_verification::tests::selection_preserves_boundary_cues_and_replaces_only_complete_cues
cargo test --locked ui_tests::batch_progress_weights_known_durations_and_never_rewinds
```

## Python checks

```sh
python3 tests/score_media_form.py
python3 tests/score_vision.py
python3 tests/test_score_transcripts.py
python3 tests/storage_budget_primitives.py
python3 tests/edge_cases.py
python3 tests/external_smoke.py
```

Some scripts require FFmpeg, FFprobe or Python packages. External smoke creates disposable files in the system temporary directory.

## Compare transcription profiles

Use a human reference and outputs from the same audio:

```sh
python3 scripts/score-transcripts.py reference.srt \
  --candidate baseline=baseline.srt --candidate alternate=alternate.srt
```

Optional `--quiet-ranges quiet.json` takes an array of millisecond pairs.
Optional `--metrics baseline=baseline-metrics.json` attaches measured runtime,
memory, thermal and fallback data. SRT timing metrics use cue boundaries and
are approximate. Reference text must come from listening, not model output.

## Native checks

List ignored tests first:

```sh
cargo test --locked -- --ignored --list
export ORGANIZER_NATIVE_HELPER="$PWD/target/prod/Media Label.app/Contents/Resources/native/diagnostics"
"$ORGANIZER_NATIVE_HELPER" metal
"$ORGANIZER_NATIVE_HELPER" thermal
"$ORGANIZER_NATIVE_HELPER" ocr-smoke
```

The OCR smoke may report a native Vision error. Capture the full error. Select individual ignored tests after supplying their required environment variables. See source comments in `src/integration_tests.rs` and `src/ocr.rs`. Real media, models, credentials and disposable disks require explicit local setup.

## Interactive checklist

- Switch Library between List and Gallery. Load page thumbnails, change column visibility and widths, sort by date and size, save configuration and reopen.
- Press Play on a small approved video. Check native controls, panel resizing, closing, reopening at the last position and timestamp seeking. Remote playback can cache the entire original; check available space first.
- Save a search, mark a result as favorite, filter favorites and reopen a recent search. Check state after restarting with the same output root.
- Open a video timeline, add a bookmark with a timestamp and note, then search Annotations for the note and seek to it.
- In Classification review, verify a saved transcript or retry a short range. Compare alternatives, accept one, edit subtitles and save a new version. Confirm previous files remain intact and classification requires refresh.
- Enable Enhanced audio candidates for a short approved clip. Compare original and enhanced WAV, inspect retry provenance and forecast. Disable the option afterward if unwanted.

- Open the app from Finder. Check native menus, Cmd+K, settings search, light/dark appearance and keyboard focus.
- Select a library title and Info. Confirm the right inspector opens without shifting the list. Check size filters, source paths, playback, default player and 10 second preview.
- Open all six Whisper categories. Check help, preset differences, validation, Apply and Cancel. Apply a change and check that storage readiness remains valid while Whisper is checked again.
- On approved synthetic media, select a stage and inspect Run blockers. Check per recording regeneration, saved WAV reuse, pause, cancel current, cancel batch, and retry after restart.
- Review transcript versions, raw text, verification ranges and timestamps. Compare punctuation styles. Review classifications and search speech, tags, visuals and OCR.
- Register a disposable local folder or Finder mounted test share for overflow. Check identity, available space, routing and recovery. Use disposable storage for interruption tests.
- Check diagnostics individually. Record native OCR errors, actual model behavior, thermal transitions, storage measurements and any UI failures.

Full library processing requires separate authorization. Keep original media and existing outputs intact. Independent classifier accuracy requires held out human labels.

## Report

Record commands, pass/fail/ignored counts, build warnings, hardware and exact errors. Visual, physical storage, thermal and model acceptance remain pending until performed.
# Whisper token evidence: manual acceptance

After building, select one approved recording and run Transcribe. Inspect the new transcript version for `raw.json` when `--output-json-full` is supported. Open verification details and check that low probability ranges remain available for review. Check a backend without full JSON reports confidence unavailable. Use a supported pinned whisper.cpp checkout to build and verify the persistent worker separately.

Focused checks to run yourself:

```sh
cargo test --locked transcript_verification::tests::token_evidence_distinguishes_missing_and_low_probability
bash scripts/build-whisper-worker.sh
```

## Default player launch on macOS

Use a fresh generated clip. This opens the default MP4 application and retains a verified copy in the playback cache. Check the visible window and playback manually. The automated check verifies LaunchServices acceptance, no extra server requests and unchanged source cache contents.

```sh
fixture_dir=$(mktemp -d)
python3 tests/ocr_fixture.py "$fixture_dir" --mixed-only &&
ORGANIZER_PLAYER_FIXTURE="$fixture_dir/dimensions-0.mp4" cargo test --locked real_default_player_cached_mp4 -- --ignored
```

## Add media while processing

Run `cargo test --locked waiting_selection`. With a small approved batch running, filter the library, select other files and click **Add to queue**. Add another selection with different stages. Check **Queue & logs** for counts and stage names. Move batches, remove a waiting entry and try **Hold after batch**. Choose **Start next** when idle and verify the saved selection. Check automatic handoff on a clean completion and a hold on cancellation. Reopen with pending work and verify explicit restart. If a launch was interrupted, check Retry / resume for a published plan before trying the waiting entry again.
