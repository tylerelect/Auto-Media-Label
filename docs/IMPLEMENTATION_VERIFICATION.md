# v5 implementation and acceptance

## Current build: 2026-12-21

`bash scripts/build-prod.sh` completed after the UI and native preview changes. Bundle: `target/prod/Media Label.app`. Build reported `Unsupported whisper.cpp CLI source revision` and used the configured CLI without the persistent worker. No tests or live media jobs were run for this pass. The installed application was not replaced.

## Changes in this pass

| Requirement | Source | Status |
| --- | --- | --- |
| Verify a saved transcript or retry a range | `src/pipeline.rs`, `src/main.rs` | Implemented; reuses validated WAV, publishes a new transcript version. Backend offset support required. |
| Compare and accept decoded alternatives | `src/review.rs`, `src/transcript_verification.rs`, `src/main.rs` | Implemented; preserves boundary cues and originals. Review remains required. |
| Edit subtitles | `src/review.rs`, `src/main.rs` | Implemented for SRT up to 2 MiB. Validates timestamps and publishes a separate version. |
| Duration aware progress | `src/main.rs` | Uses known durations for weighting and estimated ETA. Falls back to file counts without ETA when durations are missing. |
| Library gallery and columns | `src/main.rs`, `src/player.rs`, `src/config.rs` | Page thumbnails load on request through the read-only range bridge. List columns and widths are configurable. Save configuration to retain layout. |
| Saved searches and favorites | `src/search_preferences.rs`, `src/main.rs`, `src/index.rs` | Source scoped snapshots under the output root. Recent searches retain 20 entries. Favorites filter media evidence. |
| Timestamp bookmarks and notes | `src/annotations.rs`, `src/index.rs`, `src/main.rs` | Immutable notes bind to source revision and enter the next index refresh. |
| Transcript scoring | `scripts/score-transcripts.py` | Offline comparison with human TXT/SRT references. Reports WER, edit counts, optional quiet recall and approximate timing errors. |
| Enhanced retry audio | `src/pipeline.rs`, `src/storage_plan.rs`, `src/transcript_verification.rs` | Opt-in filtered WAV, sample-count validation, provenance and separate forecast. Original and enhanced listening actions in review. |
| Native preview | `native/preview.swift`, `src/native_preview.rs`, `src/player.rs`, `src/main.rs` | Bundled AVKit view, resizable panel, timestamp seek and session position recall. Remote originals may be cached after Play. Interactive acceptance pending. |

New transcript versions change artifact identity. Refresh classification and the search index after accepting or editing. Original audio, raw recognition and previous versions remain intact.

## Acceptance still open

- Run [terminal verification](TERMINAL_VERIFICATION.md), including new unit tests. Check interactive transcript editing, range retries, cancellation, stale classification and index refresh.
- Verify native preview placement, resizing, audio, seeking, resource release and remote caching. The 10 second preview still uses FFplay.
- Verify saved searches, favorites, history, timestamp annotations, gallery thumbnails and column preferences. Full Search & Explore acceptance remains open.
- Verify real cold Vision OCR, independent labeled classification accuracy, physical storage rollover and thermal transitions.
- Verify installed UI, keyboard navigation, scaling and representative media. No full-library job is authorized by this document.

## Migration and rollback

No configuration migration is required for these changes. New transcript versions are additive. To investigate a bad edit, inspect the previous transcript folder in Transcript versions; preserve all artifacts. Reprocess the transcript and dependent stages if a new current version is needed. Keep a copy of the previous application bundle before installing a new one. Restore that bundle through Finder if needed; keep configuration and output folders intact.

## References

Lucide assets and attribution: `assets/lucide/LICENSE`. Native frameworks and system tools retain their respective licenses. Dependency and model provenance must be checked against the installed versions before distribution. See `Cargo.lock`, [development guide](DEVELOPMENT.md) and [requirements traceability](REQUIREMENTS_TRACEABILITY.md).
# Whisper token evidence continuation

The primary pass requests full JSON when the CLI advertises it. The bundled worker protocol also returns full JSON. `raw.json` preserves available token probabilities and timestamps; the verification report flags tokens below the configurable threshold. Missing probabilities remain unknown. Probabilities do not establish recognition accuracy.

Production build succeeded using the configured CLI fallback. The local Whisper source revision did not match the worker build pin, so the new worker was not compiled or exercised. No tests or media jobs were run. Manually verify both CLI and supported worker paths before accepting this change.


## Layout correction, 2026-12-22

The installed screenshot exposed duplicated navigation and an oversized global processing header. The new render path moves the pipeline and expandable queue to the bottom, removes the legacy tabs and settings icon strip, and collapses the library location and maintenance controls. The command ribbon has an active underline and larger icons, with centralized typography and spacing. The full standard Rust suite passed (151 passed, 24 ignored). Native screenshot acceptance, complete command parity, integrated search presentation, and v5 physical/hardware checks remain open.

## Installed build 0.4.4 on 2026-12-22

The active configuration matched the 50-field export before and after installation. The two output paths matched their saved device and inode values. No processing batch ran.

These commands exited 0 on macOS. The restricted shell initially blocked loopback tests (17 Rust failures and Python edge_cases bind failure). Both passed when permitted to use local servers.

```sh
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --all-targets
cargo test --locked --workspace --all-targets --quiet
for f in score_media_form score_vision test_score_transcripts storage_budget_primitives edge_cases external_smoke; do python3 tests/$f.py; done
export ORGANIZER_NATIVE_HELPER="/Applications/Media Label.app/Contents/Resources/native/diagnostics"
export ORGANIZER_OCR_FIXTURES=/private/tmp/media-ocr-check.4oqXMx
export ORGANIZER_PLAYER_FIXTURE="$ORGANIZER_OCR_FIXTURES/dimensions-0.mp4"
unset OMLX_API_KEY OMLX_MODEL_ID OMLX_BASE_URL
cargo test --locked -- --ignored --test-threads=1 real_omlx_blank_frame real_synthetic_ocr real_video_ocr_variable real_native_transcription real_read_only_player real_media_audio_cache real_media_storage_probe real_still_screenshot real_vision_analyzes
cargo test --locked real_default_player_cached_mp4 -- --ignored
bash scripts/build-prod.sh
codesign --verify --deep --strict --verbose=2 "/Applications/Media Label.app"
diff -qr "target/prod/Media Label.app" "/Applications/Media Label.app"
"$ORGANIZER_NATIVE_HELPER" ocr-smoke
```

Standard Rust tests passed 154, failed 0, skipped 25. Ten opt-in checks passed separately using synthetic media before rebuild. LaunchServices accepted the cached MP4. Visible playback and installed UI interaction remain unverified. Clippy reported 50 binary and 61 test warnings with 48 overlapping. Whisper CLI inference passed. The build skipped the persistent worker because its source revision was unsupported. Physical storage interruption, thermal transitions and independent classification accuracy remain open.

Installed executable SHA-256 was `9316004c08b374897a02b4de8dedb4ee696d190ab798479ba0eefccdbcb0f005`. For rollback, quit the app, move the current bundle aside and restore `target/installed-backups/verified.GW4gWP/Media Label.app` to Applications. Verify the signature again.

## Waiting batches — 2026-12-25

The Rust queue regression uses a temporary configuration and synthetic media. It covers active and waiting duplicates, exact selection, reopening the waiting file, changed settings and revisions, failure hold, journal handoff and stale edits. The standard suite passed 155 tests with 25 ignored. Formatting and locked all-target checks passed. Installed visual interaction, interrupted launch recovery and live multi-volume handoff still need manual acceptance.
