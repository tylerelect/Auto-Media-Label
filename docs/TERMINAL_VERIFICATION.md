# Terminal verification

Run from the checkout:

```sh
cd "$HOME/dev/code_git/Auto-Media-Label"
```

## Unit suite

```sh
cargo test --locked --all-targets
python3 tests/score_media_form.py
```

## Focused checks

```sh
cargo test --locked size_range_includes_both_boundaries_and_excludes_unknown
cargo test --locked library_shows_locations_selects_filename_and_reports_saved_stages
cargo test --locked retry_discovery_error_can_be_opened_without_starting_a_job
cargo test --locked retry_action_is_visible_on_processing_screen_and_dispatches_resume
cargo test --locked storage_pool::
cargo test --locked storage_plan::
cargo test --locked thermal::
```

## Build checks

```sh
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets
bash scripts/build-prod.sh
codesign --verify --deep --strict --verbose=2 'target/prod/Media Label.app'
```

Build does not install the app. Some tests need local subprocess and loopback access. Report any failures with the test name and error. Do not run all ignored tests: some require private media, models, credentials or disposable mounted disks. Physical storage, cold Vision, thermal and independent accuracy acceptance require separate scoped checks. See [Remaining work](REMAINING_WORK.md).
