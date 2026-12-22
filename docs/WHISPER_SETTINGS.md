# Whisper settings

The live field inventory is in `src/whisper_settings.rs`. All 38 fields retain the existing settings schema and are mapped to arguments by `Whisper::args`. Defaults are beam 12, best-of 5, four threads, one processor, VAD enabled and no-speech 0.60. Experimental high-accuracy profiles must retain their experimental status. Beam 12 requires a compatible Whisper backend.

The local source examined on 2026-12-21 defines `WHISPER_MAX_DECODERS 16`. The beam strategy allocates the maximum of beam size and best-of, while greedy allocates best-of. This source inspection does not establish the compiled binary's decoder limit. CLI help validates the presence of options, not decoder capacity. Requests above 8 now require runtime fixture inference on the configured CLI and a compatible worker if present before transcription proceeds. The probe is cached for the current process by executable/model/settings fingerprint. The local CLI source hash changed from the worker build script's pinned revision; the production build must use the configured CLI until native worker compatibility with that source is verified. Do not patch or rebuild the external installation automatically.

The existing settings categories cover model, hardware, accuracy, VAD, text and timestamp formatting, and decoding context. The registry provides stable field keys, technical flags and guidance. Read the user-provided experimental profiles as unvalidated candidates. Preserve configured model paths, hashes and explicit decoding settings when selecting a preset.

## Verification

Check the actual CLI and installed dylib identities, then compare a known reference WAV at compatible beam/best-of settings. A successful short inference establishes only that invocation's compatibility, not recognition quality on longer recordings. Compare the default profile against VAD-off, context-zero and beam-12 candidates using the same source and a human transcript. Report substitutions, deletions, insertions, false-speech duration, quiet-speech recall, runtime and backend evidence separately.
