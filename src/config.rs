//! Persisted settings and validation. Keep local tool/model paths explicit and never download models to satisfy missing settings.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

fn whisper_path(relative: &str) -> String {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| {
            home.join("whisper.cpp")
                .join(relative)
                .to_string_lossy()
                .into_owned()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub library_columns: [bool; 13],
    pub library_widths: [f32; 3],
    pub library_gallery: bool,
    pub integrated_preview: bool,
    pub source: String,
    pub username: String,
    pub keychain_service: String,
    pub use_internet_keychain: bool,
    pub allow_http: bool,
    pub mounted_source: String,
    pub direct_stream: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub discover_still_images: bool,
    pub output: String,
    pub output_require_smb: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_identity: Option<crate::safety::OutputIdentity>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub overflow_outputs: Vec<crate::storage_pool::Destination>,
    pub ffmpeg: String,
    pub ffprobe: String,
    pub whisper: String,
    pub native_helper: String,
    pub fixture: String,
    #[serde(skip_serializing_if = "crate::thermal::Policy::is_default")]
    pub thermal_policy: crate::thermal::Policy,
    pub min_free_gib: u64,
    /// Optional maximum logical bytes per newly written artifact (0 = no cap).
    pub max_artifact_mib: u64,
    /// Cumulative logical write allowance per job; zero preserves legacy behavior.
    #[serde(skip_serializing_if = "is_zero")]
    pub max_job_mib: u64,
    pub auto_scan: bool,
    pub scan_minutes: u64,
    pub auto_audio: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub keep_source_audio: bool,
    pub include_required_wav: bool,
    pub audio_workers: usize,
    pub auto_transcribe: bool,
    pub auto_classify: bool,
    pub sound: bool,
    pub sound_settings: SoundSettings,
    pub auto_vision: bool,
    pub auto_ocr: bool,
    pub ocr_language_correction: bool,
    pub sample_interval_ms: u64,
    /// Explicit, revision-scoped video overrides. Empty preserves legacy queue fingerprints.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub ocr_interval_overrides: BTreeMap<String, OcrIntervalOverride>,
    pub ocr_file_extraction: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub ocr_selected_png_encoding: bool,
    pub ocr_keep_screenshots: bool,
    #[serde(skip_serializing_if = "crate::ocr_policy::is_default")]
    pub ocr_rules: Vec<crate::ocr_policy::Rule>,
    pub vision_model: VisionModel,
    pub sf_source_folder: String,
    pub non_sf_source_folder: String,
    pub ollama_model: String,
    pub estimate_tone: bool,
    pub benchmark_seconds: u32,
    pub benchmark_profile: String,
    pub api_base: String,
    pub api_keychain_service: String,
    pub api_originals_prefix: String,
    pub whisper_settings: Whisper,
    pub whisper_verification: crate::transcript_verification::Settings,
    pub punctuation_style: crate::transcript_format::PunctuationStyle,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            library_columns: [true; 13],
            library_widths: [190., 145., 180.],
            library_gallery: false,
            integrated_preview: true,
            source: String::new(),
            username: String::new(),
            keychain_service: "PhotoPrism Organizer WebDAV".into(),
            use_internet_keychain: false,
            allow_http: false,
            mounted_source: String::new(),
            direct_stream: false,
            discover_still_images: false,
            output: String::new(),
            output_require_smb: false,
            output_identity: None,
            overflow_outputs: Vec::new(),
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            whisper: whisper_path("build/bin/whisper-cli"),
            native_helper: "native/diagnostics".into(),
            fixture: "fixtures/silence.wav".into(),
            thermal_policy: crate::thermal::Policy::default(),
            min_free_gib: 5,
            max_artifact_mib: 0,
            max_job_mib: 0,
            auto_scan: false,
            scan_minutes: 15,
            auto_audio: false,
            keep_source_audio: false,
            include_required_wav: false,
            audio_workers: 1,
            auto_transcribe: false,
            auto_classify: false,
            sound: true,
            sound_settings: SoundSettings::default(),
            auto_vision: false,
            auto_ocr: false,
            ocr_language_correction: true,
            sample_interval_ms: 1000,
            ocr_interval_overrides: BTreeMap::new(),
            ocr_file_extraction: false,
            ocr_selected_png_encoding: false,
            ocr_keep_screenshots: false,
            ocr_rules: crate::ocr_policy::defaults(),
            vision_model: VisionModel::default(),
            sf_source_folder: String::new(),
            non_sf_source_folder: String::new(),
            ollama_model: String::new(),
            estimate_tone: false,
            benchmark_seconds: 60,
            benchmark_profile: String::new(),
            api_base: String::new(),
            api_keychain_service: "PhotoPrism Organizer API Read Token".into(),
            api_originals_prefix: String::new(),
            whisper_settings: Whisper::default(),
            whisper_verification: Default::default(),
            punctuation_style: Default::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OcrIntervalOverride {
    pub revision: String,
    pub interval_ms: u64,
}
impl Config {
    pub fn ocr_interval(&self, media: &crate::webdav::Media) -> u64 {
        if !media.is_still() {
            if let Some(value) = self.ocr_interval_overrides.get(&media.key) {
                if value.revision == media.revision {
                    return value.interval_ms;
                }
            }
        }
        self.sample_interval_ms
    }
    pub fn set_ocr_interval(
        &mut self,
        media: &crate::webdav::Media,
        interval: Option<u64>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!media.is_still(), "Still images have no sampling interval");
        crate::safety::validate_media(media)?;
        if let Some(interval_ms) = interval {
            anyhow::ensure!(
                (100..=60_000).contains(&interval_ms),
                "OCR interval must be 100–60000 ms"
            );
            self.ocr_interval_overrides.insert(
                media.key.clone(),
                OcrIntervalOverride {
                    revision: media.revision.clone(),
                    interval_ms,
                },
            );
        } else {
            self.ocr_interval_overrides.remove(&media.key);
        }
        Ok(())
    }
    pub fn validate_ocr_intervals(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            (100..=60_000).contains(&self.sample_interval_ms)
                && self
                    .ocr_interval_overrides
                    .values()
                    .all(|v| (100..=60_000).contains(&v.interval_ms)),
            "OCR intervals must be 100–60000 ms"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundSettings {
    pub onset: f64,
    pub continuation: f64,
    pub minimum_windows: usize,
    pub minimum_seconds: f64,
    pub merge_gap_seconds: f64,
}
impl Default for SoundSettings {
    fn default() -> Self {
        Self {
            onset: 0.65,
            continuation: 0.50,
            minimum_windows: 2,
            minimum_seconds: 3.,
            merge_gap_seconds: 0.,
        }
    }
}
impl SoundSettings {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            (0.0..=1.0).contains(&self.onset) && (0.0..=self.onset).contains(&self.continuation),
            "Sound confidence must satisfy 0 ≤ continuation ≤ onset ≤ 1"
        );
        anyhow::ensure!((2..=50).contains(&self.minimum_windows)
            && (0.1..=120.).contains(&self.minimum_seconds)
            && (0.0..=5.0).contains(&self.merge_gap_seconds),
            "Sound analysis requires 2–50 windows, 0.1–120 seconds of coverage, and a gap of 0–5 seconds");
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct VisionModel {
    pub disabled: bool,
    pub backend: String,
    pub base_url: String,
    pub model_id: String,
    pub server: String,
    pub weights: String,
    pub projector: String,
    pub contact_sheet: bool,
    pub gpu_layers: u32,
}
impl Default for VisionModel {
    fn default() -> Self {
        Self {
            disabled: false,
            backend: "oMLX".into(),
            base_url: "http://127.0.0.1:8000/v1".into(),
            model_id: String::new(),
            server: String::new(),
            weights: String::new(),
            projector: String::new(),
            contact_sheet: false,
            gpu_layers: 99,
        }
    }
}
impl VisionModel {
    pub fn configured(&self) -> bool {
        !self.disabled
            && (self.backend == "oMLX"
                || (!self.server.is_empty()
                    || !self.weights.is_empty()
                    || !self.projector.is_empty()
                    || self.default_pair().is_some()))
    }

    pub fn with_local_defaults(&self) -> Self {
        if self.backend == "oMLX" {
            return self.clone();
        }
        let folder = self
            .default_pair()
            .and_then(|pair| pair[0].parent().map(Path::to_path_buf));
        match folder {
            Some(ref folder) => self.with_models_in(folder),
            None => self.with_models_in(Self::checkout_models()),
        }
    }

    fn with_models_in(&self, folder: &Path) -> Self {
        let mut model = self.clone();
        if model.server.is_empty() {
            model.server = crate::safety::resolve_executable("llama-server")
                .ok()
                .or_else(Self::local_server)
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| "llama-server".into());
        }
        if let Some([weights, projector]) = self.model_pair_in(folder) {
            model.weights = weights.to_string_lossy().into_owned();
            model.projector = projector.to_string_lossy().into_owned();
        }
        model
    }

    fn local_server() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        let architecture = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            "x86_64" => "x64",
            arch => arch,
        };
        Self::local_server_in(&home.join(".lmstudio/extensions/backends"), architecture)
    }

    fn local_server_in(backends: &Path, architecture: &str) -> Option<PathBuf> {
        let prefix = format!("llama.cpp-mac-{architecture}-");
        std::fs::read_dir(backends)
            .ok()?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let name = name.to_str()?;
                let version = name.strip_prefix(&prefix)?.rsplit('-').next()?;
                let version = version
                    .split('.')
                    .map(str::parse::<u32>)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .ok()?;
                let server = entry.path().join("llama-server");
                let metadata = std::fs::metadata(&server).ok()?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if metadata.permissions().mode() & 0o111 == 0 {
                        return None;
                    }
                }
                metadata.is_file().then_some((version, server))
            })
            .max_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, server)| server)
    }

    fn default_pair(&self) -> Option<[PathBuf; 2]> {
        let installed = std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Library/Application Support/PhotoPrism Organizer/models"));
        self.default_pair_in(installed.as_deref(), Self::checkout_models())
    }

    fn default_pair_in(&self, installed: Option<&Path>, checkout: &Path) -> Option<[PathBuf; 2]> {
        installed
            .and_then(|folder| self.model_pair_in(folder))
            .or_else(|| self.model_pair_in(checkout))
    }

    fn checkout_models() -> &'static Path {
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/models"))
    }

    fn model_pair_in(&self, folder: &Path) -> Option<[PathBuf; 2]> {
        if !self.weights.is_empty() || !self.projector.is_empty() {
            return None;
        }
        let paths = [
            folder.join("Qwen3.5-4B-Q4_K_M.gguf"),
            folder.join("mmproj-Qwen3.5-4B-Q8_0.gguf"),
        ];
        paths.iter().all(|path| path.is_file()).then_some(paths)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Whisper {
    pub model: String,
    pub expected_sha256: String,
    pub language: String,
    pub translate: bool,
    pub gpu: bool,
    pub flash: bool,
    pub threads: u32,
    pub processors: u32,
    pub beam: u32,
    pub best_of: u32,
    pub temperature: f32,
    pub temperature_inc: f32,
    pub no_fallback: bool,
    pub prompt: String,
    pub carry_prompt: bool,
    pub vad: bool,
    pub vad_model: String,
    pub vad_sha256: String,
    pub vad_threshold: f32,
    pub vad_min_speech: u32,
    pub vad_min_silence: u32,
    pub vad_padding: u32,
    pub vad_max_speech_s: f32,
    pub vad_overlap_s: f32,
    pub max_len: u32,
    pub split_on_word: bool,
    pub audio_ctx: u32,
    pub max_context: i32,
    pub entropy: f32,
    pub logprob: f32,
    pub no_speech: f32,
    pub suppress_nst: bool,
    pub no_context: bool,
    pub word_threshold: f32,
    pub suppress_regex: String,
    pub grammar: String,
    pub grammar_rule: String,
    pub grammar_penalty: f32,
}
impl Default for Whisper {
    fn default() -> Self {
        Self {
            model: whisper_path("models/ggml-large-v3.bin"),
            expected_sha256: String::new(),
            language: "en".into(),
            translate: false,
            gpu: true,
            flash: true,
            threads: 4,
            processors: 1,
            beam: 12,
            best_of: 5,
            temperature: 0.,
            temperature_inc: 0.2,
            no_fallback: false,
            prompt: String::new(),
            carry_prompt: false,
            vad: true,
            vad_model: whisper_path("models/ggml-silero-v6.2.0.bin"),
            vad_sha256: String::new(),
            vad_threshold: 0.35,
            vad_min_speech: 250,
            vad_min_silence: 400,
            vad_padding: 300,
            vad_max_speech_s: 0.,
            vad_overlap_s: 0.1,
            max_len: 0,
            split_on_word: false,
            audio_ctx: 0,
            max_context: 128,
            entropy: 2.4,
            logprob: -1.,
            no_speech: 0.6,
            suppress_nst: true,
            no_context: false,
            word_threshold: 0.01,
            suppress_regex: String::new(),
            grammar: String::new(),
            grammar_rule: String::new(),
            grammar_penalty: 100.,
        }
    }
}
impl Config {
    pub fn root(&self) -> PathBuf {
        PathBuf::from(&self.output)
    }
}
impl Whisper {
    pub fn args(&self) -> anyhow::Result<Vec<String>> {
        use anyhow::ensure;
        ensure!(!self.model.trim().is_empty(), "Select a Whisper model");
        ensure!(
            self.threads >= 1
                && self.threads <= 256
                && self.beam >= 1
                && self.beam <= 64
                && self.best_of >= 1
                && self.best_of <= 64,
            "Invalid thread/beam/best-of range"
        );
        ensure!(
            (0.0..=1.0).contains(&self.temperature)
                && (0.0..=1.0).contains(&self.temperature_inc)
                && (0.0..=1.0).contains(&self.vad_threshold)
                && (0.0..=1.0).contains(&self.no_speech),
            "Threshold or temperature out of range"
        );
        ensure!(
            self.entropy.is_finite()
                && self.entropy >= 0.0
                && self.logprob.is_finite()
                && self.logprob <= 0.0
                && self.max_context >= -1,
            "Invalid decoding settings"
        );
        ensure!(
            !self.language.trim().is_empty()
                && self
                    .language
                    .chars()
                    .all(|x| x.is_ascii_alphabetic() || x == '-'),
            "Invalid language code"
        );
        ensure!(
            !self.vad || !self.vad_model.is_empty(),
            "VAD requires a model"
        );
        ensure!(
            (1..=16).contains(&self.processors)
                && self.threads.saturating_mul(self.processors) <= 256,
            "Processor/thread combination exceeds configured safety limit"
        );
        ensure!(
            (0.0..=1.0).contains(&self.word_threshold)
                && (0.0..=3600.0).contains(&self.vad_max_speech_s)
                && (0.0..=5.0).contains(&self.vad_overlap_s),
            "Invalid word/VAD thresholds"
        );
        ensure!(
            self.vad_min_speech <= 60000
                && self.vad_min_silence <= 60000
                && self.vad_padding <= 10000,
            "VAD durations exceed safety limits"
        );
        ensure!(
            self.prompt.len() <= 65536
                && self.suppress_regex.len() <= 4096
                && self.grammar.len() <= 65536,
            "Prompt/regex/grammar too large"
        );
        ensure!(
            !self.carry_prompt || !self.prompt.is_empty(),
            "Carry initial prompt requires a prompt"
        );
        ensure!(
            self.grammar.is_empty()
                || self.grammar.contains("::=")
                    && !self.grammar_rule.trim().is_empty()
                    && self.grammar_penalty.is_finite()
                    && self.grammar_penalty >= 0.,
            "Grammar requires inline GBNF, a top-level rule and nonnegative penalty"
        );
        ensure!(
            !self.translate || !self.model.to_lowercase().contains("turbo"),
            "Turbo models are not intended for translation"
        );
        let mut a = vec![];
        fn pair(a: &mut Vec<String>, flag: &str, value: impl ToString) {
            a.push(flag.into());
            a.push(value.to_string());
        }
        pair(&mut a, "--model", &self.model);
        pair(&mut a, "--language", &self.language);
        pair(&mut a, "--threads", self.threads);
        if self.processors != 1 {
            pair(&mut a, "--processors", self.processors);
        }
        if self.word_threshold != 0.01 {
            pair(&mut a, "--word-thold", self.word_threshold);
        }
        pair(&mut a, "--beam-size", self.beam);
        pair(&mut a, "--best-of", self.best_of);
        pair(&mut a, "--temperature", self.temperature);
        pair(&mut a, "--temperature-inc", self.temperature_inc);
        pair(&mut a, "--max-len", self.max_len);
        pair(&mut a, "--audio-ctx", self.audio_ctx);
        pair(
            &mut a,
            "--max-context",
            if self.no_context { 0 } else { self.max_context },
        );
        pair(&mut a, "--entropy-thold", self.entropy);
        pair(&mut a, "--logprob-thold", self.logprob);
        pair(&mut a, "--no-speech-thold", self.no_speech);
        if !self.gpu {
            a.push("--no-gpu".into());
        }
        a.push(
            if self.flash {
                "--flash-attn"
            } else {
                "--no-flash-attn"
            }
            .into(),
        );
        for (enabled, flag) in [
            (self.translate, "--translate"),
            (self.no_fallback, "--no-fallback"),
            (self.split_on_word, "--split-on-word"),
            (self.suppress_nst, "--suppress-nst"),
        ] {
            if enabled {
                a.push(flag.into());
            }
        }
        if !self.prompt.is_empty() {
            pair(&mut a, "--prompt", &self.prompt);
        }
        if self.carry_prompt {
            a.push("--carry-initial-prompt".into());
        }
        if !self.suppress_regex.is_empty() {
            pair(&mut a, "--suppress-regex", &self.suppress_regex);
        }
        if !self.grammar.is_empty() {
            pair(&mut a, "--grammar", &self.grammar);
            pair(&mut a, "--grammar-rule", &self.grammar_rule);
            pair(&mut a, "--grammar-penalty", self.grammar_penalty);
        }
        if self.vad {
            a.push("--vad".into());
            pair(&mut a, "--vad-model", &self.vad_model);
            pair(&mut a, "--vad-threshold", self.vad_threshold);
            pair(&mut a, "--vad-min-speech-duration-ms", self.vad_min_speech);
            pair(
                &mut a,
                "--vad-min-silence-duration-ms",
                self.vad_min_silence,
            );
            pair(&mut a, "--vad-speech-pad-ms", self.vad_padding);
            if self.vad_max_speech_s > 0. {
                pair(&mut a, "--vad-max-speech-duration-s", self.vad_max_speech_s);
            }
            if self.vad_overlap_s != 0.1 {
                pair(&mut a, "--vad-samples-overlap", self.vad_overlap_s);
            }
        }
        Ok(a)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_configuration_round_trips_without_replacing_existing_file() {
        let config = Config {
            output: "/Volumes/Test/Output".into(),
            sample_interval_ms: 700,
            discover_still_images: true,
            ..Config::default()
        };
        let serialized = toml::to_string_pretty(&config).unwrap();
        let path =
            std::env::temp_dir().join(format!("media-label-config-{}.toml", uuid::Uuid::new_v4()));
        crate::safety::write_new(&path, serialized.as_bytes()).unwrap();
        let restored: Config = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(toml::to_string_pretty(&restored).unwrap(), serialized);
        assert!(crate::safety::write_new(&path, b"replacement").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), serialized);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn vision_defaults_require_a_pair_and_preserve_explicit_paths() {
        let folder = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&folder).unwrap();
        let weights = folder.join("Qwen3.5-4B-Q4_K_M.gguf");
        let projector = folder.join("mmproj-Qwen3.5-4B-Q8_0.gguf");
        std::fs::File::create_new(&weights).unwrap();
        let model = VisionModel {
            backend: "llama.cpp".into(),
            ..VisionModel::default()
        };
        assert!(model.with_models_in(&folder).weights.is_empty());
        std::fs::File::create_new(&projector).unwrap();
        let defaults = model.with_models_in(&folder);
        assert!(defaults.server.ends_with("llama-server"));
        assert_eq!(Path::new(&defaults.weights), weights);
        assert_eq!(Path::new(&defaults.projector), projector);
        let missing = folder.join("missing-checkout");
        assert_eq!(
            model.default_pair_in(Some(&folder), &missing),
            Some([weights.clone(), projector.clone()])
        );
        assert_eq!(
            model.default_pair_in(Some(&missing), &folder),
            Some([weights.clone(), projector.clone()])
        );

        let explicit = VisionModel {
            server: "/opt/local/bin/llama-server".into(),
            weights: "/alternate/model.gguf".into(),
            ..model
        };
        let resolved = explicit.with_models_in(&folder);
        assert_eq!(resolved.server, explicit.server);
        assert_eq!(resolved.weights, explicit.weights);
        assert!(resolved.projector.is_empty());
        assert!(!VisionModel {
            disabled: true,
            ..explicit
        }
        .configured());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn selects_highest_executable_lm_studio_backend_for_architecture() {
        use std::os::unix::fs::PermissionsExt;

        let folder = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        for version in ["2.9.0", "2.84.0"] {
            let server = folder
                .join(format!("llama.cpp-mac-arm64-metal-{version}"))
                .join("llama-server");
            std::fs::create_dir_all(server.parent().unwrap()).unwrap();
            std::fs::write(&server, b"local runtime").unwrap();
            std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let selected = VisionModel::local_server_in(&folder, "arm64").unwrap();
        assert!(selected.starts_with(folder.join("llama.cpp-mac-arm64-metal-2.84.0")));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn new_parameters() {
        let mut w = Whisper {
            model: "model.bin".into(),
            ..Whisper::default()
        };
        w.processors = 2;
        w.prompt = "--not-a-flag".into();
        w.carry_prompt = true;
        let a = w.args().unwrap();
        assert!(a.windows(2).any(|x| x[0] == "--processors" && x[1] == "2"));
        assert!(a.contains(&"--carry-initial-prompt".into()));
        w.threads = 256;
        assert!(w.args().is_err());
    }

    #[test]
    fn omlx_default_and_backend_settings_round_trip() {
        let mut model: VisionModel = toml::from_str("weights = 'existing.gguf'").unwrap();
        assert_eq!(model.backend, "oMLX");
        assert!(model.configured());
        assert_eq!(model.with_local_defaults().weights, "existing.gguf");
        assert!(model.with_local_defaults().server.is_empty());
        model.backend = "llama.cpp".into();
        model.model_id = "my-qwen".into();
        let saved = toml::to_string(&model).unwrap();
        let restored: VisionModel = toml::from_str(&saved).unwrap();
        assert_eq!(restored.backend, "llama.cpp");
        assert_eq!(restored.weights, "existing.gguf");
        assert_eq!(restored.model_id, "my-qwen");
    }

    #[test]
    fn vision_gpu_layers_defaults_and_round_trips() {
        let default: VisionModel = toml::from_str("").unwrap();
        assert_eq!(default.gpu_layers, 99);
        let configured: VisionModel = toml::from_str("gpu_layers = 12").unwrap();
        let saved = toml::to_string(&configured).unwrap();
        assert_eq!(
            toml::from_str::<VisionModel>(&saved).unwrap().gpu_layers,
            12
        );
    }
}
