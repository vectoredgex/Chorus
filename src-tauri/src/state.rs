use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use rhema_bible::BibleDb;
use rhema_stt::SttProvider;

pub struct AppState {
    pub bible_db: Option<BibleDb>,
    /// A second connection for slow reads (whole Bibles, word search). Clone it
    /// and let go of the state first, so verse lookups never wait for them.
    pub search_db: Option<Arc<BibleDb>>,
    pub active_translation_id: i64,
    /// Whether the newest Start is still listening. Every Start gets a flag of
    /// its own, so one that is still finishing can't switch off the next.
    pub stt_active: Arc<AtomicBool>,
    /// The speech engine of the newest Start, to tell it to stop.
    pub stt_provider: Option<Arc<dyn SttProvider>>,
    pub audio_test_active: Arc<AtomicBool>,
    #[expect(dead_code, reason = "reserved for future Deepgram key injection")]
    pub deepgram_api_key: Option<String>,
    /// Set at startup when the embedding index provably mismatches the
    /// loaded ONNX model — surfaced as a UI warning banner via
    /// `detection_status`.
    pub embedding_warning: Option<String>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            bible_db: None,
            search_db: None,
            active_translation_id: 1, // Default to first translation (KJV)
            stt_active: Arc::new(AtomicBool::new(false)),
            stt_provider: None,
            audio_test_active: Arc::new(AtomicBool::new(false)),
            deepgram_api_key: None,
            embedding_warning: None,
        }
    }
}
