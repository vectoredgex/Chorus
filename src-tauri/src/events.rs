pub const EVENT_AUDIO_LEVEL: &str = "audio_level";
pub const EVENT_TRANSCRIPT_PARTIAL: &str = "transcript_partial";
pub const EVENT_TRANSCRIPT_FINAL: &str = "transcript_final";
pub const EVENT_AUDIO_SOURCE_LOST: &str = "audio_source_lost";
pub const EVENT_AUDIO_SOURCE_RECOVERED: &str = "audio_source_recovered";
/// The "Reading" switch was turned on or off by what was said.
pub const EVENT_READ_ALONG: &str = "read_along";
/// A verse was named that doesn't exist, for a note to the operator.
pub const EVENT_VERSE_MISSING: &str = "verse_missing";
/// Listening ended without anyone pressing Stop. Carries the reason, if known.
pub const EVENT_STT_STOPPED: &str = "stt_stopped";
pub const EVENT_AUDIO_TEST_STOPPED: &str = "audio_test_stopped";

#[derive(Clone, serde::Serialize)]
pub struct AudioLevelPayload {
    pub rms: f32,
    pub peak: f32,
}

#[derive(Clone, serde::Serialize)]
pub struct AudioTestStoppedPayload {
    /// Why the test ended: "stopped" | "timeout" | "device_lost"
    pub reason: String,
}

#[derive(Clone, serde::Serialize)]
pub struct TranscriptPayload {
    pub text: String,
    pub is_final: bool,
    pub confidence: f64,
}
