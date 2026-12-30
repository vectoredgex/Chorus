use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
    pub confidence: f64,
    pub punctuated_word: Option<String>,
}

#[derive(Debug, Clone)]
pub enum TranscriptEvent {
    Partial {
        transcript: String,
        words: Vec<Word>,
    },
    Final {
        transcript: String,
        words: Vec<Word>,
        confidence: f64,
        speech_final: bool,
    },
    /// A preview of phrase number `phrase` while an earlier phrase is still
    /// being written. `before` is the last preview of the phrase before it,
    /// or `None` when there was none to be had.
    /// `whole`: the phrase is over, this is all of it.
    PartialAhead {
        phrase: u64,
        before: Option<String>,
        transcript: String,
        whole: bool,
    },
    /// The partials and finals that follow belong to this phrase. Sent only
    /// by engines that also send `PartialAhead`.
    Phrase(u64),
    UtteranceEnd,
    SpeechStarted,
    Error(String),
    Connected,
    Disconnected,
}

#[derive(Debug, Clone)]
pub struct SttConfig {
    pub api_key: String,
    pub model: String,
    pub sample_rate: u32,
    pub encoding: String,
    pub language: Option<String>,
}

impl Default for SttConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            model: "nova-3".to_string(),
            sample_rate: 16000,
            encoding: "linear16".to_string(),
            language: None,
        }
    }
}
