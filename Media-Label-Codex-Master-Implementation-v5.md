# Media Label — master implementation specification

**Target:** Auto-Media-Label, Rust/egui, native macOS arm64. **Revision:** 2026-12-21, v5 (Codex status baseline and acceptance gates; temporary root implementation brief). This is an implementation assignment, not merely a design exercise. Preserve existing functionality, data and configuration. Latest decisions here supersede conflicting earlier handoffs; repository safety instructions remain binding. This file is a temporary repository-root implementation brief: keep it until completion, then remove it as specified in Section 14.

## 1. Codex execution and delegation

User intends to run GPT-6 Luna in Codex. Enable **Ponytail Full Mode** and **Caveman** before implementation; inspect their installed instructions and follow them. Do not assume invocation syntax or claim activation without verification. If unavailable, report the blocker and continue safely where possible. Use the official Lucide SVG library/site and existing bundled assets; no Lucide MCP is required or assumed. Keep status reports concise; code, tests and user-facing help must remain complete and readable.

**Mandatory immediate delegation (applies to every task, follow-up, bug fix, investigation, test and resumed session):** The first actions are to identify the repository root, read binding AGENTS.md/skill instructions and check working-tree status, then immediately launch three parallel subagents using the actual Codex agent mechanism. Do this BEFORE a full repository audit, implementation planning, source edits, or sequential investigations. Do not merely suggest delegation or simulate agents in prose. Initial assignments include their own read-only source discovery; launch all three in one parallel wave. For a small follow-up, still immediately delegate substantive work to at least one subagent; distribute independent reproduction, implementation and verification tasks across the three-agent pool when useful. Reuse live agents or spawn replacements if they have finished. Every substantive task must have a named delegated owner, including source discovery, implementation, tests, documentation, packaging checks and review. Primary agent coordinates and integrates; it may perform shared-file merges, conflicts, final verification and authorized cleanup. Do not let agents edit shared files concurrently. Each agent reads its applicable AGENTS.md and enabled skills before edits.

For this full brief use the following three parallel workstreams; exact path-level work orders are in Section 2A:

| Agent | Ownership and deliverables |
|---|---|
| 1 — Native UI | Ribbon, native menus, typography, icon registry, settings shell, library/inspector/review/playback layouts, command registry presentation, screenshots and UI parity mapping. |
| 2 — Whisper and native engines | Settings schema/help metadata, defaults/migration, CLI and native worker compatibility, decoder capability validation, targeted transcript recovery, OCR diagnostics, Qwen/SoundAnalysis and thermal readiness. |
| 3 — Processing and discovery | Queue controls, cancellation safety, event/logging model, artifact versioning, storage/PhotoPrism, search/indexing, recovery and integration tests. |

Primary agent owns interface contracts, shared-file merges (especially main.rs/config.rs), dependency decisions, feature-parity audit, final end-to-end tests and production packaging. Agents must inspect existing implementation before replacing it; avoid concurrent edits to the same file. Use isolated worktrees if supported; no destructive resets, unapproved commits or secret exposure. Ask agents for evidence, changed files, tests and blockers; integrate rather than merely concatenate changes. If subagents are unavailable or disabled, report the actual limitation immediately and request authorization before falling back to sequential implementation. Do not silently proceed without delegation.

## 2. Source audit and references

Read existing repository docs, especially AGENTS.md, docs/UI_REDESIGN_HANDOFF.md, docs/FEATURE_CHECKLIST.md, docs/REQUIREMENTS_TRACEABILITY.md, docs/THERMAL_PROTECTION.md, docs/STORAGE_PLANNING.md, and previous handoffs `media-label-wordcraft-ribbon-codex.md`, `whisper-settings-help-codex(1).md`, `ocr-diagnostics-and-stage-readiness-codex.md` if available. The supplied archive contains src/ribbon.rs, main.rs, config.rs, player.rs, library.rs, index.rs, queue.rs, stage_plan.rs, pipeline.rs, process.rs, whisper_worker.rs, native/whisper-worker.cpp, native/diagnostics.swift, photoprism.rs, webdav.rs, storage_* modules, classification.rs, vlm.rs, vision.rs, sound.rs, ocr.rs, still_ocr.rs, review.rs and thermal.rs. Existing Lucide assets and license are present. Treat the live checkout as authoritative; this is not a full source audit.

Create docs/ui-reference-audit.md with verified URLs, pinned revisions, source paths, licenses, dependencies and concrete patterns. References to inspect (repository paths previously suggested, not verified here):

- WordCraft: https://getartcraft.com/apps/wordcraft and https://github.com/storytold/wordcraft — primary Office-style egui ribbon architecture, command grouping, overflow, keyboard handling; inspect actual source rather than assume crates/ui-egui exists. Do not copy typography or branding.
- Shared ArtCraft libraries: https://github.com/storytold/craft-libs; PhotoCraft https://github.com/storytold/photocraft (inspector); LightCraft https://github.com/storytold/lightcraft (library); FilmCraft https://github.com/storytold/filmcraft (timeline); SoundCraft https://github.com/storytold/soundcraft (audio); GridCraft https://github.com/storytold/gridcraft (tables). Verify availability and relevance; skip unavailable projects rather than invent APIs.
- Mister Download Manager: https://github.com/anefzaoui/misterdownloadmanager — queue/error UX inspiration only unless license review explicitly permits reuse. Verify all licenses, including assets; retain notices. Do not import incompatible GPL code.
- Lucide https://lucide.dev/icons/ and https://github.com/lucide-icons/lucide; Apple HIG https://developer.apple.com/design/human-interface-guidelines/; AVKit https://developer.apple.com/documentation/avkit; Vision https://developer.apple.com/documentation/vision; SoundAnalysis https://developer.apple.com/documentation/soundanalysis.
- Whisper.cpp https://github.com/ggml-org/whisper.cpp (installed source and CLI help take precedence); PhotoPrism https://docs.photoprism.app/; SQLite FTS5 https://www.sqlite.org/fts5.html; Finder, Lightroom and Final Cut Pro for library/search/inspector interaction patterns.

Audit actual egui/eframe versions, Rust MSRV, forks, dependency compatibility and native packaging. Consider muda for native menus, objc2-app-kit, rfd, egui_extras, egui_tiles, egui_commonmark, objc2-av-kit/av-foundation, tracing/tracing-subscriber/tracing-appender, rusqlite FTS5; reuse existing dependencies where possible. These are candidates, not mandatory additions. No Tauri/web rewrite.


## 2A. Mandatory file-by-file execution map

All paths below are relative to the **Auto-Media-Label Git root** unless explicitly marked external. Existing-file names are taken from the earlier source inventory, not verified against the current checkout. Proposed new paths are exact implementation destinations when a suitable module does not already exist. Do not create parallel competing implementations. If a listed existing path has moved or is absent, locate its real equivalent using the commands below, record the resolved path and symbols, and modify that equivalent. Do not invent APIs, replace files wholesale, or create placeholder modules just to match this list.

### Kickoff: give each agent immediate concrete tasks

Coordinator: read root `AGENTS.md`, `git status --short`, `git rev-parse --show-toplevel`, and applicable skill instructions; launch the three agents immediately. Each agent independently runs a scoped inventory.

```bash
git ls-files Cargo.toml Cargo.lock 'src/**' 'native/**' 'scripts/**' 'tests/**' 'docs/**' 'assets/**'
rg --files -g 'AGENTS.md' -g 'Cargo.toml' -g 'build.rs' -g '*.rs' -g '*.swift' -g '*.cpp' -g '*.toml'
rg -n 'whisper|beam.size|no.speech|reprocess|readiness|stage_plan|OCR|PhotoPrism|AVKit|ffmpeg' src native scripts
```

Resolve actual Cargo workspace members, module imports, feature flags, current commands and call sites. Each agent returns actual file/function names, current behavior, proposed changes and tests. Coordinator records this in `docs/implementation-file-map.md` before approving edits. Each row must show requirement, actual path, actual symbol, owning agent, change, test and status. Existing code wins over guessed names; no path may remain unresolved without a documented blocker.

### Workstream 1 — Native UI, commands, review and help (Agent 1)

| Path | Specific work |
|---|---|
| `src/ribbon.rs` | Refactor ribbon groups and overflow; connect shared command IDs to real handlers; add storage/source, Whisper, vision/OCR, review, playback and diagnostics commands; retain every existing action. |
| `src/main.rs` (shared; coordinator applies interface patch) | Wire native menu events, new settings shell, library/search/inspector layout, compact status and stage detail timer; migrate existing UI without removing actions. Extract bulky panels rather than adding another monolithic branch. |
| `src/ui/mod.rs`, `src/ui/commands.rs` (new if no equivalent) | Central UI module and typed command catalog, labels/icons/shortcuts, enablement and disabled-reason presentation. Use the same actions from menu, ribbon and context menu. |
| `src/ui/native_menu.rs` (new if needed) | App/File/Edit/View/Processing/Search/Window/Help macOS menu installation, native shortcuts and dispatch; gate platform integration correctly. |
| `src/ui/theme.rs`, `src/ui/icons.rs` (new if needed) | SF system-font integration/fallback, Retina scale, light/dark/system themes, semantic status colors, bundled Lucide rendering and cache. |
| `src/ui/settings.rs` (new if needed) | Settings left navigation, controls and contextual help; render engine-help registry from Agent 2; show preset diff, validation/readiness, reset and Apply/Cancel. |
| `src/ui/processing_status.rs` (new if needed) | Compact colored stage icons, completed checks, actual progress, history click details, 10-second return-to-live timer and pin; pause/cancel dialogs and actionable Run blockers. Consume typed events supplied by Agent 3. |
| `src/ui/inspector.rs` (new if needed) | Visible source/output paths, thumbnails/metadata, stage actions, selected-file reprocess, original URL/copy/open/reveal, preview and output links. |
| `src/ui/library_view.rs` (new if needed), `src/library.rs` (Agent 3 owns data layer) | Virtualized library UI with same-view search scopes, filters, sorting, selection, source locations, tags, matches and inspector. Agent 3 provides query contract. |
| `src/review.rs` | Review transcript alternatives, flagged ranges, raw/accepted versions, audio seek, classification, sound, frame and OCR tabs; add verification and targeted retry actions. Agent 2 supplies verification data contract. |
| `src/player.rs` | Default-player launch via nonblocking LaunchServices/open, integrate existing native player, AVKit preview toggle and controls, remote cache launch coordination, preserve 10-second preview. |
| `native/player.swift` (proposed only if native helper does not already exist) | Native AVKit controls, lifecycle, seek and safe helper interface where justified by app architecture; coordinate packaging with primary. |
| Existing Lucide asset directory, resolved using `git ls-files`; proposed fallback `assets/icons/lucide/` | Bundle actually used icons with license; use existing assets/path if present; no MCP or runtime network. |
| `docs/ui-reference-audit.md`, `docs/UI_REDESIGN_HANDOFF.md` | Reference/license audit and final UI implementation notes/screenshots. Document every old control's new location. |

Test UI state/command parity, keyboard shortcuts, timer reset/pin, disabled reasons, integrated preview default, default app opening, real macOS menu and scaled layouts. Use module unit tests or existing integration harness; record native checks that cannot run outside macOS.

### Workstream 2 — Whisper, audio, native inference and diagnostics (Agent 2)

| Path | Specific work |
|---|---|
| `src/config.rs` (shared; coordinator applies agreed schema patch) | Add versioned Whisper verification, formatting, audio and playback options, capability-aware validation, immutable job settings, safe migration preserving existing paths/defaults. Coordinate config types with Agents 1/3. |
| `src/whisper_worker.rs` | Audit actual CLI/worker invocation and flags, expose exact effective args, process errors, progress and decoder limit; support independently decoded ranges, raw JSON/segments and cancellation. Ensure both execution paths agree. |
| `native/whisper-worker.cpp` | Inspect current C++ helper protocol/backend parameter mapping; expose supported capabilities and real metadata including decoder limit when verifiable; enforce valid beam/best-of; preserve model lifetime, native resource cleanup, errors, progress and cancellation. |
| `src/whisper_settings.rs` (new if needed) | Typed field registry for all existing 38 fields, extended verification fields, CLI/worker mapping, presets, help, units/ranges, backend dependencies and validation. |
| `src/transcript_verification.rs` (new if needed) | Implement repeat/gap/timestamp/low-confidence detection, bounded targeted reruns with fresh context, overlapping time-aligned reconciliation, uncertainty and candidate selection; preserve original and all alternatives. Expose deterministic testable functions and backend trait/interface. |
| `src/transcript_format.rs` (new if needed) | Pure Original/Minimal/None punctuation formatting, raw preservation, TXT/SRT consistency, timestamp and contraction tests. |
| `src/audio.rs` (new only if no existing extraction module; otherwise modify actual FFmpeg builder) | Source-native probe and audio variant plan, 16 kHz mono Whisper WAV, optional source-fidelity audio, opt-in enhanced input and accurate metadata. Locate extraction via `rg -n 'pcm_s16le|16000|ffprobe|ffmpeg' src`. Coordinate execution/artifact interface with Agent 3. |
| `src/ocr.rs`, `src/still_ocr.rs`, `native/diagnostics.swift` | Inspect actual Apple Vision helper calls; improve error details/timeouts and readiness smoke, genuine inference fixture and separate still/video OCR; preserve output schema; do not fake pass. |
| `src/vlm.rs`, `src/vision.rs`, `src/classification.rs` | Preserve Qwen/oMLX and semantic classification contracts; actual model availability/inference smoke, meaningful classification help/provenance, existing frame sampling and errors. Qwen must not rewrite ASR words. |
| `src/sound.rs` | Preserve SoundAnalysis labels/thresholds/artifacts; expose time-aligned non-destructive speech evidence for retry hints, environmental sound quality checks. |
| `src/thermal.rs` | Preserve thermal policy, return real telemetry, stage-specific readiness and checkpoint checks to processing. |
| `src/diagnostics.rs` (if absent locate the diagnostics implementation before creating) | Per-capability probes and stable diagnostics identity; backend-aware cache invalidation, exact error detail, asynchronous lightweight checks. Agent 3 owns readiness aggregation and Agent 1 renders. |
| External `~/whisper.cpp/src/whisper.cpp`, `~/whisper.cpp/build/bin/whisper-cli`, `~/whisper.cpp/models/ggml-large-v3.bin` | Inspect and record actual local patch/compiled capability, identity and smoke-test results. Never modify or rebuild this external installation automatically. It is separate from the app Git repository. |
| `docs/WHISPER_SETTINGS.md`, `docs/WHISPER_VERIFICATION.md` (new if no equivalent) | Exact per-field help, preset table, custom decoder patch caveat, safe benchmark method, quiet-speech and repeat-loop recovery, source audio formats. |

Required coverage: 8/16 capability boundaries, parameter mapping and schema migration, real CLI/native inference where available, duplicate one-second loops and two consecutive 30-second suspicious segments, legitimate repetition, quiet gaps, overlap alignment, bounded retries, cancellation, raw-preserving formatting, audio channel/rate/duration, genuine OCR smoke and failure propagation. Do not claim quality gains from synthetic fixtures alone.

### Workstream 3 — Processing, persistence, readiness, storage and discovery (Agent 3)

| Path | Specific work |
|---|---|
| `src/queue.rs` | Accurate job/batch transitions, pause/resume, cancel-current-and-continue, cancel-all after confirmations, restart recovery, no loss of successful stages. |
| `src/stage_plan.rs` | Shared stage dependency/preflight and reprocess rules, valid WAV reuse, only true dependent invalidation, explain precise blockers; independent OCR readiness. UI and job start must use same predicate. |
| `src/pipeline.rs` | Stage orchestration, versioned artifact commits, invoke Agent 2 verification as Transcribe substeps, bounded targeted retries and aggregate progress; retain old outputs and do not rerun unrelated stages. |
| `src/process.rs` | Child lifecycle, real stdout/stderr, nonblocking events, timeouts and bounded graceful cancellation, errors, no leaked tasks; call audio builder and worker with immutable job settings. |
| `src/library.rs` | Inventory/cache/selection stability and source/output locations; consolidated library/content query API and data contracts for Agent 1. |
| `src/index.rs` | Incremental transactional artifact index/FTS when compatible; transcript/tags/sound/visual/OCR scoped search, review-state filters, metadata migrations, version/tombstone handling and rebuild. |
| `src/storage_*.rs` (expand to every actual matching filename in kickoff map) | Verify actual storage planner, cache, forecast, readiness, free-space limits, reservation and cleanup; include audio variants and retry artifacts, no destructive original actions. |
| `src/photoprism.rs`, `src/webdav.rs` | Preserve read-only source integration, distinguish API vs WebDAV, connection and credential protection, caching and remote launch support, per-source health. |
| `src/stage_events.rs` (new if needed) | Typed stage/substage status and progress, actual backend data, immutable job-effective settings and cross-agent event contract. |
| `src/readiness.rs` (new if needed) | Shared Run predicate, storage probe identity/freshness separate from engine settings, scoped invalidation, list all blocker reasons, revalidation jobs and exact diagnostic links. |
| `src/artifacts.rs` (new if needed) | Atomic versioned artifacts, manifest provenance, audio roles, original/raw/accepted transcript/attempt versions, stale flags, path ownership, safe cleanup and recovery. Reuse current artifact module if one exists. |
| `src/job_logging.rs` (new if needed) | Structured persistent logs, redaction, rotation, stage/batch correlation, nonblocking writes, copy/export and filtering support. |
| `docs/STORAGE_PLANNING.md`, `docs/THERMAL_PROTECTION.md` | Update actual storage forecast, pause and thermal behavior without deleting prior documentation. |

Required coverage: selected single-file rerun with existing WAV; stale checks vs genuine missing dependencies; no unrelated OCR blocker; pause/cancel/continue/restart and atomic artifacts; accurate event ordering/progress/log redaction; storage limits and remote failure; index migration/deduplication/version search.

### Coordinator-owned integration and final files

| Path | Specific work |
|---|---|
| `Cargo.toml`, `Cargo.lock`, `build.rs` (if present) | Reconcile agent dependency/build changes once, check existing Rust version and platform gates; no arbitrary upgrades. |
| `src/main.rs`, `src/config.rs`, `src/lib.rs` (if present) | Coordinator is sole final writer for shared registration/wiring/migration changes, merging reviewed agent patches and module declarations. |
| `scripts/build-prod.sh` and existing native build/sign scripts discovered under `scripts/` | Bundle new helpers/assets as needed; preserve signing, executable/dylib links and Info.plist; verify real shipped executable after build. |
| `docs/FEATURE_CHECKLIST.md`, `docs/REQUIREMENTS_TRACEABILITY.md` | Old-to-new command and feature matrix with actual code paths and test status. |
| `docs/implementation-file-map.md`, `docs/IMPLEMENTATION_VERIFICATION.md` | Permanent map and final evidence: actual paths/symbols, agent ownership, tests/commands/results, known issues, migration/rollback and platform-specific checks. |
| `tests/` and colocated `#[cfg(test)]` modules | Assign integration tests to owner workstreams; use existing crate/test layout. If a library API is available, proposed files `tests/whisper_verification.rs`, `tests/processing_readiness.rs`, `tests/artifact_recovery.rs`, `tests/content_search.rs`; adapt to real crate exports, do not add fake or ignored tests to satisfy a filename. |
| Root implementation brief (this file only) | Delete only after Section 14 completion gate; keep all permanent evidence. |

**Execution loop:** agents first submit discovery findings and suggested interfaces; coordinator resolves shared schema/event/command/verification boundaries; agents implement and test disjoint files in parallel; coordinator delegates cross-review and regression testing to agents other than the author when possible; integrate, fix failures using delegated follow-ups, verify actual macOS build and run final acceptance gates. Use `cargo fmt --all -- --check`, `cargo check --workspace`, `cargo test --workspace`, repository-prescribed Clippy/lint/build commands and native runtime checks where applicable. Report exact commands, exits and limitations; do not change unrelated formatting or suppress failures.

**No sequential drift:** maintain the three active workstreams until their queues are empty, reassign idle agents to independent verification, and explicitly spawn/delegate each newly discovered issue before editing it. Agent summaries must contain paths, symbols, diffs, tests, blockers and outstanding work. Do not proceed to final cleanup until delegated implementation and verification are complete.


## 2B. Existing Codex work and outstanding acceptance gates

The user supplied this prior Codex status report. Treat it as reported evidence pending inspection of the current checkout. The report says the latest production app was installed in Applications with matching executable hashes, signature verified and previous app backed up. Reported baseline: Rust 136 passed, 0 failed, 24 ignored, Python 6 passed, cargo check and production build passed, Clippy 22 warnings or 32 including tests. Record actual current results before modifications. Inspect ignored tests and reasons. Avoid reinstalling automatically.

Preserve implemented inspector, prominent retry/resume, file-size filtering, automatic overflow drives, network storage, playback/previews, transcript timestamp seeking, shared search filters, overview charts and still-image classification review. Verify bindings and retain behavior through the ribbon migration. Keep physical and independent evaluation claims open until measured.

| Owner | Paths to resolve from live checkout | Work and acceptance evidence |
|---|---|---|
| Agent 1 | src/main.rs, src/ribbon.rs, src/library.rs, src/review.rs, src/player.rs, existing chart/filter/classification UI modules | Preserve file-size min/max filtering and units, shared filter state and reset, overview charts, still-image review and timestamp seek. Unify classification tag display, editing, selection and persistence across inspector, review and search. Verify installed UI and settings on macOS when available. Add regression tests for filters, tag edits, navigation and retry/resume commands. |
| Agent 2 | src/ocr.rs, src/still_ocr.rs, native/diagnostics.swift, src/classification.rs, src/vlm.rs, src/vision.rs, src/thermal.rs | Diagnose cold-start video/still OCR using fresh helper processes, real fixtures and native error details; test repeated cold starts and bounded fallback. Measure classification independently on labeled examples with per-class errors and provenance. Verify real thermal transitions only on supported hardware, using safe normal workloads and simulated tests for extreme states. Record unavailable hardware checks as pending. |
| Agent 3 | src/storage_*.rs, src/webdav.rs, src/photoprism.rs, src/queue.rs, src/stage_plan.rs, src/pipeline.rs, src/index.rs | Verify automatic SSD/NAS rollover, capacity limits, storage recovery, calibrated forecasts and network reconnection. Exercise disconnected/reconnected sources, full or unavailable destinations, partial writes and restart without losing originals or duplicating artifacts. Test selection, shared filters and index consistency with recovered outputs. Separate simulated from physical verification. |
| Coordinator | Cargo.toml, Cargo.lock, shared src/main.rs and src/config.rs, scripts/build-prod.sh, docs/IMPLEMENTATION_VERIFICATION.md | Assign Clippy warnings by owning module and fix actionable warnings, including tests. Run baseline and final repository lint commands, report remaining warnings honestly. Integrate and build. Verify production bundle/signature on macOS if available. Preserve existing installed app until authorized to deploy. |
| Coordinator with all agents | docs/IMPLEMENTATION_VERIFICATION.md and existing test fixtures | Run a representative processing pilot covering short/long, noisy/quiet speech, music, stills, OCR, storage rollover and network interruption. Record input identities, settings, stage outputs, runtime, resource use, failure/recovery and unresolved quality findings. Use human references for accuracy metrics where available. |

At kickoff delegate all three workstreams immediately as Section 1 specifies. Each owner must return file/symbol changes and test evidence. Update the permanent traceability matrix with status for each reported feature. Where physical devices, labeled references or macOS are unavailable, record exactly what remains and the procedure for verification. Section 14 governs cleanup and any outstanding required gates. Never mark unverified physical checks as passed.

## 3. Non-negotiable feature parity and architecture

Inventory every existing visible and conditional control, setting, menu, shortcut, diagnostic, storage mode, artifact action, job operation and backend feature. Produce a traceability table old location → new location → command/config binding → regression test. Do not remove old UI until replacements are tested. Preserve source/output locations, credentials, model paths/checksums, custom presets, saved results, user annotations, WebDAV behavior, storage safety and native helpers. Never silently skip selected stages or discard prior valid results.

Use shared typed registries for commands, settings/help, icons, stage readiness and backend events. Native menu, ribbon, context menus, shortcuts and command search must dispatch the same command and share enabled state and reasons. Separate draft settings from applied settings and immutable job snapshots. Keep rendering separate from processing; no blocking I/O or inference on UI thread.

## 4. Overall UI and visual language

Native macOS window/menu behavior, Office-style ribbon inspired by WordCraft, Apple typography, Lucide icons. SF Pro Text/Display and SF Mono via legally available system font integration; do not bundle Apple font files. Verify egui font integration; use documented fallback if needed. Suggested logical sizes: heading 22, dialog 18, library/settings/tabs 13, command 12, group caption 11, transcript 15, logs 12. Light/dark/system appearance, semantic colors, macOS accent where feasible, Retina scaling, adjustable UI scale, keyboard focus, contrast and accessible labels. Avoid oversized cards and tiny text.

```text
Native macOS menu bar: Media Label | File | Edit | View | Processing | Search | Window | Help
Window title / quick access / command search
Home | Processing | Whisper | Vision & OCR | Storage | Review | View | Tools
Grouped ribbon commands with labels, separators and overflow
┌───────────────────────────┬──────────────────────────┐
│ Library / Search & Explore│ Resizable inspector      │
│ filters, media list       │ preview, properties,     │
│ selection, sortable cols  │ outputs, review tabs     │
├───────────────────────────┴──────────────────────────┤
│ Compact processing pipeline / batch progress         │
│ Expandable queue details and live logs               │
└──────────────────────────────────────────────────────┘
```

No separate queue workspace. Library remains central; Search & Explore is an integrated search mode of the existing library, reachable from Home/Search and preserving source/output locations, selection and inspector. Ribbon supports large primary icons, stacked secondary commands, split buttons, dropdowns, compact/collapsed mode, active underline, hover/focus/disabled states, responsive overflow. Preserve layout preferences.

### Native Apple menu bar (not a simulated egui menu)

| Menu | Commands (map existing equivalents, add functional missing ones) |
|---|---|
| Media Label | About, Settings (Cmd+,), Services, Hide, Hide Others, Show All, Quit |
| File | Source/output selection, WebDAV, import/export configuration, open media, close window |
| Edit | Undo/redo where supported, cut/copy/paste, select all, find |
| View | Library, inspector, processing/logs, timeline, ribbon/sidebar, preview, appearance, scaling, fullscreen |
| Processing | Run selected/all, individual stages, reprocess, retry, pause/resume, cancel current/batch |
| Search | Search & Explore, saved searches, history, rebuild index |
| Window | Minimize, zoom, bring all to front |
| Help | Search help, Whisper reference, environment guide, shortcuts, diagnostics, blockers, logs |

Native standard menu roles where available. Cmd+K command palette, Cmd+, settings; audit shortcut conflicts and text input behavior. Do not create inert menu items.

### Ribbon command groups

| Tab | Groups |
|---|---|
| Home | Library, source, selection, filters, Search & Explore, playback |
| Processing | Extract WAV, Transcribe, Analyze, Classify, Text/OCR; run selected/all, reprocess, retry, pause/resume/cancel, logs |
| Whisper | Model, hardware, accuracy, VAD, context, presets, improve transcription, settings/reference |
| Vision & OCR | Qwen, frame selection, semantic classification, video/still OCR, SoundAnalysis |
| Storage | Source/output, WebDAV, storage pool/cache, capacity forecast, PhotoPrism |
| Review | Transcript, sounds, classification, tags, frames, OCR, timeline, versions |
| View | Panels, columns, preview, theme, scale, ribbon density |
| Tools | Diagnostics, thermal/GPU, settings, index maintenance, help |

### Icons and compact status

Use bundled Lucide SVGs (or existing licensed assets where appropriate), central icon registry, theme-aware strokes, caching, Retina sizing; no runtime internet. Native menus retain native appearance. Use audio-lines, captions, images, tags, scan-text for stages; circle-check green completed overlay, loader-circle blue active, clock gray pending, circle-pause amber paused, triangle-alert amber warnings, circle-x red failed, ban gray cancelled, skip-forward gray skipped, refresh-cw orange outdated, square red cancelling. Initializing/pausing/cancelling visibly transitional. Never color-only: tooltip, text/accessibility state. Reuse play, pause, square, list-checks, external-link, folder-open, search, list-filter, bookmark, history, settings, sliders-horizontal, cpu, mic, brain, activity, terminal, bug, shield-check, info consistently.

## 5. Settings shell and all pages

Resizable settings window: left category navigation/search, center actual editable controls, right contextual help. Responsive narrow layout moves help below or collapses it. Apply/Cancel, reset app defaults, compare presets, dirty state, validation and keyboard navigation. Do not hide existing advanced settings. Pages: Processing/stages, Whisper (six categories below), Qwen, OCR (video and still), SoundAnalysis, Storage/WebDAV, Thermal & GPU, PhotoPrism, Playback, View, Diagnostics. Preserve additional existing pages discovered by audit.

## 6. Whisper: verified environment and new defaults

Latest user test: updated whisper.cpp **1.9.6-dev**, Apple M3 Max, Metal + Core ML + Accelerate, local large-v3 model. Upstream source still defined `WHISPER_MAX_DECODERS 8`; user locally changed it to 16 and rebuilt. JFK 11-second sample transcribed correctly at beam 12/best-of 8, reported total 6.1545s, zero fallbacks, clean shutdown. This verifies CLI inference only, not long noisy recordings, native worker or app compatibility. Previous beam 12 on limit 8 failed before decoding, followed by Metal cleanup assertion; updated upstream test with limit 8 rejected beam 12 but exited cleanly. Do not claim all crashes fixed.

Revised default policy: earlier proposed beam 12/best-of 8/VAD off/no-speech .85 is NOT a validated production preset. Subsequent car tests revealed severe hallucination loops. Retain beam 12/best-of 8 as compatible experimental high-accuracy candidates, VAD off for primary speech recovery, and implement automatic verification by default. Do not silently promote any experimental thresholds to global factory defaults. Preserve existing explicit settings; use existing stable defaults for unvalidated thresholds until benchmark and user approval. The latest user-selected test preset is specified below. If backend limit is 8, expose incompatibility and offer explicit compatible beam 8; do not silently clamp or assume every install has patched source. Validate actual executable and dynamic libraries AND native worker if used. Discover capability from trusted build metadata or actual supported probe; CLI help range alone does not prove limit. Never automatically patch or rebuild external Whisper installations. Provide explicit remediation and a documented custom-build path. Best-of may also consume decoder slots; validate actual decoding strategy and fallback behavior. Do not add beam and best-of together without verifying backend semantics.

Separate upstream defaults, Media Label factory defaults, user defaults, current draft/applied config, preset and immutable job-effective settings. New installs get app defaults when compatible; existing explicit settings preserved, migration preview and explicit Apply new defaults. Reset preserves paths/checksums/storage/credentials; upstream defaults separate. Record backend version, executable/library identity, model identity, effective args, decoder limit and settings snapshot per job. Mark stale dependents outdated, preserve valid artifacts.

### Complete Whisper field inventory (38 fields; verify against live schema)

Every field must be editable or explicitly read-only with reason, with inline help and full reference. Values below are user-observed/intended settings, not necessarily upstream defaults. CLI flags from tested help where known; verify worker mapping too.

| Category / setting | Intended value | Argument / behavior and help focus |
|---|---|---|
| Model: file | `/Users/tyler/whisper.cpp/models/ggml-large-v3.bin` (existing path) | `--model`; model accuracy, size, speed, compatibility |
| Expected SHA-256 | blank unless configured | App integrity check; preserve configured hash |
| Language | en | `--language`; auto vs explicit language |
| Translate English | off | `--translate`; transcription vs translation |
| Hardware: Require GPU/Metal | on | App requirement; verify actual GPU initialization, no silent CPU fallback |
| Flash attention | on | `--flash-attn` / `--no-flash-attn`; speed/memory and backend support |
| CPU threads | 4 | `--threads`; benchmark 4/6/8/12/16, not automatically max cores |
| Processors | 1 | `--processors`; parallel audio contexts, not queue concurrency; memory/context tradeoffs |
| Accuracy: Beam size | 12 if verified | `--beam-size`; search width, backend limit, latency, diminishing returns |
| Best of | 8 | `--best-of`; candidate sampling, temperature/strategy interactions |
| Temperature | 0 | `--temperature`; deterministic starting strategy vs sampling |
| Temperature increment | .20 | `--temperature-inc`; fallback step |
| Disable fallback | off | `--no-fallback`; retry behavior and quality/time |
| Initial prompt | blank | `--prompt`; vocabulary/context bias and hallucination risk |
| Carry initial prompt | off | `--carry-initial-prompt`; repeated context |
| Speech: VAD | off | `--vad`; optional speech gating, independent of no-speech threshold |
| VAD model file | retain actual full Silero path | `--vad-model`; compatibility/integrity |
| VAD SHA-256 | blank unless configured | App integrity check |
| VAD speech threshold | .35 | `--vad-threshold`; sensitivity vs false positives |
| Min speech duration | 250 ms | `--vad-min-speech-duration-ms`; short utterance retention |
| Min silence duration | 400 ms | `--vad-min-silence-duration-ms`; segment splitting |
| Speech padding | 300 ms | `--vad-speech-pad-ms`; boundary preservation |
| Max speech duration | 0 (app unlimited) | `--vad-max-speech-duration-s`; verify unlimited sentinel translation |
| VAD overlap | .10 s | `--vad-samples-overlap`; boundary continuity/duplicates |
| No-speech threshold | .60 latest test; .70 recovery candidate | `--no-speech-thold` / `-nth` (NOT `-nst`); higher threshold can retain weak speech but may admit hallucinations; logprob interaction |
| Formatting: Max segment characters | 0 | `--max-len`; unlimited vs readable segments |
| Split at words | off | `--split-on-word`; interaction with segment length |
| Word timestamp threshold | .01 | `--word-thold`; timestamp probability, not speech confidence |
| Context: Audio context | 0 | `--audio-ctx`; full context vs speed/accuracy |
| Max text context | 0 latest test; 64/128 comparison | `--max-context`; prior text, continuity/repetition |
| Entropy threshold | 2.0 latest test; 2.4 baseline | `--entropy-thold`; decoder failure/fallback |
| Log probability threshold | -0.8 latest test; -1 baseline | `--logprob-thold`; decoder failure/no-speech interaction |
| Suppress non-speech tokens | on | `--suppress-nst`; token suppression, not VAD |
| Disable context | on in latest test | app mapping to max-context 0; verify precedence |
| Suppress token regex | blank | `--suppress-regex`; regex validation and token effects |
| Inline GBNF grammar | blank | `--grammar`; verify CLI/worker grammar interpretation |
| Grammar start rule | blank | `--grammar-rule`; requires valid grammar |
| Grammar penalty | 100 | `--grammar-penalty`; constraint strength |

Preserve TXT/SRT generation and all existing output variants, argument preview, official CLI reference, custom preset saving and reset behavior. Do not promise diarization; stereo diarization requires suitable stereo audio and model-specific features, current mono WAV is not sufficient. Verify actual numeric ranges; old GUI beam/best-of up to 64 was misleading. CPU thread UI previously 1–256, but validate backend and hardware. Disabled VAD controls retain values and show why ignored.

### Help and presets

One searchable typed help registry covering every field: plain definition, technical behavior, actual CLI/worker mapping, app/upstream default/current value, valid range/units, increase/decrease effects on accuracy/speed/memory, failure modes, interactions, ignored conditions, scenario recommendations. Help icon per field, right pane, Help menu reference, searchable categories. Preserve existing help handoff requirements; this revision authorizes verification and recovery features but defers promotion of unvalidated decoding thresholds to factory defaults.

Presets Fast, Balanced, High accuracy, Speech-heavy journal, Noisy car recording, Upstream, Custom. Show exact diff before applying, retain model/path unless explicitly selected, allow custom names and reset. Define and test actual preset values; do not fabricate benchmarks. Noisy car/high accuracy candidates must be labeled experimental until validated. VAD remains implemented; primary recovery pass uses VAD off; useful for long sparse speech, silence and some hallucinations, risky for quiet/distant speech and noisy vehicles. Never automatically enable based solely on duration. VAD affects Whisper only, not original/WAV, environmental sounds, visuals or OCR. Optional speech-region diagnostic shows included/excluded spans and duration.

### Transcript recovery and evaluation

Improve transcription command: choose problematic recording, preset, whole file or timestamp range (only if backend supports safe range processing). Reuse validated existing WAV; do not redownload or rerun unrelated stages. Preserve old transcript and provenance, compare versions side-by-side, highlight new/removed speech and timestamps, flag repetitions/possible hallucinations and SoundAnalysis speech without transcript as review hints, not certainty. Mark only actual dependent artifacts outdated; offer explicit refresh and reindex. Optional non-destructive normalization/noise reduction as separately versioned input, original/enhanced comparison; do not silently alter WAV. Keep manual transcript edits distinct from AI original.

Benchmark same audio and reference transcript: baseline beam8/best-of5/VAD on/.60; isolate VAD off, then .85, then best-of8, then beam12 (optionally 16). Record WER if human reference available, omissions/insertions, repetitions, time/real-time factor, peak memory, thermal state, fallback counts. No claim that higher beam necessarily improves accuracy. Use music-only regression to detect false speech.

Known fixtures: car recording `Camera Roll/2026/05/20260524_201326000_iOS.MOV`, 493.4s, 1.483GB; old SoundAnalysis 37.5s sustained speech, journal classification, train/rail labels may be road-noise confusion. Prior transcript incomplete; subsequent user-reported tests and SRT excerpts are documented in section 6A. The latest two runs returned identical supplied suffixes; see Section 6A. Music-heavy `2026/07/20260724_233055_343DBDA4.mp4`, 44.35s, 31.7MB, music 31.5s, no sustained speech; old/new transcript hashes identical, annotated music markers only, no proof settings applied. Do not treat either as ground truth without listening/reference.

Verified smoke command (user machine):

```bash
cd ~/whisper.cpp
./build/bin/whisper-cli -m models/ggml-large-v3.bin -f samples/jfk.wav \
  -bs 12 -bo 8 -t 4 -p 1 --no-speech-thold 0.85 \
  --max-context 128 --suppress-nst --flash-attn --print-progress
```

Custom limit was set with `sed -i '' 's/#define WHISPER_MAX_DECODERS 8/#define WHISPER_MAX_DECODERS 16/' src/whisper.cpp` and `cmake --build build --config Release -j 8`. User suppressed compiler warnings via C/CXX `-w`; do not impose blanket suppression on app CI. Preserve existing Metal/Core ML build flags. Document local patch, version and rollback; upstream updates may revert it. Do not execute external changes without authorization.

## 6A. Latest transcription experiments and mandatory verification redesign

### Observed evidence and final test preset

The user prioritizes accurate recognized words and faithful speech preservation over cosmetic punctuation or maximum word count. Invented dialogue is unacceptable; quiet speech must not be silently discarded. No tested configuration has demonstrated both objectives. Do not claim zero hallucinations or complete recovery without human reference audio.

| Test (large-v3, beam 12, best-of 8, VAD off unless noted) | Context | No-speech | Entropy / logprob | User-reported outcome |
|---|---:|---:|---|---|
| Initial high accuracy | 128 | .85 | 2.4 / -1 | Most words nearly accurate, some missed; repeated phrase from about 4:30 to end |
| Context disabled | 0 | .70 | 2.4 / -1 | Slightly worse word accuracy; repeated city/area phrases near 6:51–7:51, genuine Aldi arrival sentence at end |
| Partial context | 64 | .70 | 2.4 / -1 | Most speech recovered, quiet omissions; repeated “I like” from 4:30 to 8:13 |
| Lower entropy | 64 | .70 | 2.0 / -1 | Repeated 45-mile sentence every second from 6:56 to 7:28, then repeated “Okay” until 8:13 |
| Latest user-selected test (two runs) | 0 | .60 | 2.0 / -0.8 | Identical supplied SRT segments 30–37; markedly less repetition than earlier loops; two suspicious 30-second city/area segments at 6:51–7:51; possible word substitutions at 6:29–6:33 and continuing quiet-speech omissions. No audio ground truth supplied. |

Original VAD-on configuration reportedly missed substantial genuine speech. VAD was briefly enabled in settings during experiments, but no separate controlled result was supplied for that change. Do not infer causality from these non-reference comparisons. Lower entropy/logprob thresholds trigger fallback under backend-specific conditions; neither is a direct repetition detector. No-speech interacts with logprob and may omit quiet speech. Higher beam/best-of does not guarantee accuracy. The one-second timestamps are suspicious, not proof of a specific decoder bug.

Latest screenshot argument preview: large-v3, en, threads 4, processors 1 retained, beam 12, best-of 8, temperature 0, increment .2, fallback enabled, max-len 0, audio-ctx 0, max-context 0, entropy 2.0, logprob -0.8, no-speech .60, flash attention on, suppress non-speech tokens on, VAD off, no prompt/regex/grammar. Save as experimental “High Accuracy — Anti-Hallucination”; .70 is an alternative quiet-speech recovery candidate, not the actual latest screenshot value. No further blind threshold tuning as the primary solution.

### Automatic multi-pass verification (required, enabled by default)

Implement within Transcribe, not as a separate mandatory top-level stage. Compact status remains WAV / Transcribe / Analyze / Classify / Text-OCR; active Transcribe detail shows Preparing audio → Primary pass → Verify → Retry affected ranges → Merge/validate → Save. Allow verification independently on existing transcripts. Expose controls in Whisper → Transcript Verification, with contextual help and preset comparison. Default maximum three additional attempts per suspicious range (configurable 1/2/3/5), bounded total work, cancellation and thermal checks between attempts. Never retry indefinitely.

- Primary pass uses full available audio with VAD off for recovery; preserve raw transcript and exact backend metadata. Compare with independent VAD/SoundAnalysis evidence without using either as a destructive gate. Capture token/segment probabilities, no-speech probability, fallback counts and timestamps if backend actually exposes them; distinguish unavailable from zero.
- Detect repeated normalized phrases/ngrams within and across segments, identical consecutive segments, implausible word rates, timestamp anomalies, low-confidence spans, long speech-like gaps and disagreement with independent speech evidence. Make thresholds configurable and test them; legitimate repeated speech, prayers, songs and stutters must not be automatically deleted. Confidence and agreement are evidence, not ground truth.
- Retry only suspicious spans plus boundary padding. Use independently decoded overlapping chunks (initial experiment 10–15 seconds with 2–3 seconds overlap for repeated 30-second segments; compare against 20–30 seconds with 2–5 seconds overlap where speech is cut; tune and document), fresh decoder context, absolute timestamp offsets and deterministic overlap reconciliation. Compare original audio and optional enhanced input; alternate VAD on/off, no-speech .60/.70, context 0/64 and other validated presets as appropriate. For quiet gaps prioritize permissive recovery; for suspected false speech use independent speech evidence and stricter candidates. Do not rerun the entire file by default. Keep retry profiles explicit and logged.
- Compare candidates using time alignment, available acoustic/token evidence, repetition flags and cross-pass agreement. Preserve original and all alternatives; never concatenate duplicate overlap text, blindly majority-vote or silently erase uncertain speech. If evidence is insufficient, mark the range “Needs review” with timestamps and playback, retain alternatives and distinguish suspected hallucination from confirmed correction. Do not mark unresolved severe loops as clean success. Human edits remain separate and authoritative where explicitly accepted.
- Qwen may optionally flag suspicious textual patterns, never invent replacement words, paraphrase or claim acoustic verification from text alone. Any automatic replacement must come from actual audio decoding. Consider a second independent local ASR model only after compatibility, license, resource and accuracy evaluation; no required cloud service.
- Persist verification report, reasons, ranges, attempt settings, input hashes, candidate outputs, selected result, uncertainty and timings. Show counts of flagged/resolved/unresolved spans, clickable timeline, original vs retry comparison and “Retry this range” / “Verify transcript” / “Accept alternative” controls. Index accepted/current transcript with review status; do not silently index rejected hallucination candidates as confirmed speech.

Verification settings: enabled; detect repetition, potential missed speech, low-confidence words and timestamp anomalies; auto retry; preserve alternatives (mandatory safety even if UI hides them); maximum attempts; chunk length/overlap; optional enhanced audio and alternate VAD; manual review policy. Expose real progress and logs for each attempt, not invented percentages. Support short clips, long recordings, no speech, music, noisy vehicles, legitimate repetition and cancellation/restart. Benchmark WER with human reference, substitutions/deletions/insertions separately, quiet-speech recall, false speech duration, runtime, memory and thermal cost. Use the car excerpt patterns as regression fixtures; synthetic tests alone cannot establish actual recognition quality.

### Punctuation style (new formatting control)

Whisper.cpp has no dedicated punctuation-off switch in the tested CLI. Add Whisper → Text & Timestamp Formatting → Punctuation style: Original (preserve), Minimal (conservative removal of excess punctuation), None (remove sentence punctuation). Minimal is a suggested journal preset, not an imposed global default. Preserve raw recognized text, words, apostrophes, numeric decimal points, timestamps and annotation/music markers. Apply derived formatting consistently to TXT/SRT and preview, without inference rerun. Define deterministic rules and tests for abbreviations, contractions, decimals, multilingual punctuation and SRT structure. Do not use suppress-regex or Qwen rewriting to implement this feature. Keep original export available and version formatting independently.

## 6B. Audio extraction fidelity and speech enhancement

User verified existing car WAV via `ffprobe -hide_banner audio.wav`: duration 00:08:13.39, encoder Lavf63.1.102, pcm_s16le, 16000 Hz, mono, s16, 256 kb/s. Original video audio codec/rate/channels/precision remain unknown. The current WAV is appropriate for Whisper but loses high-frequency content above 8 kHz and any original stereo separation. Upsampling this WAV cannot recover lost information. Inspect actual FFmpeg argument builder and probe original media before deciding extraction settings.

Provide two explicitly identified audio variants: source-fidelity decoded audio for playback/analysis and speech preprocessing, retaining source sample rate and channels and suitable PCM precision; Whisper input at 16 kHz mono PCM s16le. Preserve original media unchanged; source-fidelity PCM is not a bit-identical copy of compressed original. Do not force 48 kHz/stereo/24-bit if source does not support them; 48 kHz 24-bit stereo is an example (2304 kb/s), not verified source format. Make persistent high-fidelity WAV storage optional/configurable with capacity forecast; playback may use original directly to avoid unnecessary duplication. Preserve existing WAV artifact compatibility and existing SoundAnalysis input contract until tested. Label which variant each consumer uses. Do not regenerate an existing valid Whisper WAV merely because decoding settings change.

Add Processing/Audio settings for source probe, extraction profile, playback variant, optional normalization, gentle road-noise reduction, channel selection/downmix and speech enhancement. Keep enhancement non-destructive, separately versioned and opt-in or explicit verification candidate; compare against original. Normalize carefully without clipping or amplifying noise; aggressive filtering can remove quiet speech. Test actual FFmpeg filters and availability, preserve duration/time mapping and log exact arguments, input/output probe, clipping/level metrics where available. No automatic claim that enhancement improves recognition. Allow preview/A-B listening and targeted retries from enhanced audio. Include both variants in storage forecast, artifact manifests, inspector and cleanup rules. Test mono/stereo, compressed source, quiet speech, music, missing audio and remote sources.

## 7. Library, inspector and playback

Library: scalable virtualized list/gallery, sortable/resizable columns, column visibility, thumbnails, duration, size, source, date, tags, stage status, multiselect, filters and context menus. Preserve existing inventory, selection, pagination, refresh, source and saved-results checks. Context actions open/play, copy path/URL, reveal, reprocess stage, inspect logs, review and export where supported. Keep selection stable across refresh.

Replace old File properties panel with resizable inspector (suggested 360–420 logical points), persistent header, scrollable collapsible sections, remembered state. Retain every old feature: relative path, full path if available, output location, processing state, size, duration, Play, Preview 10 s, original URL and Copy original URL, saved WAV/transcript/selected frames/OCR/classification statuses. Paths selectable/copyable, no inaccessible truncation. Completed outputs expose Play/Read/Browse/Inspect/View, reveal/copy path, inspect processing, regenerate individual stage. Show pending/running/completed/failed/outdated/skipped/cancelled and counts (e.g. OCR 494/494). Preserve Close and all hidden conditional actions.

Playback: integrated native AVKit preview optional **enabled by default**, Settings → Playback and View toggle. Use AVFoundation/AVKit or existing native helper; audit embedding and lifecycle. Native controls, audio/video, one player, no autoplay on selection by default, remember position, 1× speed, transcript/search timestamp sync enabled. Preserve 10-second preview. Release resources and reclaim layout when disabled. Playback independent of processing readiness. Quick Look/Space where feasible without interfering with text entry.

Always provide prominent **Open in default media player** link. One click immediately invokes LaunchServices or `/usr/bin/open` via nonblocking spawn for local/cached MOV/MP4/other supported media. No hardcoded QuickTime/VLC, no intermediate player chooser, no second click. Default app may be VLC. Remote WebDAV: direct open only when safe/supported; otherwise automatically cache and launch once ready, show transfer progress/cancel/error. Do not expose credentials in URLs or logs. Cannot guarantee immediate uncached remote playback, external autoplay or external timestamp seeking; integrated preview handles exact seek. Preserve existing player and cache functionality until replacement validated.

## 8. Processing stages, queue, pause/cancel and duration-aware UX

Preserve actual stage DAG and all controls (including automatically extract required audio, reprocess completed stages, saved artifact reuse, run selected/all, retry/resume). Primary displayed stages: Extract WAV → Transcribe → Analyze frames → Classify → Text/OCR. Verify actual dependencies/concurrency and distinguish still/video OCR, audio SoundAnalysis, frame analysis and semantic classification substeps. Search indexing is an additional maintenance/post-processing operation, not a mandatory media stage unless existing architecture requires it.

Compact by default: stage icon with small green check overlay for completed, active icon blue spinner, pending muted, other states as defined above. Only active stage detail/progress line; batch progress below. Clicking any stage opens its actual historical detail/logs and effective settings (including model used). During processing, return automatically to live active-stage detail 10 seconds after the last stage click; use a cancellable timer, with explicit Pin and Return to live controls. Do not interrupt active review when no stage is running. Tooltip shows status and elapsed. Completed recording should not show five bulky cards. Reuse compact indicators in library, inspector, queue and search. Expandable bottom queue/logs panel, logs collapsed by default, no separate queue workspace.

Show exact current recording, stage and substage; file count and total media duration; elapsed, estimated remaining time based on measured stage throughput/duration, real-time factor, current file progress and batch progress. Mixed very short and very long recordings: count alone misleading. Use indeterminate progress when backend cannot report real progress; do not fake percentages. Optional scheduling original order (default), shortest/longest, newest/oldest, manual priority; verify dependencies and existing queue behavior.

Pause/Resume: support safe pause at checkpoints; if backend cannot pause midstage, label Pause after current stage/recording accurately, show Pausing until reached. Preserve existing Pause after current videos. Persist queue state across restart; recover unfinished work, distinguish cancelled/failed/paused, retry cancelled explicitly. Do not suspend subprocesses blindly or leave locks/resources stranded.

Cancel confirmation flow: initial Cancel dialog offers Keep processing (default), Cancel current recording and continue next, Cancel entire batch. Current-recording cancellation requires clear confirmation of affected recording and saved-stage preservation. Entire batch requires second confirmation with unfinished count, current item, completed count, and explicit statement completed artifacts preserved. Never treat cancel as delete. Show Cancelling until subprocess/worker shutdown acknowledged, bounded graceful termination then escalation where safe. Atomic artifact writes; partial output never overwrites last valid artifact. Preserve original and successful stages, clean only owned temporary files. Test cancellation at every stage, long/short jobs, restart and race conditions.

## 9. Exact stage logging and diagnostics access

Backend events drive UI and persistent logs from one source of truth. Structured timestamp (milliseconds), level, batch/job/recording ID, stage/substage, backend identity, effective config, redacted exact arguments, stdout/stderr, start/end/elapsed, exit code, warnings/errors, artifact paths/sizes, progress, pause/resume/cancel/retry/reprocess/index/startup/shutdown/diagnostics. Never log credentials, authorization headers or sensitive URL query parameters; exported logs offer privacy redaction. Nonblocking logging, retention/rotation, export, copy, filter by stage/level/search. Persistent regardless of collapsed UI. Correlate application, diagnostic, batch, recording and stage logs; reuse existing log layout if sufficient. Suggested structure `logs/application`, `logs/diagnostics`, `logs/batches/<id>/batch.log`, `batch-summary.json`, `recordings/<id>/processing.log`, `settings.json`, `wav.log`, `transcribe.log`, `analyze.log`, `classify.log`, `ocr.log`, `indexing.log`.

| Stage | Actual progress/detail where supported |
|---|---|
| Extract WAV | FFmpeg input duration, position, sample rate, output bytes |
| Transcribe | model load, GPU/Core ML, effective settings, audio position, segments, fallback, speed |
| Analyze | frame selection/extraction, processed/total frames, model inference |
| Classify | SoundAnalysis windows, Qwen/semantic inference, items processed |
| Text/OCR | Apple Vision revision, frame/image count, recognized text count |
| Index | artifacts/segments indexed, transaction/rebuild progress |

States Pending, Initializing, Running, Pausing, Paused, Completed, Completed with warnings, Failed, Cancelling, Cancelled, Skipped, Outdated. Show primary error separately from secondary cleanup failure. Logs reachable from ribbon, status bar, queue, inspector, output/stage context menu, diagnostics and View.

## 10. Qwen, semantic classification, SoundAnalysis and OCR pages

Qwen: preserve existing local oMLX connection, observed endpoint `http://127.0.0.1:8000/v1`, model `Qwen3.5-4B-MLX-4bit` (verify actual configuration). Connection/model selection, frame analysis, sampling policy, prompts, classification settings, inference smoke test and benchmark. Preserve structured output contracts and prompts; duration-aware sampling only after auditing existing policy. oMLX manages server/model lifecycle; no silent remote fallback. Reachable server is not proof of successful inference.

Semantic classification = determining overall subject/purpose of media using available transcript, visual descriptions, sounds and OCR (e.g. personal car journal). Existing results showed semantic not configured; inspect actual input/schema and enablement. Explain in settings, distinguish from tags and sound classes, show provenance/model, confidence only when available, review state, searchable results. No invented labels or confidence. Explicit opt-in/configuration where necessary.

SoundAnalysis: native Apple environmental sound classification, independent of Whisper/VAD. Observed 303 labels. Prior artifact parameters onset .65, continuation .50, sustained minimum 3s, minimum 2 windows, window 3s, overlap 50%; verify whether these are current defaults or per-artifact values. Preserve all existing controls, event timeline, sustained summaries, thresholds and audio labels. Explain possible false positives (road noise vs train) and distinguish music/speech/noise from actual words. Speech detections may prompt transcript review, not prove missing speech.

OCR: separate video and still-image settings and readiness; native Apple Vision, observed revision 3. Preserve all frame selection, OCR policy, languages, text outputs, timestamps, tagging and still-image worker. Expose accurate/fast, language correction and compute options only if actual APIs/helper support them. Show recognized text and source frame in review/search. Do not confuse OCR with Qwen descriptions.

Recurring failure: strict Vision OCR smoke and synthetic warmup/retry returned `OCR recognition smoke: unknownError`; earlier failure resembled e5rt compiler error. Still OCR also failed. A prior direct helper smoke succeeded, but failure recurred; no permanent fix established. Investigate native helper packaging, NSError domain/code/underlying error, revision, OS, compute device, valid fixture vs synthetic, production path, cache initialization. Bounded supported fallback (e.g. CPU if API permits), same verified behavior for production and diagnostics, log actual backend. No deleting system caches, disabling security, fabricated success or infinite retries.

## 11. Storage, PhotoPrism, thermal and diagnostics

Storage page: preserve local/WebDAV source, output, storage pool, capacity forecast, reservations/limits, cache, temporary paths, credentials, integrity checks and cleanup safeguards. Show source/output readiness, available/reserved/estimated bytes, selected destination, artifact locations, reveal/copy actions. Verify actual selected output rather than stale diagnostic path. Never move/delete originals or valid outputs without explicit authorization. Observed output `/Volumes/Samsung PCIE 500g/MediaLabel_Output`; preserve user config, do not hardcode it.

PhotoPrism: explain self-hosted photo/video library for originals, browsing, metadata, labels, albums and thumbnails. Media Label adds specialized local transcription, audio/visual analysis, OCR and searchable derived artifacts. Observed authenticated read-only WebDAV `/originals/` on port 2342; inspect `src/photoprism.rs` and actual feature before redesign. Distinguish WebDAV file access from PhotoPrism API integration. Preserve all current options, connection test and status; default read-only, no automatic write-back. Potential explicit label/album import or export only if supported and authorized; do not invent existing API features or overwrite metadata.

Thermal & GPU: preserve actual thermal protection and GPU checks. Show M3 Max/Metal, actual thermal state/sample freshness, actual available metrics, unified memory and backend state; never simulate telemetry. Proposed policies automatic/max/reduced, critical thermal safe pause, battery pause off, prevent sleep on; audit existing defaults and preserve explicit settings. Explain hardware constraints, resume hysteresis, power/thermal tradeoffs. GPU passing does not prove Vision or Core ML health.

Diagnostics page: independent stage readiness, per-check status/details/retry, copy/export, timestamp and remediation. Existing checks include macOS arm64, Metal, FFmpeg/FFprobe (observed 9.0.2), optional FFplay, PCM fixture, free space, authenticated read-only WebDAV PROPFIND, Whisper config/model/CLI help, Vision OCR, still OCR, SoundAnalysis labels, oMLX connectivity. Add actual short Whisper inference with effective settings and decoder limit, native worker smoke if used, Qwen inference, OCR real fixture, storage forecast, artifact integrity, index health, playback, queue recovery. Do not confuse configuration checks with inference. Direct helper diagnostic previously used:

```bash
perl -e 'alarm 60; exec @ARGV' "/Applications/Media Label.app/Contents/Resources/native/diagnostics" ocr-smoke
```

Shared readiness predicate for UI and execution preflight; OCR failure must not block unrelated WAV/transcription. Selected unavailable stages block or require explicit changed plan; offer Deselect unavailable stages / Run ready stages only with visible list and confirmation as appropriate. Inline reasons beside disabled Run/Run all, not tooltip alone; list all blockers (selection, dependencies, active job, completed/reprocess, storage, engine), link relevant diagnostics. Preserve actual dependency rules and Run all semantics.

Latest old-app screenshot: one recording selected, Extract WAV and Transcribe checked, Reprocess completed stages checked, valid saved WAV, Run greyed out, “Source/output readiness not verified.” User had just changed Whisper settings. The warning is confirmed; exact invalidation code and additional blockers are not verified. Audit why changing decoder settings appears to invalidate source/output readiness. Separate storage readiness from engine/config validation; invalidate only affected checks, cache valid checks with appropriate identity/freshness, and perform lightweight asynchronous revalidation rather than forcing full diagnostics or scanning 6,388 saved results on every edit. Do not bypass actual storage safety. Display “Why can't I run?” with all actionable blockers, relevant check timestamp, direct retry and progress; if only Transcribe selected with valid WAV, do not require unrelated OCR or original redownload unless actual dependency requires it. Keep unrelated settings editable during scans where safe, using immutable active-job snapshots; explain any disabled controls. Test one selected recording with saved WAV after settings changes, diagnostics in progress, failed OCR, stale storage and genuine missing dependencies.

## 12. Review, Search & Explore and indexing

Review tabs: Transcript, Classification, Sounds, Frames, OCR, Timeline, Versions. Full transcript, timestamps, playback seek, tags/manual edits, annotations/bookmarks, model/config provenance, artifact versions, reveal/export/regenerate. Preserve original AI output when editing; explicit version selection. Show confidence only when supplied, stale/failed status and review-required flags.

Search & Explore is a proper full-content search mode within the existing library, not a separate workspace or just filename search. Search all or Speech, Tags, Sounds, OCR, Visuals; sidebar popular tags, saved searches, favorites, recent history; results list/gallery/timeline and inspector. Search transcript segments, generated/manual tags, environmental audio classes, visual descriptions, OCR, file/processing metadata, user annotations. Combined filters date, phrase, duration, source, model/artifact version, audio/visual/tag AND/OR, confidence when available. Show matched snippet and timestamp, play/seek, complete transcript, source frame, tag edit, bookmark, reveal, reprocess/export. Preserve existing filename/library search as a selectable scope within the same library.

Audit `src/index.rs` and existing DB before adding local SQLite FTS5. Incremental, rebuildable, offline index from existing artifacts; no original download for search. Latest successful artifact per stage default; explicit old-version search. Stable media/revision/artifact IDs, transactional updates, deduplication, deletion/tombstones, schema migration/backup, index health/rebuild/cancel, safe escaping and query parsing. Update after successful artifacts/manual edits; stale dependents marked, no phantom results. Do not require semantic embeddings or external service; semantic/vector search is future optional enhancement. Test large collections and partial/corrupt artifacts.

View preferences: inspector on, integrated preview on, expanded logs off, ribbon expanded, compact rows, duration/tags columns, advanced filters off as proposed defaults; preserve existing user layout, column widths, scaling, appearance and panel visibility. Audit existing preferences before migration.

## 13. Implementation order and acceptance gates

1. Audit live source, previous handoffs, dependencies/licenses, feature parity and baseline tests; record actual behavior and blockers.
2. Agree command/settings/stage/event/artifact interfaces; implement settings registry and backend-aware Whisper defaults/migration/validation.
3. Native menus, visual system, Lucide registry, ribbon and settings help; library and inspector, playback, review.
4. Queue pause/cancel/recovery, compact status and persistent logging; artifact safety and diagnostics, OCR readiness and native inference tests.
5. Storage/PhotoPrism/thermal pages, index migration and Search & Explore; integrate all shared commands and settings.
6. Regression and real macOS validation, screenshot review at narrow/wide widths, light/dark, Retina, keyboard, large library; production build only after tests.

Required tests: verification loops and quiet-gap retries, bounded attempts and overlap reconciliation, unresolved review state, raw transcript preservation, punctuation formatting, audio variant fidelity and storage forecasts, scoped readiness invalidation and disabled Run explanations; all 38 Whisper fields round-trip and map correctly to CLI/worker; help registry coverage; preset diff/reset/path preservation; old config migration; decoder 8 vs 16 capability and invalid values rejected before job; actual inference and TXT/SRT output; one selected recording only, WAV reuse, stage-specific regeneration and version safety; OCR unavailable with transcription ready; cancel current continues next, cancel batch double-confirm, pause/resume/restart, partial outputs safe; exact stage event/log correlation and redaction; native menu/ribbon/context command parity; playback default app launch and remote failure; PhotoPrism read-only; search indexing/version/migration; storage/thermal protections; all existing tests retained. Run repository-prescribed formatting, lint, tests and build checks. Do not report native macOS checks passed if only run on another platform.

User's existing production deployment command (run only after successful tests and authorization, preserve existing installation/config):

```bash
./scripts/build-prod.sh && ditto "target/prod/Media Label.app" "/Applications/Media Label.app" && open "/Applications/Media Label.app"
```

Verify app uses intended updated Whisper CLI and dylibs or rebuilt compatible native worker, not stale bundled library. Verify actual inference inside app, not merely `--help`. Preserve signing/packaging and native helper paths. Record exact build/version and rollback instructions.

Final deliverables: working code, updated docs/help, feature-parity matrix, reference/license audit, migration notes, test evidence, screenshots, changed files, unresolved issues and next actions. Clearly separate verified results from proposed/untested functionality. Do not claim car transcription improvement until compared against actual audio/reference. Do not remove features for aesthetic simplification. Compact by default, detailed on demand, fully logged.


## 14. Required final cleanup — self-delete this implementation brief

This Markdown file is temporary and intended to reside at the Git repository root while Codex implements the project. The user explicitly authorizes deletion of this exact instruction file after successful implementation and verification. This is an agent-driven cleanup action, not a feature of Media Label; do not add runtime self-deletion code or scripts to the application.

- At kickoff, record the actual path of this supplied brief and verify that it is a regular file in the repository root (normally `Media-Label-Codex-Master-Implementation-v5.md`, even if the user renamed it). Do not target any other Markdown file.
- Keep the brief available throughout implementation, agent work, integration, testing and any interrupted or resumed session. Subagents must not delete it. The coordinating primary agent owns the final cleanup.
- Before deletion, confirm all three workstreams are integrated, every required acceptance gate has passed, feature parity is verified, and permanent documentation, migration notes, test results, known limitations and rollback instructions are saved in their appropriate project locations. Preserve the implementation and evidence; do not preserve another temporary copy of this brief inside the repository.
- If required implementation or verification is incomplete, failed, blocked, or deferred, leave this file in place and explain the blocker. Do not delete it merely because the turn is ending or a build succeeded.
- As the last repository cleanup action after successful verification, resolve the repository root and confirm the recorded exact filename again. Remove only that file using a narrowly scoped command, for example from the verified repository root:

  ```bash
  rm -- ./Media-Label-Codex-Master-Implementation-v5.md
  ```

  If the brief was renamed, substitute only its verified actual filename. Do not use globs, recursive removal, git clean, destructive resets, or delete AGENTS.md, other handoffs, project documentation, user data or unrelated files. If tracked by Git, the removal may appear as a working-tree deletion; do not stage, commit, push, or rewrite history without separate authorization.
- Verify the brief no longer exists, inspect final git status, and confirm that only this authorized cleanup and intended implementation changes are present. Report the deletion in the final handoff alongside the verified test results. If deletion fails, explicitly report its status instead of claiming success.

This removes the temporary file from the working tree, not historical Git revisions or the user's saved master copy.
