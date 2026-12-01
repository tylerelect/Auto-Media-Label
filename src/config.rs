use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
    pub source: String,
    pub username: String,
    pub keychain_service: String,
    pub use_internet_keychain: bool,
    pub allow_http: bool,
    pub mounted_source: String,
    pub direct_stream: bool,
    pub output: String,
    pub ffmpeg: String,
    pub ffprobe: String,
    pub whisper: String,
    pub native_helper: String,
    pub fixture: String,
    pub min_free_gib: u64,
    pub auto_scan: bool,
    pub scan_minutes: u64,
    pub auto_audio: bool,
    pub auto_transcribe: bool,
    pub auto_classify: bool,
    pub sound: bool,
    pub auto_vision: bool,
    pub vision_model: VisionModel,
    pub sf_source_folder: String,
    pub non_sf_source_folder: String,
    pub ollama_model: String,
    pub benchmark_seconds: u32,
    pub api_base: String,
    pub api_keychain_service: String,
    pub api_originals_prefix: String,
    pub whisper_settings: Whisper,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            source: String::new(),
            username: String::new(),
            keychain_service: "PhotoPrism Organizer WebDAV".into(),
            use_internet_keychain: false,
            allow_http: false,
            mounted_source: String::new(),
            direct_stream: false,
            output: String::new(),
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            whisper: whisper_path("build/bin/whisper-cli"),
            native_helper: "native/diagnostics".into(),
            fixture: "fixtures/silence.wav".into(),
            min_free_gib: 5,
            auto_scan: false,
            scan_minutes: 15,
            auto_audio: false,
            auto_transcribe: false,
            auto_classify: false,
            sound: true,
            auto_vision: false,
            vision_model: VisionModel::default(),
            sf_source_folder: String::new(),
            non_sf_source_folder: String::new(),
            ollama_model: String::new(),
            benchmark_seconds: 60,
            api_base: String::new(),
            api_keychain_service: "PhotoPrism Organizer API Read Token".into(),
            api_originals_prefix: String::new(),
            whisper_settings: Whisper::default(),
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VisionModel {
    pub server: String,
    pub weights: String,
    pub projector: String,
    pub contact_sheet: bool,
}
impl VisionModel {
    pub fn configured(&self) -> bool {
        !self.server.is_empty() || !self.weights.is_empty() || !self.projector.is_empty()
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
            beam: 8,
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
}
