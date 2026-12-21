//! Stable field metadata shared by settings and help. Runtime capability evidence is separate from configured values.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub key: &'static str,
    pub category: &'static str,
    pub flag: &'static str,
    pub help: &'static str,
}
macro_rules! fields {
    ($($key:ident, $category:literal, $flag:literal, $help:literal;)+) => {
        pub const FIELDS: &[Field] = &[$(Field {key: stringify!($key), category:$category, flag:$flag, help:$help},)+];
    };
}
fields! {
    model,"Model","--model","Local GGML model. Larger models use more memory and can improve recognition. Preserve path on preset reset.";
    expected_sha256,"Model","App integrity check","Optional trusted model digest. A mismatch prevents inference.";
    language,"Model","--language","Explicit language or auto detection. Wrong language can introduce errors.";
    translate,"Model","--translate","Translate to English using a compatible multilingual model. Turbo is unsuitable.";
    gpu,"Hardware","--no-gpu","Require Metal evidence when enabled, except configured thermal fallback.";
    flash,"Hardware","--flash-attn / --no-flash-attn","Attention optimization, dependent on installed backend support.";
    threads,"Hardware","--threads","1–256 CPUs per context, subject to combined thread limit. Benchmark rather than maxing cores.";
    processors,"Hardware","--processors","1–16 decoding contexts. More contexts increase memory and may affect context continuity.";
    beam,"Accuracy","--beam-size","Search candidate count. The actual compiled decoder limit controls compatibility.";
    best_of,"Accuracy","--best-of","Sampling candidate count. Upstream beam strategy allocates max(beam,best_of), rather than the sum.";
    temperature,"Accuracy","--temperature","0–1 initial sampling temperature. Higher values increase randomness.";
    temperature_inc,"Accuracy","--temperature-inc","0–1 fallback temperature increment after rejected decoding attempts.";
    no_fallback,"Accuracy","--no-fallback","Disable temperature fallback. May reduce retry work but can miss difficult speech.";
    prompt,"Context","--prompt","Initial text context. Can bias words and spelling, and can introduce unsupported words.";
    carry_prompt,"Context","--carry-initial-prompt","Carry initial prompt into subsequent decoding windows. Requires a nonempty prompt.";
    vad,"VAD","--vad","Speech gating, may omit quiet or noisy speech. Does not alter saved WAV or environmental sound analysis.";
    vad_model,"VAD","--vad-model","Local compatible Silero model; ignored when VAD disabled.";
    vad_sha256,"VAD","App integrity check","Optional trusted VAD digest; ignored when VAD disabled.";
    vad_threshold,"VAD","--vad-threshold","0–1 speech probability threshold. Higher values may reject genuine quiet speech.";
    vad_min_speech,"VAD","--vad-min-speech-duration-ms","Minimum speech region in milliseconds, 0–60000.";
    vad_min_silence,"VAD","--vad-min-silence-duration-ms","Minimum gap in milliseconds, 0–60000. Longer values join nearby speech.";
    vad_padding,"VAD","--vad-speech-pad-ms","0–10000 ms boundary padding; protects speech near region edges.";
    vad_max_speech_s,"VAD","--vad-max-speech-duration-s","0 uses installed default; otherwise up to 3600 seconds per region.";
    vad_overlap_s,"VAD","--vad-samples-overlap","0–5 seconds overlap. Preserves boundaries at added decoding cost.";
    max_len,"Formatting","--max-len","Maximum segment characters; 0 uses no explicit constraint.";
    split_on_word,"Formatting","--split-on-word","Split segments on words when length limiting; may alter segmentation.";
    audio_ctx,"Context","--audio-ctx","Audio context override. 0 uses model default; unsupported values may fail.";
    max_context,"Context","--max-context","Previous text token context; -1 backend default, 0 no text history. Larger can propagate repetition.";
    entropy,"Accuracy","--entropy-thold","Nonnegative fallback threshold; lower may trigger more fallback. Not a direct repetition detector.";
    logprob,"Accuracy","--logprob-thold","Nonpositive fallback threshold. Higher values may reject uncertain words.";
    no_speech,"Accuracy","--no-speech-thold","0–1 no-speech threshold interacts with logprob. Quiet omissions and false speech require listening to evaluate.";
    suppress_nst,"Accuracy","--suppress-nst","Suppress non-speech tokens. Independent of VAD and SoundAnalysis.";
    no_context,"Context","--max-context 0","Overrides max_context to zero, reducing prior-text propagation.";
    word_threshold,"Formatting","--word-thold","0–1 word timestamp probability threshold; default 0.01.";
    suppress_regex,"Context","--suppress-regex","Optional backend token suppression regex. Can remove intended words; not a punctuation setting.";
    grammar,"Context","--grammar","Optional inline GBNF grammar. Constrains inferred vocabulary and requires a top-level rule.";
    grammar_rule,"Context","--grammar-rule","Named start rule for the inline grammar; ignored without grammar.";
    grammar_penalty,"Context","--grammar-penalty","Nonnegative constraint strength; ignored without grammar.";
}

#[cfg(test)]
pub fn field(key: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|field| field.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_covers_current_config() {
        let defaults = serde_json::to_value(crate::config::Whisper::default()).unwrap();
        let object = defaults.as_object().unwrap();
        assert_eq!(FIELDS.len(), 38);
        assert_eq!(object.len(), FIELDS.len());
        assert!(object.keys().all(|key| field(key).is_some()));
        assert!(FIELDS.iter().all(|field| !field.category.is_empty()
            && !field.flag.is_empty()
            && !field.help.is_empty()));
    }
}

impl Field {
    pub fn label(&self) -> &'static str {
        match self.key {
            "model" => "Model file",
            "expected_sha256" => "Expected SHA-256",
            "language" => "Language",
            "translate" => "Translate to English",
            "gpu" => "Require GPU / Metal",
            "flash" => "Flash attention",
            "threads" => "CPU threads",
            "processors" => "Processors",
            "beam" => "Beam size",
            "best_of" => "Best of",
            "temperature" => "Temperature",
            "temperature_inc" => "Temperature increment",
            "no_fallback" => "Disable fallback",
            "prompt" => "Initial prompt",
            "carry_prompt" => "Carry initial prompt",
            "vad" => "Voice activity detection",
            "vad_model" => "VAD model",
            "vad_sha256" => "VAD checksum",
            "vad_threshold" => "VAD threshold",
            "vad_min_speech" => "VAD minimum speech (ms)",
            "vad_min_silence" => "VAD minimum silence (ms)",
            "vad_padding" => "VAD speech padding (ms)",
            "vad_max_speech_s" => "VAD maximum speech (s)",
            "vad_overlap_s" => "VAD overlap (s)",
            "max_len" => "Maximum segment length",
            "split_on_word" => "Split on words",
            "audio_ctx" => "Audio context",
            "max_context" => "Maximum text context",
            "entropy" => "Entropy threshold",
            "logprob" => "Log probability threshold",
            "no_speech" => "No-speech threshold",
            "suppress_nst" => "Suppress non-speech tokens",
            "no_context" => "Disable text context",
            "word_threshold" => "Word timestamp threshold",
            "suppress_regex" => "Suppress token regex",
            "grammar" => "Inline GBNF grammar",
            "grammar_rule" => "Grammar start rule",
            "grammar_penalty" => "Grammar penalty",
            _ => self.key,
        }
    }
    pub fn default_value(&self) -> serde_json::Value {
        serde_json::to_value(crate::config::Whisper::default()).unwrap_or_default()[self.key]
            .clone()
    }
    pub fn current_value(&self, current: &crate::config::Whisper) -> serde_json::Value {
        serde_json::to_value(current).unwrap_or_default()[self.key].clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Fast,
    Balanced,
    HighAccuracy,
    SpeechHeavyJournal,
    NoisyCar,
    Upstream,
    Custom,
}
impl Preset {
    pub const ALL: [Self; 7] = [
        Self::Fast,
        Self::Balanced,
        Self::HighAccuracy,
        Self::SpeechHeavyJournal,
        Self::NoisyCar,
        Self::Upstream,
        Self::Custom,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::Balanced => "Balanced",
            Self::HighAccuracy => "High Accuracy — Anti-Hallucination (experimental)",
            Self::SpeechHeavyJournal => "Speech-heavy journal (experimental)",
            Self::NoisyCar => "Noisy car recording (experimental)",
            Self::Upstream => "Upstream decoding defaults",
            Self::Custom => "Custom",
        }
    }
    pub fn candidate(self, current: &crate::config::Whisper) -> crate::config::Whisper {
        if self == Self::Custom {
            return current.clone();
        }
        let mut next = crate::config::Whisper::default();
        next.model = current.model.clone();
        next.expected_sha256 = current.expected_sha256.clone();
        next.vad_model = current.vad_model.clone();
        next.vad_sha256 = current.vad_sha256.clone();
        next.language = current.language.clone();
        next.translate = current.translate;
        next.gpu = current.gpu;
        next.flash = current.flash;
        match self {
            Self::Fast => {
                next.beam = 1;
                next.best_of = 1;
            }
            Self::Balanced => {}
            Self::HighAccuracy | Self::NoisyCar => {
                next.beam = 12;
                next.best_of = 8;
                next.vad = false;
                next.max_context = 0;
                next.no_context = true;
                next.entropy = 2.;
                next.logprob = -0.8;
                next.no_speech = 0.60;
            }
            Self::SpeechHeavyJournal => {
                next.vad = false;
                next.max_context = 64;
            }
            Self::Upstream => {
                next.beam = 5;
                next.best_of = 5;
                next.vad = false;
                next.vad_threshold = 0.5;
                next.vad_min_silence = 100;
                next.vad_padding = 30;
                next.max_context = -1;
                next.suppress_nst = false;
            }
            Self::Custom => unreachable!(),
        }
        next
    }
    /// The UI previews each changed field before replacing settings.
    pub fn diff(
        self,
        current: &crate::config::Whisper,
    ) -> Vec<(&'static Field, serde_json::Value, serde_json::Value)> {
        let candidate = self.candidate(current);
        FIELDS
            .iter()
            .filter_map(|field| {
                let old = field.current_value(current);
                let new = field.current_value(&candidate);
                (old != new).then_some((field, old, new))
            })
            .collect()
    }
}
