# Project instructions

<!-- current-pilot-status -->
> **Current status (2026-12-19):** Two previously failing MP4s now have validated one-second OCR artifacts after the native container-type fix and a warmed Vision runtime. Cold Vision compiler reliability, physical storage/thermal transitions, independent classifier accuracy, and installed redesign acceptance remain open. Earlier dated results describe their original test scope. [Pilot output](docs/PILOT_VALIDATION.md) · [Next work](docs/DEVELOPMENT_CHECKPOINT.md).


Apply [rust-clean-ui](docs/rust-clean-ui.md) to all desktop UI changes and reviews. Read the skill before editing UI. Preserve the six Whisper settings categories, their explanations, validation, and the repository's file protection and read-only rules.

## Session startup and resume

At the start of a session, read the [development checkpoint](docs/DEVELOPMENT_CHECKPOINT.md) as the current work queue. Consult the [feature checklist](docs/FEATURE_CHECKLIST.md) and [requirements traceability](docs/REQUIREMENTS_TRACEABILITY.md) for the feature and evidence map, and [future development](docs/FUTURE_DEVELOPMENT.md) and [priority handoff](docs/PRIORITY_HANDOFF.md) for background and specifications. Check the working tree and relevant source before acting; preserve existing changes. Historical status is not proof of current behavior.

When asked “what’s to do” or to resume, summarize open work in priority order, with the next actionable step, blockers and evidence. Distinguish implemented source, verified behavior and remaining acceptance. Do not infer release readiness from a passing pilot or run full-library jobs without authorization.

## Task routing

For UI redesign or related implementation, read the [UI redesign handoff](docs/UI_REDESIGN_HANDOFF.md) for current priorities, missing features and acceptance gates.

- **What’s to do / status:** Read the checkpoint queue and relevant matrix rows. Answer with priority, feature, source path, next step and blocker. Do not change files.
- **Implement / fix:** Find the feature in the checklist source map. Read its specification and existing source, preserve user changes, implement the smallest compatible fix, and update the checkpoint and evidence. Do not stop at a plan.
- **Test / verify:** Run the requested checks, report commands, counts and limitations. For classifier checks, report categories and tags separately; keep reference labels out of inference prompts.
- **Build / install:** Follow the development guide. Install or replace an app only when authorized; preserve existing settings and data.
- **Documentation:** Update the relevant feature map, checkpoint and evidence. Keep dated results attached to the revision and scope they tested.

Feature specifications: [storage](docs/STORAGE_PLANNING.md), [thermal](docs/THERMAL_PROTECTION.md), [video/image OCR and tagging](docs/VIDEO_IMAGE_OCR_AND_TAGGING.md), [OCR completion](docs/OCR_COMPLETION.md), and [pilot classification evidence](docs/PILOT_VALIDATION.md). For UI work read [rust-clean-ui](docs/rust-clean-ui.md); retain all six Whisper settings categories, explanations and validation. Keep sources and PhotoPrism read-only, preserve immutable outputs, and follow file protection rules.
