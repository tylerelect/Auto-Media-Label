<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](PILOT_VALIDATION.md) · [Next work](DEVELOPMENT_CHECKPOINT.md).

---
name: rust-clean-ui
description: Build, audit, or refactor Rust egui/eframe desktop interfaces for concise, functional, macOS-oriented design. Remove redundant AI-generated UI copy and decoration while preserving behavior, accessibility, safety, and necessary help.
---

# Rust clean UI

Apply to every UI implementation or review. Read the project's existing architecture and FEATURE_DEVELOPMENT.md first if present. Preserve working features and user settings. Treat product safety and correctness as higher priority than visual polish.

## 1. Stringless by default, not literally text-free

Every visible string must identify a control, convey data or state, explain a necessary decision, or resolve a problem. Remove strings that merely narrate what the surrounding interface already shows. Do not add marketing copy, section introductions, motivational messages, decorative slogans, feature descriptions, development commentary, or AI disclaimers to normal UI chrome.

| Avoid | Use |
|---|---|
| Manage and organize your media library with ease | Library |
| Configure advanced transcription settings for optimal results | Transcription settings |
| Start your audio extraction journey | Extract audio |
| Your processing pipeline is ready to go | Ready |
| No media files have been discovered yet. Scan your library to get started. | No videos found; Scan |
| Successfully completed processing the selected files | 12 completed |
| An unexpected error has occurred | WebDAV: 401 Unauthorized; Check credentials |

Use sentence case, direct verbs, consistent terminology, and actual values. Do not repeat a label in a subtitle, button, badge and tooltip. Do not show implementation notes such as SQLite, Rust architecture, prototype milestones, or internal identifiers unless useful in diagnostics. Never hide essential warnings, accessible names, validation messages or required explanations to satisfy brevity.

The approved Whisper settings are an exception to removing explanatory help: retain concise plain-English explanations for every parameter, preferably in accessible inline help, tooltips or a selected-setting inspector. Show supported range, default, CLI flag and compatibility when relevant. Keep the six existing configuration categories and preserve defaults.

## 2. Desktop layout

Use a stable sidebar, main workspace, toolbar and optional details inspector where needed. Prefer tables for media and jobs; aligned forms for settings; split panes for transcripts and metadata. Use standard menus, tabs, scroll areas, selection, keyboard shortcuts and context menus. Do not turn every section into a rounded card. No landing-page hero, decorative KPI wall, oversized title, ornamental icon tiles, gratuitous gradients, glows, glass effects, emoji icons or animation. Use one restrained accent and system-aware light/dark colors. Reserve status colors for actual states; pair them with text or an accessible equivalent.

Use consistent spacing tokens (e.g. 4, 8, 12, 16, 24 logical points), a small type hierarchy, aligned numeric columns, and modest corner radii. Adapt to the existing design system rather than introducing a new palette. Support resizing, high DPI, long paths, long labels, keyboard focus and adequate contrast. Do not truncate errors without a way to inspect or copy the full text.

## 3. Rust / egui implementation

- Inspect Cargo.toml and the installed egui/eframe version before selecting APIs. Do not introduce a web frontend or migrate frameworks merely for styling.
- Centralize theme and spacing in one module; reuse only meaningful components. Avoid duplicate styling and scattered constants. Use stable widget IDs keyed by file/job identity, not changing list indices.
- Use appropriate native-like primitives: SidePanel, TopBottomPanel, CentralPanel, Grid, ScrollArea, TextEdit, ComboBox; consider egui_extras TableBuilder for large tables if compatible. Virtualize very large lists and avoid expensive per-frame processing.
- Keep UI state separate from processing and service state. Do not block frame updates with network calls, file hashing, subprocess waits or inference. Deliver progress through channels/shared snapshots and request repaint when needed. Avoid unnecessary continuous repainting.
- Derive all visible counts, progress, status and enablement from actual state. No fake progress, fabricated ETA, dead buttons, placeholder actions or successful states before validation.
- Enable keyboard navigation; use descriptive accessible widget labels and tooltips for ambiguous icons. Do not rely on hover alone for essential information. Keep errors and controls reachable at minimum supported window size.
- Prefer clear Rust types, enums for job state, and shared formatting helpers. Do not create abstractions for trivial one-off widgets. Keep errors actionable; redact credentials and secrets.

## 4. Auto-Media-Label specific screens

Library: searchable table with filename, source folder, category, tags, audio/transcript/classification status and last processed time. Selected-file inspector shows evidence, outputs and available actions. No hash IDs as primary display labels.

Processing: one row per file, actual stage, progress, elapsed time, speed/ETA when measurable, and error detail. Show aggregate counts once. Cancel/retry actions must reflect actual capability. No delete action.

Classification: show primary category separately from secondary tags, detected instruments, background events and apparent emotional tone. Keep raw sound detections and confidence evidence in an expandable details area. Do not promote a peak confidence score into a final label or imply it measures audio volume. Unknown is valid.

Transcripts: show original and annotated versions, timestamps, search and copy. Preserve existing files. Keep music markers tied to sustained events, not fabricated speech.

Settings: retain Model Selection; Performance & Hardware; Transcription Accuracy; Speech & Audio Detection; Text & Timestamp Formatting; Decoding & Context. Group related controls, align fields, expose reset/default values and compatibility errors. Do not remove any existing options without approval.

Diagnostics: show dependency, version, status and relevant remediation. Detailed logs behind an inspect/copy action. Distinguish unchecked, failed, skipped and verified.

PhotoPrism: read-only preview by default. Show match identity, existing labels, proposed labels and verification status. Never imply labels have synchronized until confirmed. Preserve existing labels and all file safety requirements.

## 5. Audit before finishing

1. Inspect existing screens and collect user-facing string call sites, including dynamically formatted strings. Judge their purpose in context; do not blindly delete strings or alter logs, transcripts, source filenames, localization keys or accessibility labels.
2. Remove redundant copy and decoration; maintain meaningful labels, help, validation and empty states. Consolidate repeated styling and fix inconsistent alignment.
3. Verify all controls, navigation, selection, keyboard access, loading/empty/error states, long names, dark/light appearance, resized windows and high DPI. Test representative media libraries, not just mock data.
4. Run cargo fmt --check, cargo check, cargo clippy and cargo test where available. Render and inspect actual screens when possible; report untested states honestly. Do not claim visual verification from source review alone.
5. Report changed files, meaningful UX changes, preserved functionality and blockers. Do not add audit reports or development notes to application UI.

## References

This is an original Rust/egui-specific skill, not a claim of a community standard. General references: https://github.com/claudiusararu/unslop-ui-skill ; https://github.com/andrasp/unslop-ui ; https://developer.apple.com/design/human-interface-guidelines/ ; https://docs.rs/egui/ .

Developer navigation: [Session instructions](../AGENTS.md) · [Current work queue](DEVELOPMENT_CHECKPOINT.md)
