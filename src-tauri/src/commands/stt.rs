#![expect(clippy::needless_pass_by_value, reason = "Tauri command extractors require pass-by-value")]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::events::{
    AudioLevelPayload, EVENT_AUDIO_SOURCE_LOST, EVENT_AUDIO_SOURCE_RECOVERED, EVENT_READ_ALONG, EVENT_VERSE_MISSING,
    EVENT_STT_STOPPED,
};
use crate::state::AppState;
use crate::ui_updates;

/// Epoch milliseconds — the shared clock for `[LAT]` latency marks. The
/// frontend logs `Date.now()` through the `ui_mark` command, so backend and
/// webview timestamps interleave comparably in one log.
pub(crate) fn epoch_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default()
}

/// Truncate a string to at most `max_bytes`, snapping to a valid UTF-8 char boundary.
fn truncate_safe(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
use rhema_audio::awake::KeepAwake;
use rhema_audio::{AudioConfig, AudioFrame};
use rhema_stt::{DeepgramClient, SttConfig, SttProvider, TranscriptEvent};

/// How much sound can wait for the engine, in pieces of about 10 ms: half a
/// minute, enough for the models to load without missing a word.
const WAITING_SOUND: usize = 3_000;

/// Held by the engine that is working. After Stop an engine may need a few
/// seconds to finish its last phrase; the next Start waits for it here (its
/// sound is kept) instead of loading the models a second time.
static ENGINE_TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Start the full audio-capture-to-transcription pipeline.
///
/// 1. Opens the microphone via cpal (on a dedicated thread so the non-Send
///    `AudioCapture` never crosses thread boundaries).
/// 2. Connects to the selected STT provider (Deepgram cloud or Whisper local).
/// 3. Fans audio out to both the level meter (emits `audio_level` events) and STT.
/// 4. Receives transcripts and emits `transcript_partial` / `transcript_final` events.
/// 5. On final transcripts, runs the detection pipeline and emits `verse_detected` events.
#[expect(clippy::too_many_lines, reason = "pipeline setup is inherently complex")]
#[tauri::command]
pub async fn start_transcription(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    api_key: String,
    device_id: Option<String>,
    gain: Option<f32>,
    provider: Option<String>,
) -> Result<(), String> {
    // ── 1. Guard: already running? ──────────────────────────────────────
    let audio_test_active = {
        let app_state = state.lock().map_err(|e| e.to_string())?;
        if app_state.stt_active.load(Ordering::Relaxed) {
            return Err("Transcription is already running".into());
        }
        app_state.audio_test_active.clone()
    };

    // Get the Malayalam verse index ready while the models load.
    if provider.as_deref().is_some_and(|p| p.starts_with("malayalam")) {
        let index_app = app.clone();
        std::thread::spawn(move || {
            let _ = ml_verse_index(&index_app);
        });
    }

    // Transcription preempts a running audio test — both would open the same
    // capture device. Clearing the flag makes the test thread exit within
    // ~100 ms; the short sleep lets its cpal stream drop first.
    if audio_test_active.swap(false, Ordering::SeqCst) {
        log::info!("Preempting running audio test for transcription");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let provider_name = provider.as_deref().unwrap_or("deepgram");

    // ── 2. Build the STT provider ───────────────────────────────────────
    let stt_provider: Box<dyn SttProvider> = match provider_name {
        #[cfg(feature = "whisper")]
        "whisper" => {
            // Resolve bundled Whisper model path.
            // Dev: {CARGO_MANIFEST_DIR}/../models/whisper/ggml-large-v3-turbo-q8_0.bin
            // Prod: resource_dir()/models/whisper/ggml-large-v3-turbo-q8_0.bin
            let model_filename = "ggml-large-v3-turbo-q8_0.bin";
            let model_path = {
                let base_dir =
                    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
                let dev_path = base_dir
                    .join("models")
                    .join("whisper")
                    .join(model_filename);
                if dev_path.exists() {
                    dev_path
                } else {
                    app.path()
                        .resource_dir()
                        .map(|p| {
                            p.join("models")
                                .join("whisper")
                                .join(model_filename)
                        })
                        .ok()
                        .filter(|p| p.exists())
                        .ok_or_else(|| {
                            "Whisper model not found. Run: bun run download:whisper"
                                .to_string()
                        })?
                }
            };

            let parallelism = std::thread::available_parallelism()
                .map_or(4, usize::from);
            let n_threads = i32::try_from(parallelism / 2).unwrap_or(2).max(1);

            log::info!(
                "Starting Whisper transcription: model={}, threads={n_threads}, device_id={device_id:?}",
                model_path.display()
            );

            Box::new(rhema_stt::WhisperProvider::new(
                model_path,
                None,
                n_threads,
            ))
        }
        #[cfg(feature = "parakeet")]
        "parakeet" => {
            // Dev: {CARGO_MANIFEST_DIR}/../models/parakeet/<model>/
            // Prod: resource_dir()/models/parakeet/<model>/
            let model_dir = {
                let dev_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("..")
                    .join("models")
                    .join("parakeet")
                    .join(rhema_stt::parakeet::MODEL_DIR_NAME);
                if rhema_stt::parakeet::model_present(&dev_dir) {
                    dev_dir
                } else {
                    app.path()
                        .resource_dir()
                        .map(|p| {
                            p.join("models")
                                .join("parakeet")
                                .join(rhema_stt::parakeet::MODEL_DIR_NAME)
                        })
                        .ok()
                        .filter(|p| rhema_stt::parakeet::model_present(p))
                        .ok_or_else(|| {
                            "Parakeet model not found. Run: bun run download:parakeet".to_string()
                        })?
                }
            };

            let parallelism = std::thread::available_parallelism()
                .map_or(4, usize::from);
            let n_threads = i32::try_from(parallelism / 2).unwrap_or(2).max(1);

            log::info!(
                "Starting Parakeet transcription: model={}, threads={n_threads}, device_id={device_id:?}",
                model_dir.display()
            );

            Box::new(rhema_stt::ParakeetProvider::new(model_dir, n_threads))
        }
        #[cfg(feature = "parakeet")]
        "malayalam" => {
            // AI4Bharat IndicConformer, Malayalam. Same engine as Parakeet.
            // Dev: {CARGO_MANIFEST_DIR}/../models/malayalam/<model>/
            // Prod: resource_dir()/models/malayalam/<model>/
            use rhema_stt::parakeet::{model_present_for, MALAYALAM_DIR_NAME};
            use rhema_stt::SherpaModel;
            let model_dir = {
                let dev_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("..")
                    .join("models")
                    .join("malayalam")
                    .join(MALAYALAM_DIR_NAME);
                if model_present_for(SherpaModel::IndicConformerMalayalam, &dev_dir) {
                    dev_dir
                } else {
                    app.path()
                        .resource_dir()
                        .map(|p| p.join("models").join("malayalam").join(MALAYALAM_DIR_NAME))
                        .ok()
                        .filter(|p| model_present_for(SherpaModel::IndicConformerMalayalam, p))
                        .ok_or_else(|| {
                            "Malayalam model not found. Run: bun run download:malayalam".to_string()
                        })?
                }
            };

            let parallelism = std::thread::available_parallelism()
                .map_or(4, usize::from);
            let n_threads = i32::try_from(parallelism / 2).unwrap_or(2).max(1);

            log::info!(
                "Starting Malayalam (IndicConformer) transcription: model={}, threads={n_threads}, device_id={device_id:?}",
                model_dir.display()
            );

            Box::new(rhema_stt::ParakeetProvider::with_model(
                SherpaModel::IndicConformerMalayalam,
                model_dir,
                n_threads,
            ))
        }
        #[cfg(feature = "indic-transcribe")]
        "malayalam-it" => {
            // Bodhan AI Indic-Transcribe (int8 ONNX), Malayalam.
            // Dev: {CARGO_MANIFEST_DIR}/../models/malayalam/<model>/
            // Prod: resource_dir()/models/malayalam/<model>/
            use rhema_stt::indic_transcribe::{model_present, DIR_NAME};
            let model_dir = {
                let dev_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("..")
                    .join("models")
                    .join("malayalam")
                    .join(DIR_NAME);
                if model_present(&dev_dir) {
                    dev_dir
                } else {
                    app.path()
                        .resource_dir()
                        .map(|p| p.join("models").join("malayalam").join(DIR_NAME))
                        .ok()
                        .filter(|p| model_present(p))
                        .ok_or_else(|| {
                            "Indic-Transcribe model not found. Run: bun run download:malayalam-it".to_string()
                        })?
                }
            };

            // The decoder runs one word piece at a time; all cores help.
            // CHORUS_IT_THREADS overrides, to compare speeds on a laptop.
            let n_threads = std::env::var("CHORUS_IT_THREADS")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|&n| n > 0)
                // Half the logical CPUs (about one per core), as for the
                // other Malayalam engine: all 12 on a 12-thread laptop made
                // some phrases take longer than they took to say.
                .unwrap_or_else(|| (std::thread::available_parallelism().map_or(8, usize::from) / 2).max(2));

            log::info!(
                "Starting Malayalam (Indic-Transcribe) transcription: model={}, threads={n_threads}, device_id={device_id:?}",
                model_dir.display()
            );

            Box::new(rhema_stt::IndicTranscribeProvider::new(model_dir, n_threads))
        }
        #[cfg(all(feature = "indic-transcribe", feature = "parakeet"))]
        "malayalam-combo" => {
            // IndicConformer previews while speaking, Indic-Transcribe finals.
            use rhema_stt::parakeet::{model_present_for, MALAYALAM_DIR_NAME};
            use rhema_stt::SherpaModel;
            let find = |name: &str, present: &dyn Fn(&std::path::Path) -> bool, download: &str| {
                let dev_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("..")
                    .join("models")
                    .join("malayalam")
                    .join(name);
                if present(&dev_dir) {
                    return Ok(dev_dir);
                }
                app.path()
                    .resource_dir()
                    .map(|p| p.join("models").join("malayalam").join(name))
                    .ok()
                    .filter(|p| present(p))
                    .ok_or_else(|| format!("Malayalam model not found. Run: bun run {download}"))
            };
            // AI4Bharat's official IndicConformer when installed (more
            // accurate and faster), else the sherpa-onnx conversion.
            let fast_dir = find(
                rhema_stt::ic_official::DIR_NAME,
                &|p| rhema_stt::ic_official::model_present(p),
                "download:malayalam-fast",
            )
            .or_else(|_| {
                find(
                    MALAYALAM_DIR_NAME,
                    &|p| model_present_for(SherpaModel::IndicConformerMalayalam, p),
                    "download:malayalam",
                )
            })?;
            let accurate_dir = find(
                rhema_stt::indic_transcribe::DIR_NAME,
                &|p| rhema_stt::indic_transcribe::model_present(p),
                "download:malayalam-it",
            )?;
            // About one thread per core each. They can overlap; the quick one
            // then rests half the time (see `malayalam_combo`).
            let half = (std::thread::available_parallelism().map_or(8, usize::from) / 2).max(2);
            let accurate_threads = std::env::var("CHORUS_IT_THREADS")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|&n| n > 0)
                .unwrap_or(half);
            let fast_threads = i32::try_from(half).unwrap_or(2);
            log::info!(
                "Starting Malayalam (fast + accurate) transcription: fast={} ({fast_threads} threads), accurate={} ({accurate_threads} threads), device_id={device_id:?}",
                fast_dir.display(),
                accurate_dir.display()
            );
            Box::new(rhema_stt::MalayalamComboProvider::new(fast_dir, accurate_dir, fast_threads, accurate_threads))
        }
        #[cfg(not(all(feature = "indic-transcribe", feature = "parakeet")))]
        "malayalam-combo" => {
            return Err("Malayalam fast + accurate needs --features parakeet,indic-transcribe".into());
        }
        #[cfg(not(feature = "indic-transcribe"))]
        "malayalam-it" => {
            return Err("Indic-Transcribe support not compiled. Rebuild with --features indic-transcribe".into());
        }
        #[cfg(not(feature = "parakeet"))]
        "parakeet" | "malayalam" => {
            return Err(
                "Parakeet support not compiled. Rebuild with --features parakeet".into(),
            );
        }
        #[cfg(not(feature = "whisper"))]
        "whisper" => {
            return Err(
                "Whisper support not compiled. Rebuild with --features whisper".into(),
            );
        }
        _ => {
            // Deepgram (default)
            let resolved_api_key = if api_key.is_empty() {
                std::env::var("DEEPGRAM_API_KEY").unwrap_or_default()
            } else {
                api_key
            };

            if resolved_api_key.is_empty() {
                return Err(
                    "No Deepgram API key provided. Set it in Settings or via DEEPGRAM_API_KEY env var."
                        .into(),
                );
            }

            // Never log key material: this file is exported by users for
            // support, and a prefix is still a prefix of a secret.
            log::info!(
                "Starting Deepgram transcription: api_key={}, device_id={device_id:?}, gain={gain:?}",
                if resolved_api_key.is_empty() { "missing" } else { "set" }
            );

            let stt_config = SttConfig {
                api_key: resolved_api_key,
                model: "nova-3".to_string(),
                sample_rate: 16_000,
                encoding: "linear16".to_string(),
                language: None,
            };

            Box::new(DeepgramClient::new(stt_config))
        }
    };

    let stt_provider: Arc<dyn SttProvider> = Arc::from(stt_provider);
    let stt_active = {
        let mut app_state = state.lock().map_err(|e| e.to_string())?;
        if app_state.stt_active.load(Ordering::SeqCst) {
            return Err("Transcription is already running".into());
        }
        app_state.stt_active = Arc::new(AtomicBool::new(true));
        app_state.stt_provider = Some(stt_provider.clone());
        app_state.stt_active.clone()
    };

    with_reading(&app, rhema_detection::ReadAlong::restart);
    if let Ok(mut passage) = PASSAGE.lock() {
        passage.restart();
    }

    // ── 3. Prepare channels ─────────────────────────────────────────────
    let (audio_send_tx, audio_send_rx) = crossbeam_channel::bounded::<Vec<i16>>(WAITING_SOUND);

    // ── 4. Spawn the audio-capture + fan-out thread ─────────────────────
    // cpal's `Stream` (inside `AudioCapture`) is !Send, so we must create
    // and drop it on the same thread. This thread:
    //   a) starts the cpal capture
    //   b) reads AudioFrames
    //   c) computes levels → emits audio_level events
    //   d) forwards samples to STT provider via crossbeam
    let gain_val = gain.unwrap_or(1.0).clamp(0.0, 2.0);
    let fan_active = stt_active.clone();
    let fan_app = app.clone();

    std::thread::Builder::new()
        .name("audio-fanout".into())
        .spawn(move || {
            // Watchdog flag — set by cpal's stream-error callback when the OS
            // device vanishes. The outer loop polls this (and frame silence)
            // to detect loss and rebuild the capture once the device returns.
            let device_lost = Arc::new(AtomicBool::new(false));
            let mut frame_count: u64 = 0;
            let mut announced_lost = false;
            let mut sound_lost: u64 = 0;
            let _awake = KeepAwake::new();

            // Outer loop: rebuild `AudioCapture` whenever the device is lost
            // and reappears. Exits only when `fan_active` is cleared by
            // `stop_transcription`.
            'outer: loop {
                if !fan_active.load(Ordering::SeqCst) {
                    break 'outer;
                }

                let config = AudioConfig {
                    device_id: device_id.clone(),
                    sample_rate: 16_000,
                    gain: gain_val,
                };

                let (audio_tx, audio_rx) = crossbeam_channel::bounded::<AudioFrame>(500);
                device_lost.store(false, Ordering::SeqCst);

                let capture = match rhema_audio::capture::start(
                    config,
                    audio_tx,
                    device_lost.clone(),
                ) {
                    Ok(c) => {
                        if announced_lost {
                            log::info!("[AUDIO] Source recovered — capture rebuilt");
                            let _ = fan_app.emit(EVENT_AUDIO_SOURCE_RECOVERED, ());
                            announced_lost = false;
                        }
                        c
                    }
                    Err(e) => {
                        if !announced_lost {
                            log::warn!(
                                "[AUDIO] Source unavailable: {e} — waiting for reconnect"
                            );
                            let _ = fan_app.emit(EVENT_AUDIO_SOURCE_LOST, ());
                            announced_lost = true;
                            // Drop level meter to zero so UI reflects the gap.
                            ui_updates::send_silence(&fan_app);
                        }
                        std::thread::sleep(Duration::from_millis(750));
                        continue 'outer;
                    }
                };

                log::info!("Audio capture started on fanout thread");

                let mut last_frame_at = Instant::now();
                let mut output_checked_at = Instant::now();

                // Inner loop: pump frames until loss is detected or stop is requested.
                loop {
                    if !fan_active.load(Ordering::SeqCst) {
                        capture.stop();
                        break 'outer;
                    }

                    // Loss signal #1: cpal's err_fn fired.
                    // Loss signal #2: no frames for >2s (some platforms silently
                    // stop delivering rather than calling err_fn).
                    if device_lost.load(Ordering::SeqCst)
                        || last_frame_at.elapsed() > Duration::from_secs(2)
                    {
                        log::warn!(
                            "[AUDIO] Source lost (err_flag={}, silent_for={:?}) — dropping capture",
                            device_lost.load(Ordering::SeqCst),
                            last_frame_at.elapsed()
                        );
                        if !announced_lost {
                            let _ = fan_app.emit(EVENT_AUDIO_SOURCE_LOST, ());
                            ui_updates::send_silence(&fan_app);
                            announced_lost = true;
                        }
                        break; // drop `capture`, outer loop rebuilds
                    }

                    // Recording the computer's own sound: follow it when it
                    // moves to another output (e.g. a TV is plugged in).
                    if output_checked_at.elapsed() > Duration::from_secs(2) {
                        output_checked_at = Instant::now();
                        if capture.output_moved() {
                            log::info!("[AUDIO] The computer's sound moved — following it");
                            break;
                        }
                    }

                    match audio_rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(frame) => {
                            last_frame_at = Instant::now();
                            frame_count += 1;

                            // (a) Compute the audio level on every 4th frame.
                            if frame_count % 4 == 0 {
                                let level = rhema_audio::meter::compute_level(&frame.samples);
                                ui_updates::send_level(
                                    &fan_app,
                                    AudioLevelPayload {
                                        rms: level.rms,
                                        peak: level.peak,
                                    },
                                );
                            }

                            // (b) Forward all audio to STT provider
                            if let Err(crossbeam_channel::TrySendError::Full(_)) =
                                audio_send_tx.try_send(frame.samples)
                            {
                                if sound_lost % 500 == 0 {
                                    log::warn!("[AUDIO] The speech engine is too far behind: losing sound");
                                }
                                sound_lost += 1;
                            }
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                            // Capture's sender was dropped — fall through to rebuild.
                            break;
                        }
                    }
                }

                // Dropping `capture` stops the cpal stream.
                capture.stop();
            }

            log::info!("Audio capture stopped on fanout thread");
        })
        .map_err(|e| {
            stt_active.store(false, Ordering::SeqCst);
            format!("Failed to spawn audio fanout thread: {e}")
        })?;

    // ── 5. Spawn the STT provider on the tokio runtime ──────────────────
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel::<TranscriptEvent>(64);

    let conn_active = stt_active.clone();
    let provider_log_name = stt_provider.name().to_string();

    // Task A: run the STT provider (Deepgram WS+REST or Whisper local).
    let conn_app = app.clone();
    tauri::async_runtime::spawn(async move {
        let turn = ENGINE_TURN.lock().await;
        let result = if conn_active.load(Ordering::SeqCst) {
            stt_provider.start(audio_send_rx, event_tx).await
        } else {
            Ok(()) // Stopped while waiting for the engine before.
        };
        drop(turn);
        if let Err(e) = &result {
            log::error!("[STT-{provider_log_name}] Provider failed: {e}");
        }
        // Still switched on: nobody pressed Stop, so the window must be told.
        if conn_active.swap(false, Ordering::SeqCst) {
            let _ = conn_app.emit(EVENT_STT_STOPPED, result.err().map(|e| e.to_string()));
        }
        log::info!("[STT-{provider_log_name}] Provider task exited");
    });

    // Task B: consume TranscriptEvents, emit to frontend, run detection
    let evt_active = stt_active.clone();
    let event_app = app.clone();

    // Background detection channel — direct + reading mode + FTS, non-blocking.
    // Carries [`Heard`]: partials get instant direct-reference
    // detection; finals get the full pipeline.
    let (detect_tx, mut detect_rx) = tokio::sync::mpsc::channel::<Heard>(16);

    // Spawn ONE detection worker that runs direct detection first, then the
    // FTS5 pass — sequentially. They used to run concurrently on the same
    // utterance and contended for the single SQLite connection mutex, which
    // pushed direct detection from ~1-2ms to ~18ms. Sequential also lets us
    // skip the FTS pass entirely when the utterance IS a spoken reference:
    // text-searching "Revelation chapter 3 verse 4" only yields junk hits
    // that pollute (and now replace) the semantic detections column.
    //
    // PARTIALS run direct detection only. Measured with the [LAT] timeline:
    // the complete reference text was legible in a Deepgram partial 2.8-5.4s
    // before the final arrived (endpointing holds the segment open while the
    // speaker keeps talking), and the entire post-final pipeline is ~50ms —
    // so finals-only detection made spoken references feel 3-5s slow. Direct
    // detection is ~1-3ms, cheap enough for every changed partial. Reading
    // mode and the FTS pass stay finals-only.
    //
    // Uses spawn_blocking so mutex locks and DB I/O don't starve the tokio
    // runtime (WebSocket readers, event emitters, etc.).
    let det_app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Identical repeated partials are NOT skipped any more: the partial
        // confirmer needs a second partial that reads the reference the same
        // way, and an identical one is exactly that. Skipping it made the
        // verse wait for the final (live test: Exodus 2:3 took 2 s instead of
        // ~0.7 s). Direct detection is cheap enough to run on every partial.
        let early = Arc::new(Mutex::new(rhema_detection::EarlyListener::new()));
        while let Some(heard) = detect_rx.recv().await {
            let app_clone = det_app.clone();
            let early = early.clone();
            let done = tokio::task::spawn_blocking(move || {
                let mut early = early.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let (transcript, is_final, phrase) = match heard {
                    Heard::Text { transcript, is_final, phrase } => (transcript, is_final, phrase),
                    Heard::Ahead { phrase, before, transcript, whole } => {
                        run_early_detection(&app_clone, &mut early, phrase, before.as_deref(), &transcript, whole);
                        return;
                    }
                };
                log::info!(
                    "[LAT] worker start t={} final={is_final} {:?}",
                    epoch_ms(),
                    truncate_safe(&transcript, 40)
                );
                let direct_found = run_direct_detection(&app_clone, &transcript, is_final, &mut early, phrase);
                if !is_final {
                    return;
                }
                // Reading mode must not follow a phrase older than the
                // verse on screen.
                let late = early.is_late(phrase);
                early.finished(phrase);
                if late {
                    return;
                }
                check_reading_mode(&app_clone, &transcript, direct_found);
                if direct_found {
                    log::info!("[DET-SEMANTIC] Skipped — utterance is a spoken reference");
                } else {
                    run_semantic_detection(&app_clone, &transcript);
                }
            })
            .await;
            if let Err(e) = done {
                log::error!("[DET] Looking for verses crashed on this text, starting afresh: {e}");
                start_detection_afresh(&det_app);
            }
        }
    });

    tauri::async_runtime::spawn(async move {
        // The phrase the partials and finals belong to (0: not numbered).
        let mut phrase = 0;
        while let Some(event) = event_rx.recv().await {
            // An engine that failed has already switched itself off.
            if !evt_active.load(Ordering::SeqCst) && !matches!(event, TranscriptEvent::Error(_)) {
                break;
            }

            match event {
                TranscriptEvent::Partial { transcript, .. } => {
                    if !transcript.is_empty() {
                        let t0 = std::time::Instant::now();
                        log::info!("[LAT] partial t={} {:?}", epoch_ms(), truncate_safe(&transcript, 60));
                        ui_updates::send_partial(&event_app, transcript.clone());

                        // Check for translation commands on partials too (cheap string matching)
                        // This makes translation switching feel instant without waiting for speech_final
                        check_translation_command(&event_app, &transcript);

                        // Direct reference detection on partials too: the full
                        // reference is legible seconds before Deepgram issues
                        // the final. Dropped silently if the worker is busy —
                        // the final always follows and re-runs detection.
                        let _ = detect_tx.try_send(Heard::Text {
                            transcript: transcript.clone(),
                            is_final: false,
                            phrase,
                        });
                        log::debug!("[EVT] Partial processed in {:?}", t0.elapsed());
                    }
                }
                TranscriptEvent::Final {
                    transcript,
                    confidence,
                    speech_final: _,
                    ..
                } => {
                    if !transcript.is_empty() {
                        let t0 = std::time::Instant::now();
                        log::info!("[LAT] final t={} {:?}", epoch_ms(), truncate_safe(&transcript, 60));
                        // Emit as permanent transcript segment IMMEDIATELY
                        // (never blocked by detection work)
                        ui_updates::send_final(&event_app, transcript.clone(), confidence);

                        // Check for translation commands (cheap, <1ms, stays inline)
                        check_translation_command(&event_app, &transcript);

                        // Finds the verses in the background. A finished sentence is
                        // never left out: with a full queue this waits its turn.
                        let heard = Heard::Text { transcript: transcript.clone(), is_final: true, phrase };
                        if detect_tx.send(heard).await.is_err() {
                            break;
                        }

                        log::debug!("[EVT] Final processed in {:?} ({:?})", t0.elapsed(), truncate_safe(&transcript, 40));
                    }
                }
                TranscriptEvent::Phrase(n) => phrase = n,
                // Not shown as text: the transcript panel is still on the
                // phrase before.
                TranscriptEvent::PartialAhead { phrase, before, transcript, whole } => {
                    log::info!("[LAT] ahead t={} {:?}", epoch_ms(), truncate_safe(&transcript, 60));
                    let heard = Heard::Ahead { phrase, before, transcript, whole };
                    if whole {
                        // The only look at the end of that phrase: never left out.
                        if detect_tx.send(heard).await.is_err() {
                            break;
                        }
                    } else {
                        let _ = detect_tx.try_send(heard);
                    }
                }
                TranscriptEvent::UtteranceEnd => {}
                TranscriptEvent::SpeechStarted => {
                    let _ = event_app.emit("stt_speech_started", ());
                }
                TranscriptEvent::Error(msg) => {
                    log::error!("[STT] Error: {msg}");
                    let _ = event_app.emit("stt_error", msg);
                }
                TranscriptEvent::Connected => {
                    log::info!("[STT] Connected");
                    let _ = event_app.emit("stt_connected", ());
                }
                TranscriptEvent::Disconnected => {
                    log::warn!("[STT] Disconnected");
                    let _ = event_app.emit("stt_disconnected", ());
                }
            }
        }

        log::info!("Transcript event consumer task exited");
    });

    Ok(())
}

/// After a crash while looking for verses: what the crash left half done is
/// replaced, so the next sentence is looked at as usual. Without this every
/// lock it held would stay broken, and no verse would show until a restart.
fn start_detection_afresh(app: &AppHandle) {
    fn replace<T>(shared: &Mutex<T>, fresh: T) {
        shared.clear_poison();
        *shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = fresh;
    }
    replace(app.state::<Mutex<rhema_detection::DirectDetector>>().inner(), rhema_detection::DirectDetector::new());
    replace(app.state::<Mutex<rhema_detection::DetectionMerger>>().inner(), rhema_detection::DetectionMerger::new());
    replace(app.state::<Mutex<rhema_detection::ReadingMode>>().inner(), rhema_detection::ReadingMode::new());
    replace(&PARTIAL_CONFIRMER, rhema_detection::PartialConfirmer::new());
    replace(&ML_QUOTES, rhema_detection::MalayalamQuotes::new());
    // The passage is worth keeping: only its lock is mended.
    PASSAGE.clear_poison();
    READ_ALONG.clear_poison();
    app.state::<Mutex<AppState>>().clear_poison();
}

/// What the detection worker is given.
enum Heard {
    Text { transcript: String, is_final: bool, phrase: u64 },
    /// A preview of a phrase while the one before it is still being written.
    Ahead { phrase: u64, before: Option<String>, transcript: String, whole: bool },
}

/// Looks for a verse in a preview that runs ahead of the finished text.
/// Leaves the main detector alone: it is still on the phrase before.
fn run_early_detection(
    app: &AppHandle,
    early: &mut rhema_detection::EarlyListener,
    phrase: u64,
    before: Option<&str>,
    transcript: &str,
    whole: bool,
) {
    let t0 = std::time::Instant::now();
    if early.is_late(phrase) {
        // Something said later is on screen already.
        return;
    }
    if let Ok(mut passage) = PASSAGE.lock() {
        passage.begin(phrase, transcript, t0);
    }
    let refs = early.hear(phrase, before, transcript, whole);
    let before_known = before.is_some();
    let before = before.unwrap_or_default();
    let named: Vec<_> = refs.iter().map(|r| r.verse_ref.clone()).collect();
    let look = Look::Early { before, whole };
    let next = verse_read_next(app, transcript, phrase, !refs.is_empty(), look);
    let by_words = refs.is_empty();
    let mut found = with_verse_read_out(app, transcript, look, refs);
    if by_words {
        without_verses_left(app, &mut found);
    }
    if let Some(next) = next {
        found = vec![next];
    }
    // A bare verse number may belong to a chapter named in a phrase not heard.
    if found.is_empty() && before_known {
        found.extend(verse_of_passage(app, transcript, look, phrase));
    }
    if let Some(v) = found.iter().map(|d| &d.verse_ref).find(|v| !named.contains(v)) {
        early.note_read_out(phrase, (v.book_number, v.chapter, v.verse_start));
    }
    if found.is_empty() {
        return;
    }
    log::info!("[EARLY] verse found while the phrase before is still being written");
    early.note_shown(phrase, &found);
    emit_direct(app, found, transcript, t0);
}

/// Run direct (regex/pattern) detection only. Instant, no ONNX.
/// Uses SEPARATE Mutex<DirectDetector> and Mutex<DetectionMerger> so it
/// never blocks on the semantic worker, and cooldown state persists across calls.
/// Returns true if high-confidence results were found (>= 0.90).
#[expect(clippy::similar_names, reason = "merger and merged are naturally named")]
/// Holds back references from partial transcripts until a second partial
/// agrees (see `PartialConfirmer`).
static PARTIAL_CONFIRMER: Mutex<rhema_detection::PartialConfirmer> =
    Mutex::new(rhema_detection::PartialConfirmer::new());

/// A Malayalam chapter and verse was heard with its book lost: hand the
/// detector the Malayalam (ML1910) text of that verse in each candidate book,
/// so it can show the verse if the preacher reads it out.
fn resolve_bookless(
    app: &AppHandle,
    req: &rhema_detection::BooklessRequest,
) -> Vec<rhema_detection::Detection> {
    use rhema_detection::DirectDetector;

    let texts: Vec<(i32, String)> = {
        let app_managed: State<'_, Mutex<AppState>> = app.state();
        let Ok(app_state) = app_managed.lock() else {
            return Vec::new();
        };
        let Some(db) = app_state.bible_db.as_ref() else {
            return Vec::new();
        };
        let Some(tid) = db.list_translations().ok().and_then(|ts| {
            ts.iter()
                .find(|t| t.abbreviation.eq_ignore_ascii_case("ML1910"))
                .or_else(|| ts.iter().find(|t| t.language == "ml"))
                .map(|t| t.id)
        }) else {
            log::info!("[BOOKLESS] no Malayalam Bible installed");
            return Vec::new();
        };
        req.books
            .iter()
            .filter_map(|&b| {
                db.get_verse(tid, b, req.chapter, req.verse)
                    .ok()
                    .flatten()
                    .map(|v| (b, v.text))
            })
            .collect()
    };
    log::info!(
        "[BOOKLESS] {}:{} book not heard, checking {} books",
        req.chapter,
        req.verse,
        texts.len()
    );
    let detector_state: State<'_, Mutex<DirectDetector>> = app.state();
    let Ok(mut detector) = detector_state.lock() else {
        return Vec::new();
    };
    detector.supply_bookless_texts(req.chapter, req.verse, texts)
}

fn run_direct_detection(
    app: &AppHandle,
    transcript: &str,
    is_final: bool,
    early: &mut rhema_detection::EarlyListener,
    phrase: u64,
) -> bool {
    use rhema_detection::DirectDetector;

    let t0 = std::time::Instant::now();
    let detector_state: State<'_, Mutex<DirectDetector>> = app.state();
    let mut detector = match detector_state.lock() {
        Ok(d) => d,
        Err(e) => {
            log::error!("Failed to lock DirectDetector: {e}");
            return false;
        }
    };
    if let Some((book, chapter, verse)) = early.take_read_out(phrase) {
        // On screen already; "the next verse" goes on from it.
        let _ = detector.note_read_out(book, chapter, verse, "", 0.88);
    }
    if let Ok(mut passage) = PASSAGE.lock() {
        passage.begin(phrase, transcript, t0);
        // A preview has shown "the next verse" already: this is the same one.
        if let Some((book, chapter, verse)) = passage.go_on_from(phrase, transcript) {
            detector.go_on_from(book, chapter, verse);
        }
    }
    let mut direct_results = detector.detect_utterance(transcript, is_final);
    let settled = detector.settled().to_vec();
    let bookless = detector.take_bookless_request();
    let missing = detector.missing().filter(|_| is_final);
    drop(detector); // Release immediately
    if let Some(req) = bookless {
        direct_results.extend(resolve_bookless(app, &req));
    }
    // Also a reference in a preview that still waits for a second look.
    let named = !direct_results.is_empty();
    let direct_results = match PARTIAL_CONFIRMER.lock() {
        Ok(mut c) => c.filter_settled(direct_results, is_final, &settled),
        Err(_) => direct_results,
    };

    // A phrase older than the verse on screen must not move the reading back.
    let late = early.is_late(phrase);
    let reading = ML_QUOTES.lock().ok().and_then(|q| q.current());
    let next = verse_read_next(app, transcript, phrase, named || late, Look::Main { is_final });
    let mut direct_results = with_verse_read_out(app, transcript, Look::Main { is_final }, direct_results);
    if !named {
        without_verses_left(app, &mut direct_results);
    }
    if let Some(next) = next {
        direct_results = vec![next];
    }
    if !late && !named && direct_results.is_empty() {
        direct_results.extend(verse_of_passage(app, transcript, Look::Main { is_final }, phrase));
    }
    if late {
        if let Ok(mut quotes) = ML_QUOTES.lock() {
            quotes.set_current(reading);
        }
    }
    early.keep_newest_on_screen(phrase, &mut direct_results);
    if let Some(verse) = missing.filter(|_| direct_results.is_empty()) {
        tell_verse_missing(app, verse);
    }
    emit_direct(app, direct_results, transcript, t0)
}

/// A verse was clearly named that is in no Bible, such as John 3:50.
#[derive(Clone, serde::Serialize)]
struct VerseMissing {
    book_number: i32,
    book_name: &'static str,
    chapter: i32,
    verse: i32,
    /// `None` when the book has no such chapter.
    last_verse: Option<i32>,
    last_chapter: i32,
}

/// Lets the operator know why nothing shows. The big screen stays as it is.
fn tell_verse_missing(app: &AppHandle, (book_number, chapter, verse): (i32, i32, i32)) {
    use rhema_detection::direct::{books::BOOKS, versification};

    let Some(book) = BOOKS.iter().find(|b| b.number == book_number) else { return };
    let Some(last_chapter) = versification::last_chapter(book_number) else { return };
    let last_verse = versification::max_verse(book_number, chapter);
    log::info!("[MISSING] {} {chapter}:{verse} does not exist", book.name);
    let _ = app.emit(
        EVENT_VERSE_MISSING,
        VerseMissing { book_number, book_name: book.name, chapter, verse, last_verse, last_chapter },
    );
}

/// Sends the verses found to the screen. Returns true if one of them has
/// high confidence.
fn emit_direct(
    app: &AppHandle,
    direct_results: Vec<rhema_detection::Detection>,
    transcript: &str,
    t0: std::time::Instant,
) -> bool {
    use rhema_detection::DetectionMerger;

    if direct_results.is_empty() {
        return false;
    }

    if let Ok(mut passage) = PASSAGE.lock() {
        for r in direct_results.iter().map(|d| &d.verse_ref).filter(|r| r.book_number > 0 && r.chapter > 0) {
            passage.note_shown((r.book_number, r.chapter, r.verse_start), t0);
        }
    }

    // Suggestions are not on screen.
    let on_screen = |d: &&rhema_detection::Detection| {
        !d.is_chapter_only && !matches!(d.source, rhema_detection::DetectionSource::Semantic { .. })
    };
    if let Some(v) = direct_results.iter().rfind(on_screen).map(|d| &d.verse_ref) {
        // English readings are followed by reading mode.
        let malayalam = transcript.chars().any(|c| ('\u{0D00}'..='\u{0D7F}').contains(&c));
        let last = v.verse_end.filter(|_| malayalam);
        with_reading(app, |r| r.note_shown((v.book_number, v.chapter, v.verse_start), last, t0));
    }

    // Check if any result has high confidence before merging
    let has_high_confidence = direct_results.iter().any(|d| d.confidence >= 0.90);

    // Merge using the managed merger (persists cooldown state across calls,
    // preventing duplicate emissions when running on both partials and finals)
    let merger_state: State<'_, Mutex<DetectionMerger>> = app.state();
    let mut merger = match merger_state.lock() {
        Ok(m) => m,
        Err(e) => {
            log::error!("Failed to lock DetectionMerger: {e}");
            return false;
        }
    };
    let merged = merger.merge(direct_results, vec![]);
    drop(merger);
    if merged.is_empty() {
        return false;
    }

    // Resolve verse info from DB (needs AppState, but only briefly for DB lookup).
    // Blocking lock is OK — we're inside spawn_blocking. Emitting detections
    // without verse text (the old try_lock fallback) left auto-queued items
    // with an empty text field (issue #103).
    let app_managed: State<'_, Mutex<AppState>> = app.state();
    let app_state = match app_managed.lock() {
        Ok(s) => s,
        Err(e) => {
            log::error!("[DET-DIRECT] Failed to lock AppState for verse resolution: {e}");
            return false;
        }
    };
    let mut results: Vec<super::detection::DetectionResult> = merged
        .iter()
        .map(|m| super::detection::to_result(&app_state, m))
        .collect();

    // Backstop for issue #141: the detector validates against union-max verse
    // counts across all translations, so a verse can still be missing from
    // the *active* translation and the KJV. Never emit a detection with no text.
    if app_state.bible_db.is_some() {
        results.retain(|r| {
            if r.verse_text.is_empty() {
                log::warn!(
                    "[DET-DIRECT] Dropping {} — verse not found in this Bible or the KJV",
                    r.verse_ref
                );
                false
            } else {
                true
            }
        });
    }

    for r in &results {
        log::info!("[DET-DIRECT] Found: {} ({:.0}%)", r.verse_ref, r.confidence * 100.0);
    }
    drop(app_state);
    if results.is_empty() {
        return false;
    }
    log::info!(
        "[LAT] emit verse_detections t={} src=direct n={} first={:?}",
        epoch_ms(),
        results.len(),
        results.first().map_or("", |r| r.verse_ref.as_str())
    );
    let _ = app.emit("verse_detections", &results);
    // Tell Whisper which passage the sermon is on, so follow-ups
    // ("verse twenty nine") are heard correctly.
    #[cfg(feature = "whisper")]
    if let Some(r) = results.first() {
        rhema_stt::whisper::set_context_hint(&r.verse_ref);
    }
    log::info!("[DET-DIRECT] Detection took {:?} for {:?}", t0.elapsed(), truncate_safe(transcript, 50));
    has_high_confidence
}

/// Run FTS5-only detection. ONNX/vector pipeline is skipped for speed.
/// FTS5 phrase match finds exact scripture quotes; direct detection handles
/// verse references; ONNX can be re-enabled later with parallelized vector search.
/// Fewest words a sentence needs before Chorus looks for it as a quoted
/// verse. Short sentences ("Okay", "No", "Send love") match dozens of
/// verses by chance; in the owner's live test every such guess was noise.
const QUOTE_MIN_WORDS: usize = 5;

/// The Malayalam Bible (ML1910) by sound outline, built on first use
/// (about half a second). Tried again later if no Malayalam Bible is
/// installed yet.
static ML_VERSE_INDEX: std::sync::OnceLock<rhema_detection::MalayalamVerseIndex> =
    std::sync::OnceLock::new();

fn ml_verse_index(app: &AppHandle) -> Option<&'static rhema_detection::MalayalamVerseIndex> {
    if let Some(index) = ML_VERSE_INDEX.get() {
        return Some(index);
    }
    let t0 = std::time::Instant::now();
    let verses = {
        let managed: State<'_, Mutex<AppState>> = app.state();
        // Reads the whole Bible: not while holding the lock the window needs.
        let db = managed.lock().ok()?.search_db.clone()?;
        let ts = db.list_translations().ok()?;
        let tid = ts
            .iter()
            .find(|t| t.abbreviation.eq_ignore_ascii_case("ML1910"))
            .or_else(|| ts.iter().find(|t| t.language == "ml"))?
            .id;
        db.load_translation_verses_for_search(tid).ok()?
    };
    let index = rhema_detection::MalayalamVerseIndex::new(
        verses.into_iter().map(|v| (v.book_number, v.chapter, v.verse, v.text)),
    );
    if index.is_empty() {
        return None;
    }
    log::info!("[ML-QUOTE] indexed {} verses in {:?}", index.len(), t0.elapsed());
    Some(ML_VERSE_INDEX.get_or_init(|| index))
}

/// Malayalam verses recognised by their wording while they are read out.
static ML_QUOTES: Mutex<rhema_detection::MalayalamQuotes> = Mutex::new(rhema_detection::MalayalamQuotes::new());

/// The passage the sermon is about.
static PASSAGE: Mutex<rhema_detection::Passage> = Mutex::new(rhema_detection::Passage::new());

/// Someone reading a passage aloud, verse after verse.
static READ_ALONG: Mutex<rhema_detection::ReadAlong> = Mutex::new(rhema_detection::ReadAlong::new());

/// Uses the reading and tells the window when it switched itself on or off.
fn with_reading<T>(app: &AppHandle, use_it: impl FnOnce(&mut rhema_detection::ReadAlong) -> T) -> Option<T> {
    let mut reading = READ_ALONG.lock().ok()?;
    let before = reading.is_on();
    let result = use_it(&mut reading);
    let on = reading.is_on();
    drop(reading);
    if on != before {
        log::info!("[READ-ALONG] {}", if on { "on" } else { "off" });
        let _ = app.emit(EVENT_READ_ALONG, on);
    }
    Some(result)
}

/// The operator's "Reading" button.
#[tauri::command(async)]
pub fn set_read_along(app: AppHandle, on: bool) {
    with_reading(&app, |r| r.switch(on, std::time::Instant::now()));
}

/// The next verse of a passage being read aloud, once the one on screen was
/// read to its end. `named`: the text holds a reference, which goes first.
fn verse_read_next(
    app: &AppHandle,
    transcript: &str,
    phrase: u64,
    named: bool,
    look: Look<'_>,
) -> Option<rhema_detection::Detection> {
    /// Counts the phrases of engines that don't number them.
    static UNNUMBERED: AtomicU64 = AtomicU64::new(1);

    let index = ml_verse_index(app)?;
    let now = std::time::Instant::now();
    let phrase = match (phrase, look) {
        (0, Look::Main { is_final: true }) => UNNUMBERED.fetch_add(1, Ordering::Relaxed),
        (0, _) => UNNUMBERED.load(Ordering::Relaxed),
        _ => phrase,
    };
    let (book, chapter, verse) = with_reading(app, |r| {
        r.hear(phrase, transcript, now);
        if named { None } else { r.next(index, now) }
    })??;
    log::info!("[READ-ALONG] read to the end, going on to book {book} {chapter}:{verse}");
    if let Ok(mut quotes) = ML_QUOTES.lock() {
        quotes.note_reference(book, chapter, verse, now);
    }
    if matches!(look, Look::Early { .. }) {
        // The main detector is still on the phrase before.
        let mut apart = rhema_detection::DirectDetector::new();
        return Some(apart.note_read_out(book, chapter, verse, transcript, 0.88));
    }
    let detector: State<'_, Mutex<rhema_detection::DirectDetector>> = app.state();
    let mut detector = detector.lock().ok()?;
    Some(detector.note_read_out(book, chapter, verse, transcript, 0.88))
}

/// Takes out verses found by their words that the reader has just left.
fn without_verses_left(app: &AppHandle, found: &mut Vec<rhema_detection::Detection>) {
    let now = std::time::Instant::now();
    with_reading(app, |r| {
        found.retain(|d| !r.just_left((d.verse_ref.book_number, d.verse_ref.chapter, d.verse_ref.verse_start), now));
    });
}

/// A verse was put on the screen by hand: "the third verse", "the next
/// verse" and words read out go on from there.
#[tauri::command(async)]
pub fn note_picked_verse(app: AppHandle, book_number: i32, chapter: i32, verse: i32) {
    let now = std::time::Instant::now();
    log::info!("[PASSAGE] picked by hand: book {book_number} {chapter}:{verse}");
    if let Ok(mut passage) = PASSAGE.lock() {
        passage.note_picked((book_number, chapter, verse), now);
    }
    with_reading(&app, |r| r.note_picked((book_number, chapter, verse), now));
    if let Ok(mut quotes) = ML_QUOTES.lock() {
        quotes.note_reference(book_number, chapter, verse, now);
    }
    let detector: State<'_, Mutex<rhema_detection::DirectDetector>> = app.state();
    if let Ok(mut detector) = detector.lock() {
        let _ = detector.note_read_out(book_number, chapter, verse, "", 0.88);
    };
}

/// The passages the preacher is going to use, typed in before the service, as
/// (book, chapter); chapter 0 is the whole book. Replaces the earlier ones.
#[tauri::command(async)]
pub fn set_planned_passages(passages: Vec<(i32, i32)>) {
    log::info!("[PASSAGE] planned: {passages:?}");
    if let Ok(mut passage) = PASSAGE.lock() {
        passage.plan(&passages);
    }
}

/// The verse of the sermon's passage meant by a phrase in which nothing else
/// was found: "the third verse", or a few of its words.
fn verse_of_passage(
    app: &AppHandle,
    transcript: &str,
    look: Look<'_>,
    phrase: u64,
) -> Option<rhema_detection::Detection> {
    let index = ml_verse_index(app)?;
    let now = std::time::Instant::now();
    let m = {
        let mut passage = PASSAGE.lock().ok()?;
        match look {
            Look::Main { is_final: true } => passage.hear(index, transcript, now),
            Look::Main { is_final: false } => passage.hear_preview(index, phrase, None, transcript, false, now),
            Look::Early { before, whole } => {
                passage.hear_preview(index, phrase, Some(before), transcript, whole, now)
            }
        }
    }?;
    log::info!(
        "[PASSAGE] book {} {}:{} (said {:.2}, verse {:.2}) final={}",
        m.book,
        m.chapter,
        m.verse,
        m.spoken_share,
        m.verse_share,
        matches!(look, Look::Main { is_final: true })
    );
    if let Ok(mut quotes) = ML_QUOTES.lock() {
        quotes.note_reference(m.book, m.chapter, m.verse, now);
    }
    if matches!(look, Look::Early { .. }) {
        // The main detector is still on the phrase before.
        let mut apart = rhema_detection::DirectDetector::new();
        return Some(apart.note_read_out(m.book, m.chapter, m.verse, transcript, 0.88));
    }
    let detector: State<'_, Mutex<rhema_detection::DirectDetector>> = app.state();
    let mut detector = detector.lock().ok()?;
    Some(detector.note_read_out(m.book, m.chapter, m.verse, transcript, 0.88))
}

/// Which text a verse is looked for in.
#[derive(Clone, Copy)]
enum Look<'a> {
    Main { is_final: bool },
    /// A preview running ahead; `before` previews the phrase before it.
    /// `whole`: the phrase is over and this is all of it.
    Early { before: &'a str, whole: bool },
}

/// Adds the Malayalam verse being read out, if any, to the references
/// found. It goes to the screen like a spoken reference: across all live
/// tests this matching never picked a wrong verse.
fn with_verse_read_out(
    app: &AppHandle,
    transcript: &str,
    look: Look<'_>,
    refs: Vec<rhema_detection::Detection>,
) -> Vec<rhema_detection::Detection> {
    if !transcript.chars().any(|c| ('\u{0D00}'..='\u{0D7F}').contains(&c)) {
        return refs;
    }
    let Some(index) = ml_verse_index(app) else {
        return refs;
    };
    let now = std::time::Instant::now();
    let found = ML_QUOTES.lock().ok().and_then(|mut q| match look {
        Look::Main { is_final } => q.hear(index, transcript, is_final, now),
        Look::Early { before, .. } => q.hear_early(index, before, transcript, now),
    });
    let Some(m) = found else {
        // Already shown from its wording; a late misreading of its
        // reference must not replace it.
        let Ok(mut quotes) = ML_QUOTES.lock() else {
            return refs;
        };
        let refs: Vec<_> = refs
            .into_iter()
            .filter(|r| {
                let v = &r.verse_ref;
                !quotes.contradicts(v.book_number, v.chapter, v.verse_start, now)
            })
            .collect();
        if let Some(r) = refs.iter().rfind(|r| !r.is_chapter_only) {
            // The reading may go on to the verse after it.
            quotes.note_reference(r.verse_ref.book_number, r.verse_ref.chapter, r.verse_ref.verse_start, now);
        }
        return refs;
    };
    // A spoken reference wins, unless it has the same verse number: then
    // its book or chapter was misheard ("Luke 8:24" for Matthew 7:24).
    if !refs.is_empty() && !refs.iter().any(|r| r.verse_ref.verse_start == m.verse) {
        return refs;
    }
    let is_final = matches!(look, Look::Main { is_final: true });
    log::info!(
        "[ML-QUOTE] read out: book {} {}:{} (said {:.2}, verse {:.2}) final={is_final}",
        m.book,
        m.chapter,
        m.verse,
        m.spoken_share,
        m.verse_share
    );
    if matches!(look, Look::Early { .. }) {
        let mut apart = rhema_detection::DirectDetector::new();
        return vec![apart.note_read_out(m.book, m.chapter, m.verse, transcript, 0.88)];
    }
    let detector_state: State<'_, Mutex<rhema_detection::DirectDetector>> = app.state();
    let Ok(mut detector) = detector_state.lock() else {
        return refs;
    };
    vec![detector.note_read_out(m.book, m.chapter, m.verse, transcript, 0.88)]
}

fn run_semantic_detection(app: &AppHandle, transcript: &str) {
    let t0 = std::time::Instant::now();
    let words = transcript.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count();
    if words < QUOTE_MIN_WORDS {
        log::info!("[DET-SEMANTIC] Skipped — only {words} words");
        return;
    }
    log::info!("[DET-SEMANTIC] Running on: {:?}", truncate_safe(transcript, 80));
    if transcript.chars().any(|c| ('\u{0D00}'..='\u{0D7F}').contains(&c)) {
        // Quote search covers English Bibles only; Malayalam verses read
        // out are found in run_direct_detection.
        return;
    }

    // FTS5 BM25 phrase search (~5ms)
    let fts_results = {
        let managed: State<'_, Mutex<AppState>> = app.state();
        let Ok(app_state) = managed.lock() else {
            log::error!("Failed to lock AppState for FTS5");
            return;
        };
        let db = app_state.search_db.clone();
        drop(app_state);
        db.and_then(|db| db.search_verses_bm25(transcript, 10).ok())
    };

    let Some(fts) = fts_results else {
        log::info!("[DET-SEMANTIC] No FTS5 results");
        return;
    };
    // Only verses that contain the spoken words as an exact phrase: the
    // looser "some of these words" matches were random verses in live use.
    let fts: Vec<_> = fts.into_iter().filter(|hit| hit.phrase_match).collect();
    if fts.is_empty() {
        log::info!("[DET-SEMANTIC] No exact quote found");
        return;
    }

    // Build results directly from FTS5 hits — no ONNX, no vector search.
    // Resolve verse text from DB for each FTS5 hit.
    let managed: State<'_, Mutex<AppState>> = app.state();
    let Ok(app_state) = managed.lock() else {
        log::error!("Failed to lock AppState for verse resolution");
        return;
    };

    use rhema_detection::fusion::{FTS5_RANK0_CONFIDENCE, FTS5_CONFIDENCE_DECAY, FTS5_MIN_CONFIDENCE};

    let results: Vec<super::detection::DetectionResult> = fts
        .iter()
        .enumerate()
        .filter_map(|(rank, hit)| {
            #[expect(clippy::cast_precision_loss, reason = "rank is small")]
            let confidence = FTS5_RANK0_CONFIDENCE - (rank as f64 * FTS5_CONFIDENCE_DECAY);
            if confidence < FTS5_MIN_CONFIDENCE {
                return None;
            }

            // Resolve verse text from active translation
            let verse_text = app_state.bible_db.as_ref()
                .and_then(|db| {
                    db.get_verse(
                        app_state.active_translation_id,
                        hit.book_number,
                        hit.chapter,
                        hit.verse,
                    ).ok().flatten()
                })
                .map(|v| v.text)
                .unwrap_or_default();

            Some(super::detection::DetectionResult {
                verse_ref: format!("{} {}:{}", hit.book_name, hit.chapter, hit.verse),
                verse_text,
                book_name: hit.book_name.clone(),
                book_number: hit.book_number,
                chapter: hit.chapter,
                verse: hit.verse,
                confidence,
                source: "semantic".to_string(),
                auto_queued: false,
                transcript_snippet: truncate_safe(transcript, 100).to_string(),
                is_chapter_only: false,
            })
        })
        .collect();

    if results.is_empty() {
        log::info!("[DET-SEMANTIC] No detections");
        return;
    }

    for r in &results {
        log::info!(
            "[DET-SEMANTIC] Found: {} ({:.0}% {}) auto_q={}",
            r.verse_ref, r.confidence * 100.0, r.source, r.auto_queued
        );
    }
    drop(app_state);
    log::info!(
        "[LAT] emit verse_detections t={} src=semantic n={} first={:?}",
        epoch_ms(),
        results.len(),
        results.first().map_or("", |r| r.verse_ref.as_str())
    );
    let _ = app.emit("verse_detections", &results);
    log::info!("[DET-SEMANTIC] Total: {:?}", t0.elapsed());
}

/// Check reading mode: if active, test transcript against expected verse.
/// If direct detection just found a new verse, start/restart reading mode.
/// Returns `true` when reading mode handled the transcript (suppresses semantic).
#[expect(clippy::too_many_lines, reason = "sequential state-machine logic is clearer in one flow")]
fn check_reading_mode(app: &AppHandle, transcript: &str, direct_found: bool) -> bool {
    use rhema_detection::ReadingMode;

    // If direct detection found a verse, consider starting/restarting reading mode.
    // BUT: if reading mode is already active on a book/chapter, do NOT restart
    // on a different book — false positives from bare numbers (e.g., "verse 5"
    // getting matched as "Job 3:5") would hijack the reading session.
    if direct_found {
        let verse_info = {
            let detector_state: State<'_, Mutex<rhema_detection::DirectDetector>> = app.state();
            let Ok(detector) = detector_state.lock() else { return false };
            detector.recent_detections().front().cloned()
        };

        if let Some(recent) = verse_info {
            // Get the confidence of the detection to distinguish explicit refs from false positives
            let detection_confidence = {
                let detector_state: State<'_, Mutex<rhema_detection::DirectDetector>> = app.state();
                detector_state.lock().ok()
                    .and_then(|d| d.recent_detections().front().map(|_| 0.95)) // Direct detections are always high confidence
                    .unwrap_or(0.0)
            };

            let should_start = {
                let rm_managed: &Mutex<ReadingMode> = app.state::<Mutex<ReadingMode>>().inner();
                match rm_managed.lock() {
                    Ok(rm) => {
                        if !rm.is_active() && !rm.has_verses() {
                            true // Not active, no verses loaded — start fresh
                        } else if !rm.is_active() && rm.has_verses() {
                            // Paused — restart on any new explicit reference
                            true
                        } else if rm.current_book() == recent.book_number
                            && rm.current_chapter() == recent.chapter {
                            false // Same book+chapter — already tracking this
                        } else if rm.current_book() != recent.book_number
                            && detection_confidence >= 0.90 {
                            // Different book with high confidence — explicit new reference
                            // (e.g., "John 1:1" after reading Exodus). Restart.
                            true
                        } else if rm.current_book() == recent.book_number {
                            // Same book, different chapter — natural progression
                            true
                        } else {
                            // Different book, low confidence — likely false positive
                            false
                        }
                    }
                    Err(_) => false,
                }
            };

            if should_start {
                let chapter_data = {
                    let t_db = std::time::Instant::now();
                    let app_managed: State<'_, Mutex<crate::state::AppState>> = app.state();
                    // Blocking lock is OK — we're inside spawn_blocking, not on the async runtime.
                    let Ok(app_state) = app_managed.lock() else {
                        log::error!("[READING] AppState lock poisoned");
                        return false;
                    };
                    let result = match &app_state.bible_db {
                        Some(db) => db.get_chapter(app_state.active_translation_id, recent.book_number, recent.chapter).ok(),
                        None => None,
                    };
                    log::info!("[READING] get_chapter took {:?}", t_db.elapsed());
                    result
                };

                if let Some(chapter_verses) = chapter_data {
                    let verses: Vec<(i32, String)> = chapter_verses
                        .into_iter()
                        .map(|v| (v.verse, v.text))
                        .collect();

                    let rm_managed: &Mutex<ReadingMode> = app.state::<Mutex<ReadingMode>>().inner();
                    if let Ok(mut rm) = rm_managed.lock() {
                        rm.start(
                            recent.book_number,
                            &recent.book_name,
                            recent.chapter,
                            recent.verse_start,
                            verses,
                        );

                        // Check if transcript contains "chapter" keyword - if so, expect chapter number next
                        // This handles "Genesis chapter" → pause → "5" → go to chapter 5
                        let lower = transcript.to_lowercase();
                        if lower.contains("chapter") && !lower.contains("next") && !lower.contains("previous") {
                            rm.set_expecting_chapter();
                        }
                    }
                }
            }
        }
    }

    let rm_managed: &Mutex<ReadingMode> = app.state::<Mutex<ReadingMode>>().inner();

    // If the utterance explicitly names a book that differs from the one
    // being read, it's a spoken reference (possibly one direct detection
    // rejected as non-existent), not an in-book navigation command. Reading
    // mode must not reinterpret its numbers against its own book — that's
    // how "Revelation chapter 20 verse 22" while reading Hebrews 12 ended
    // up presenting Hebrews 12:22 (issue #141).
    {
        let rm_book = {
            let Ok(rm) = rm_managed.lock() else { return false };
            if rm.is_active() || rm.has_verses() { rm.current_book() } else { 0 }
        };
        if rm_book != 0 {
            let detector_state: State<'_, Mutex<rhema_detection::DirectDetector>> = app.state();
            let mentioned = match detector_state.lock() {
                Ok(d) => d.mentioned_books(transcript),
                Err(_) => Vec::new(),
            };
            drop(detector_state);
            if !mentioned.is_empty() && !mentioned.contains(&rm_book) {
                log::info!("[READING] Skipping — utterance names a different book than the one being read");
                return false;
            }
        }
    }

    // Check for chapter navigation commands (e.g., "let's go to chapter seven").
    {
        let chapter_change = {
            let Ok(mut rm) = rm_managed.lock() else { return false };
            if !rm.is_active() && !rm.has_verses() {
                None
            } else {
                log::info!("[READING] Checking chapter command for: {:?}", transcript);
                rm.check_chapter_command(transcript)
            }
        };

        if let Some(change) = chapter_change {
            let chapter_data = {
                let t_db = std::time::Instant::now();
                let app_managed: State<'_, Mutex<crate::state::AppState>> = app.state();
                // Blocking lock is OK — we're inside spawn_blocking, not on the async runtime.
                let Ok(app_state) = app_managed.lock() else {
                    log::error!("[READING] AppState lock poisoned (chapter nav)");
                    return false;
                };
                let result = match &app_state.bible_db {
                    Some(db) => db.get_chapter(
                        app_state.active_translation_id,
                        change.book_number,
                        change.new_chapter,
                    ).ok(),
                    None => None,
                };
                log::info!("[READING] get_chapter (nav) took {:?}", t_db.elapsed());
                result
            };

            if let Some(chapter_verses) = chapter_data {
                if !chapter_verses.is_empty() {
                    let start_verse = change.start_verse.unwrap_or(1);

                    // Never navigate to a verse that doesn't exist in the
                    // chapter (e.g. "chapter 12 verse 64") — presenting
                    // verse 1's text under a wrong reference is worse than
                    // ignoring the command (issue #141).
                    let Some(start_verse_text) = chapter_verses
                        .iter()
                        .find(|v| v.verse == start_verse)
                        .map(|v| v.text.clone())
                    else {
                        log::warn!(
                            "[READING] Ignoring chapter change — verse {start_verse} not in {} {}",
                            change.book_name,
                            change.new_chapter
                        );
                        return false;
                    };

                    let verses: Vec<(i32, String)> = chapter_verses
                        .into_iter()
                        .map(|v| (v.verse, v.text))
                        .collect();

                    if let Ok(mut rm) = rm_managed.lock() {
                        rm.start(
                            change.book_number,
                            &change.book_name,
                            change.new_chapter,
                            start_verse,
                            verses,
                        );
                    }

                    // Emit the starting verse of the new chapter
                    let reference = format!("{} {}:{}", change.book_name, change.new_chapter, start_verse);
                    let advance = rhema_detection::ReadingAdvance {
                        book_number: change.book_number,
                        book_name: change.book_name.clone(),
                        chapter: change.new_chapter,
                        verse: start_verse,
                        verse_text: start_verse_text.clone(),
                        reference: reference.clone(),
                        confidence: 1.0,
                    };
                    let _ = app.emit("reading_mode_verse", &advance);

                    return true;
                }
            }
        }
    }

    // Check reading mode for verse advancement.
    // Allow check even when paused (has_verses but !active) so "verse N"
    // commands can re-activate reading mode after timeout.
    let advance = {
        let Ok(mut rm) = rm_managed.lock() else { return false };
        if !rm.is_active() && !rm.has_verses() {
            return false;
        }
        rm.check_transcript(transcript)
    };

    if let Some(advance) = advance {
        let _ = app.emit("reading_mode_verse", &advance);
        return true;
    }

    false
}

/// Check for voice translation commands like "read in NIV", "switch to ESV".
fn check_translation_command(app: &AppHandle, transcript: &str) {
    #[derive(serde::Serialize, Clone)]
    struct TranslationSwitch {
        abbreviation: String,
        translation_id: i64,
    }

    let detector_state: State<'_, Mutex<rhema_detection::DirectDetector>> = app.state();
    let Ok(detector) = detector_state.lock() else { return };

    if let Some(abbrev) = detector.detect_translation_command(transcript) {
        drop(detector);

        // Find the translation ID for this abbreviation
        let managed: State<'_, Mutex<AppState>> = app.state();
        let Ok(mut app_state) = managed.try_lock() else { return };

        if let Some(ref db) = app_state.bible_db {
            if let Ok(translations) = db.list_translations() {
                if let Some(t) = translations.iter().find(|t| t.abbreviation == abbrev) {
                    app_state.active_translation_id = t.id;
                    log::info!("[STT] Voice command: switched to {abbrev} (id={})", t.id);
                    drop(app_state);

                    let _ = app.emit("translation_command", TranslationSwitch {
                        abbreviation: abbrev,
                        translation_id: t.id,
                    });
                }
            }
        }
    }
}

/// Stop the transcription pipeline (audio capture + STT provider).
#[tauri::command]
pub fn stop_transcription(
    state: State<'_, Mutex<AppState>>,
) -> Result<(), String> {
    let mut app_state = state.lock().map_err(|e| e.to_string())?;

    if !app_state.stt_active.load(Ordering::Relaxed) {
        return Err("Transcription is not running".into());
    }

    // Setting these flags causes the background threads/tasks to exit.
    app_state.stt_active.store(false, Ordering::SeqCst);
    if let Some(provider) = app_state.stt_provider.take() {
        provider.stop();
    }

    log::info!("Transcription stop requested");
    Ok(())
}

