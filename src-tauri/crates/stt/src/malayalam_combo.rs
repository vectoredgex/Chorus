//! Malayalam with two engines: fast and accurate.
//!
//! While someone speaks, `IndicConformer` (about 0.3 s per look) writes live
//! previews (AI4Bharat's official model when its folder is installed, else
//! the sherpa-onnx conversion), so a reference can reach the screen before the pause. At the
//! pause, Indic-Transcribe (slower, far more accurate) writes the final
//! text, and its reading of the reference is the one that counts: the
//! detector re-reads the utterance from the final.
//!
//! The two run side by side: the quick engine goes on listening while the
//! accurate one writes the phrase before. Previews of that later phrase go
//! out as [`TranscriptEvent::PartialAhead`], so they are never mistaken for
//! part of the phrase still being written.
//!
//! On a slow computer the accurate engine can fall behind a speaker who
//! hardly pauses. No sound is dropped then: the quick engine also takes one
//! look at every finished phrase that has to wait, so a clear reference
//! shows at once, and phrases without any reference are left in its wording
//! until the accurate engine has caught up.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use tokio::sync::mpsc;

use crate::error::SttError;
use crate::indic_transcribe::{keep_loaded, take_or_load, words_of};
use crate::ic_official::IcOfficial;
use crate::parakeet::{load_recognizer_for, model_present_for, transcribe, SherpaModel, MALAYALAM_PARTIALS};
use crate::provider::SttProvider;
use crate::types::TranscriptEvent;
use crate::whisper::{i16_to_f32, level_volume, run_segmenter, Job};

/// What is asked of the quick engine.
trait Quick: Send {
    fn transcribe(&mut self, audio: &[f32]) -> String;
}

/// What is asked of the accurate engine.
trait Accurate {
    /// Writes the sound, calling `on_words` with the text so far.
    fn write(&mut self, audio: &[f32], on_words: &mut dyn FnMut(&str)) -> Result<String, String>;
    /// Writes it again expecting the name of a Bible book, for as long as
    /// `go_on` returns true for the text so far.
    fn write_expecting_book(&mut self, audio: &[f32], go_on: &mut dyn FnMut(&str) -> bool) -> Result<String, String>;
}

impl Accurate for crate::indic_transcribe::IndicTranscribe {
    fn write(&mut self, audio: &[f32], on_words: &mut dyn FnMut(&str)) -> Result<String, String> {
        self.transcribe_with(audio, on_words)
    }

    fn write_expecting_book(&mut self, audio: &[f32], go_on: &mut dyn FnMut(&str) -> bool) -> Result<String, String> {
        self.transcribe_expecting_book(audio, RESCUE_BIAS, go_on)
    }
}

/// The quick engine.
enum Fast {
    Official(IcOfficial),
    Sherpa(sherpa_onnx::OfflineRecognizer),
}

impl Quick for Fast {
    fn transcribe(&mut self, audio: &[f32]) -> String {
        match self {
            Self::Official(m) => m.transcribe(audio).unwrap_or_else(|e| {
                log::warn!("[ML-Combo] fast engine failed: {e}");
                String::new()
            }),
            Self::Sherpa(r) => transcribe(r, audio),
        }
    }
}

/// Live Malayalam transcription: `IndicConformer` previews, Indic-Transcribe finals.
pub struct MalayalamComboProvider {
    fast_dir: PathBuf,
    accurate_dir: PathBuf,
    fast_threads: i32,
    accurate_threads: usize,
    cancelled: Arc<AtomicBool>,
}

impl MalayalamComboProvider {
    pub fn new(fast_dir: PathBuf, accurate_dir: PathBuf, fast_threads: i32, accurate_threads: usize) -> Self {
        Self {
            fast_dir,
            accurate_dir,
            fast_threads: fast_threads.max(1),
            accurate_threads: accurate_threads.max(1),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl std::fmt::Debug for MalayalamComboProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MalayalamComboProvider")
            .field("fast_dir", &self.fast_dir)
            .field("accurate_dir", &self.accurate_dir)
            .finish_non_exhaustive()
    }
}

/// Audio of one phrase, with the phrase's number (from 1, in spoken order).
type Phrase = (u64, Vec<i16>);

/// Sound for the quick engine.
#[derive(Debug, PartialEq, Eq)]
struct Look {
    phrase: u64,
    audio: Vec<i16>,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A phrase as far as it has been spoken.
    SoFar,
    /// The same at a pause: often all of it.
    Pause,
    /// A finished phrase.
    Whole,
}

/// A finished phrase holds this much more silence than the look taken at the
/// pause that ended it (0.7 s against 0.16 s, and a little to spare).
const SILENCE_AFTER_PAUSE: usize = 16_000 * 6 / 10;

/// Which phrases are finished, shared by the two engines.
#[derive(Debug, Default)]
struct Order {
    /// The newest phrase the speaker has finished.
    spoken: u64,
    /// The newest phrase the accurate engine has written.
    written: u64,
    /// The quick engine's previews of phrases not yet written.
    previews: Vec<(u64, String)>,
    /// Its text of whole phrases not yet written.
    whole: Vec<(u64, String)>,
    /// The last preview of the newest written phrase.
    behind: Option<(u64, String)>,
}

impl Order {
    /// The event for a preview of `phrase`, or `None` when it came too late
    /// (its phrase is written).
    fn preview(&mut self, phrase: u64, text: &str, duration_s: f64) -> Option<TranscriptEvent> {
        if phrase <= self.written || text.is_empty() {
            return None;
        }
        // The phrase just before, which may hold the start of a reference.
        let before = self.previews.iter().rfind(|(p, _)| p + 1 == phrase).map(|(_, t)| t.clone());
        if self.previews.len() < 64 {
            self.previews.push((phrase, text.to_string()));
        }
        if phrase == self.written + 1 {
            return Some(TranscriptEvent::Partial { transcript: text.to_string(), words: words_of(text, duration_s) });
        }
        Some(TranscriptEvent::PartialAhead { phrase, before, transcript: text.to_string(), whole: false })
    }

    /// The event for the quick engine's text of a whole phrase. `seen`: it is
    /// that of the look at the pause, not a second opinion.
    fn whole(&mut self, phrase: u64, text: &str, seen: bool) -> Option<TranscriptEvent> {
        if phrase <= self.written {
            return None;
        }
        self.whole.push((phrase, text.to_string()));
        let before = self
            .previews
            .iter()
            .rfind(|(p, _)| p + 1 == phrase)
            .or_else(|| self.behind.as_ref().filter(|(p, _)| p + 1 == phrase))
            .map(|(_, t)| t.clone());
        if !seen {
            self.previews.push((phrase, text.to_string()));
        }
        if text.is_empty() {
            return None;
        }
        Some(TranscriptEvent::PartialAhead { phrase, before, transcript: text.to_string(), whole: true })
    }

    /// The previews of every phrase up to `phrase` not yet written.
    fn previews_until(&self, phrase: u64) -> Vec<String> {
        self.previews.iter().filter(|(p, _)| *p <= phrase).map(|(_, t)| t.clone()).collect()
    }

    fn finish(&mut self, phrase: u64) {
        self.written = self.written.max(phrase);
        if let Some(last) = self.previews.iter().rfind(|(p, _)| *p == phrase) {
            self.behind = Some(last.clone());
        }
        self.whole.retain(|(p, _)| *p > phrase);
        self.previews.retain(|(p, _)| *p > phrase);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Numbers the phrases and hands each piece of audio to its engine.
fn sort_jobs(
    mut jobs: mpsc::Receiver<Job>,
    to_fast: &std_mpsc::Sender<Look>,
    to_accurate: &std_mpsc::Sender<Phrase>,
    order: &Mutex<Order>,
) {
    let mut phrase = 1;
    while let Some(job) = jobs.blocking_recv() {
        // An engine that has stopped needs no more audio.
        let _ = match job {
            Job::Partial(audio) => to_fast.send(Look { phrase, audio, kind: Kind::SoFar }).is_ok(),
            Job::Pause(audio) => to_fast.send(Look { phrase, audio, kind: Kind::Pause }).is_ok(),
            Job::Final(audio) => {
                lock(order).spoken = phrase;
                let _ = to_fast.send(Look { phrase, audio: audio.clone(), kind: Kind::Whole });
                phrase += 1;
                to_accurate.send((phrase - 1, audio)).is_ok()
            }
        };
    }
}

/// Short phrases waiting together are joined up to this length. Longer
/// pieces take the accurate engine more time per second of sound (live test
/// 2026-12-29: 0.6 s at 5 s, 1.05 s at 16 s), so it would never catch up.
const JOIN_MAX_SAMPLES: usize = 16_000 * 10;
/// Silence between joined phrases.
const JOIN_GAP_SAMPLES: usize = 16_000 * 3 / 10;
/// With more sound than this waiting, phrases in which the quick engine
/// heard no part of a reference keep its wording.
const BEHIND_SAMPLES: usize = 16_000 * 15;
/// With more than this waiting, all of them do.
const FAR_BEHIND_SAMPLES: usize = 16_000 * 45;

/// What the accurate engine does next.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    /// Write this sound, up to the phrase with this number.
    Listen(Phrase),
    /// Too far behind: this phrase keeps the quick engine's text.
    Keep(u64, String),
}

/// Finished phrases that wait for the accurate engine. None is dropped.
#[derive(Debug, Default)]
struct Waiting(VecDeque<Phrase>);

impl Waiting {
    fn next(&mut self, rx: &std_mpsc::Receiver<Phrase>, order: &Mutex<Order>) -> Option<Next> {
        if self.0.is_empty() {
            self.0.push_back(rx.recv().ok()?);
        }
        self.0.extend(rx.try_iter());
        let samples: usize = self.0.iter().map(|(_, a)| a.len()).sum();
        let (mut phrase, mut audio) = self.0.pop_front()?;
        if let Some(text) = Self::good_enough(phrase, samples, order) {
            return Some(Next::Keep(phrase, text));
        }
        while let Some((_, more)) = self.0.front() {
            if audio.len() + JOIN_GAP_SAMPLES + more.len() > JOIN_MAX_SAMPLES {
                break;
            }
            let (p, more) = self.0.pop_front()?;
            audio.resize(audio.len() + JOIN_GAP_SAMPLES, 0);
            audio.extend(more);
            phrase = p;
        }
        Some(Next::Listen((phrase, audio)))
    }

    /// Whether another finished phrase waits already.
    fn any(&mut self, rx: &std_mpsc::Receiver<Phrase>) -> bool {
        self.0.extend(rx.try_iter());
        !self.0.is_empty()
    }

    /// The quick engine's text of `phrase`, when `samples` of waiting sound
    /// are too much to write it again. A phrase in which it heard nothing at
    /// all is always written.
    fn good_enough(phrase: u64, samples: usize, order: &Mutex<Order>) -> Option<String> {
        if samples <= BEHIND_SAMPLES {
            return None;
        }
        let text = lock(order).whole.iter().find(|(p, _)| *p == phrase).map(|(_, t)| t.clone())?;
        if text.trim().is_empty() {
            return None;
        }
        (samples > FAR_BEHIND_SAMPLES || !chorus_refparse::malayalam::has_reference_words(&text)).then_some(text)
    }
}

/// Sound waiting for the quick engine: every whole phrase, but only the
/// newest looks at the phrase being spoken.
#[derive(Debug, Default)]
struct Looks {
    whole: VecDeque<Look>,
    pause: Option<Look>,
    so_far: Option<Look>,
}

impl Looks {
    fn next(&mut self, rx: &std_mpsc::Receiver<Look>) -> Option<Look> {
        if self.whole.is_empty() && self.pause.is_none() && self.so_far.is_none() {
            self.add(rx.recv().ok()?);
        }
        while let Ok(look) = rx.try_recv() {
            self.add(look);
        }
        // The look at a pause comes before the end of its phrase, which may
        // then need no look of its own.
        let first = self.whole.front().map_or(u64::MAX, |w| w.phrase);
        self.pause
            .take_if(|p| p.phrase <= first)
            .or_else(|| self.whole.pop_front())
            .or_else(|| self.pause.take())
            .or_else(|| self.so_far.take())
    }

    fn add(&mut self, look: Look) {
        match look.kind {
            Kind::Whole => self.whole.push_back(look),
            Kind::Pause => self.pause = Some(look),
            Kind::SoFar => self.so_far = Some(look),
        }
    }
}

/// Writes previews of whatever is being said now.
fn run_fast(
    rx: &std_mpsc::Receiver<Look>,
    fast: &Mutex<impl Quick>,
    order: &Mutex<Order>,
    events: &mpsc::Sender<TranscriptEvent>,
    cancelled: &AtomicBool,
    take_turns: bool,
) {
    // When the next look may start while the accurate engine is writing:
    // half the time is left to it, so it is not slowed down much.
    let mut rest_until = Instant::now();
    let mut looks = Looks::default();
    // The last look at a pause: its phrase, length and text.
    let mut paused: Option<(u64, usize, String)> = None;
    while let Some(Look { phrase, audio: audio_i16, kind }) = looks.next(rx) {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        {
            let o = lock(order);
            let busy = o.written < o.spoken;
            let skip = match kind {
                Kind::Whole | Kind::Pause => (busy && take_turns) || phrase <= o.written,
                Kind::SoFar => phrase <= o.spoken || (busy && (take_turns || Instant::now() < rest_until)),
            };
            if skip {
                continue;
            }
        }
        #[expect(clippy::cast_precision_loss, reason = "audio sample count fits in f64")]
        let duration_s = audio_i16.len() as f64 / 16_000.0;
        let start = Instant::now();
        let seen = paused.take_if(|(p, samples, _)| {
            kind == Kind::Whole && *p == phrase && audio_i16.len() <= *samples + SILENCE_AFTER_PAUSE
        });
        let is_seen = seen.is_some();
        let text = if let Some((_, _, text)) = seen {
            text
        } else {
            let mut audio = i16_to_f32(&audio_i16);
            level_volume(&mut audio);
            lock(fast).transcribe(&audio)
        };
        let took: Duration = start.elapsed();
        // A look that did not wait its turn is paid back by the next ones.
        rest_until = rest_until.max(Instant::now()) + took;
        if kind == Kind::Pause {
            paused = Some((phrase, audio_i16.len(), text.clone()));
        }
        // Sent under the lock, so it cannot slip behind its own final.
        let mut o = lock(order);
        let event = if kind == Kind::Whole {
            o.whole(phrase, &text, is_seen)
        } else {
            // Over meanwhile: this text follows as that of the whole phrase.
            let over = phrase <= o.spoken;
            o.preview(phrase, &text, duration_s).filter(|_| !over)
        };
        log::info!(
            "[ML-Combo] fast {duration_s:.1}s audio in {took:.1?}{}: \"{text}\"",
            match event {
                _ if kind == Kind::Whole => " (whole)",
                Some(TranscriptEvent::PartialAhead { .. }) if kind == Kind::Pause => " (ahead, pause)",
                _ if kind == Kind::Pause => " (pause)",
                Some(TranscriptEvent::PartialAhead { .. }) => " (ahead)",
                _ => "",
            }
        );
        if let Some(event) = event {
            if matches!(event, TranscriptEvent::Partial { .. }) {
                let _ = events.blocking_send(TranscriptEvent::Phrase(phrase));
            }
            let _ = events.blocking_send(event);
        }
    }
}

/// Book-name bonuses for a second listen (the setting that found the most
/// references on the test sermon, run 42492817388).
const RESCUE_BIAS: (f32, f32) = (2.0, 4.0);
/// A second listen that takes longer than this is going round in circles.
const RESCUE_MAX: std::time::Duration = std::time::Duration::from_secs(5);

/// A chapter and verse were heard but the book name was lost: find the book
/// in the quick engine's previews (two must agree), else listen to the
/// phrase again expecting a book name, but only while nothing else waits
/// (live test 2026-12-29: this took 4.9 s and 14.9 s, and found nothing,
/// while the next references waited). Returns a transcript that names the
/// book, with the same chapter and verse, or `None`.
fn rescue_book(
    text: &str,
    previews: &[String],
    audio: &[f32],
    accurate: &mut impl Accurate,
    others_wait: &mut dyn FnMut() -> bool,
) -> Option<String> {
    use chorus_refparse::malayalam::{bookless_reference, rescued_book};
    let lost = bookless_reference(text)?;
    let mut votes: Vec<(u8, &String)> = previews
        .iter()
        .filter_map(|p| rescued_book(&lost, p).map(|b| (b, p)))
        .collect();
    votes.sort_by_key(|v| v.0);
    if let Some(w) = votes.windows(2).find(|w| w[0].0 == w[1].0) {
        log::info!("[ML-Combo] book rescued from previews: \"{}\"", w[1].1);
        return Some(w[1].1.clone());
    }
    if others_wait() {
        log::info!("[ML-Combo] book not heard; no second listen, other phrases wait");
        return None;
    }
    let start = std::time::Instant::now();
    let mut go_on = |so_far: &str| {
        // The same chapter and verse again without a book: it was not said.
        start.elapsed() < RESCUE_MAX && !others_wait() && bookless_reference(so_far) != Some(lost)
    };
    let again = accurate
        .write_expecting_book(audio, &mut go_on)
        .map(|t| crate::cleanup::remove_repeats(&t))
        .ok()?;
    let found = rescued_book(&lost, &again).is_some();
    log::info!(
        "[ML-Combo] listened again for the book in {:.1?} ({}): \"{again}\"",
        start.elapsed(),
        if found { "found" } else { "not found" }
    );
    found.then_some(again)
}

/// Writes the final text of every finished phrase.
fn run_accurate(
    rx: &std_mpsc::Receiver<Phrase>,
    accurate: &mut impl Accurate,
    fast: &Mutex<impl Quick>,
    order: &Mutex<Order>,
    events: &mpsc::Sender<TranscriptEvent>,
    cancelled: &AtomicBool,
) {
    let mut waiting = Waiting::default();
    while let Some(next) = waiting.next(rx, order) {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        let (phrase, audio_i16) = match next {
            Next::Listen(p) => p,
            Next::Keep(phrase, text) => {
                log::info!("[ML-Combo] behind, quick text kept: \"{text}\"");
                let _ = events.blocking_send(TranscriptEvent::Phrase(phrase));
                let _ = events.blocking_send(TranscriptEvent::Final {
                    words: Vec::new(),
                    transcript: text,
                    confidence: 0.7,
                    speech_final: true,
                });
                let _ = events.blocking_send(TranscriptEvent::UtteranceEnd);
                lock(order).finish(phrase);
                continue;
            }
        };
        let mut audio = i16_to_f32(&audio_i16);
        level_volume(&mut audio);
        #[expect(clippy::cast_precision_loss, reason = "audio sample count fits in f64")]
        let duration_s = audio_i16.len() as f64 / 16_000.0;
        let start = Instant::now();
        let _ = events.blocking_send(TranscriptEvent::Phrase(phrase));

        // Words of the accurate text go out as previews while it is still
        // being written.
        let mut on_words = |so_far: &str| {
            let so_far = crate::cleanup::remove_repeats(so_far);
            if so_far.split_whitespace().count() >= 2 {
                let words = words_of(&so_far, duration_s);
                let _ = events.blocking_send(TranscriptEvent::Partial { transcript: so_far, words });
            }
        };
        let text = match accurate.write(&audio, &mut on_words) {
            Ok(t) => crate::cleanup::remove_repeats(&t),
            Err(e) => {
                // The fast engine stands in rather than losing the phrase.
                log::warn!("[ML-Combo] accurate engine failed ({e}); using the fast one");
                lock(fast).transcribe(&audio)
            }
        };
        log::info!("[ML-Combo] accurate {duration_s:.1}s audio in {:.1?}: \"{text}\"", start.elapsed());
        let send_final = |transcript: String| {
            let words = words_of(&transcript, duration_s);
            let _ = events.blocking_send(TranscriptEvent::Final {
                transcript,
                words,
                confidence: 0.9,
                speech_final: true,
            });
        };
        if !text.is_empty() {
            send_final(text.clone());
            let previews = lock(order).previews_until(phrase);
            if let Some(found) = rescue_book(&text, &previews, &audio, accurate, &mut || waiting.any(rx)) {
                send_final(found);
            }
        }
        let _ = events.blocking_send(TranscriptEvent::UtteranceEnd);
        lock(order).finish(phrase);
    }
}

/// Runs both engines on `jobs` until there are no more.
fn run_engines(
    jobs: mpsc::Receiver<Job>,
    fast: &Mutex<impl Quick>,
    accurate: &mut impl Accurate,
    events: &mpsc::Sender<TranscriptEvent>,
    cancelled: &AtomicBool,
    take_turns: bool,
) {
    let order = Mutex::new(Order::default());
    let (fast_tx, fast_rx) = std_mpsc::channel();
    let (accurate_tx, accurate_rx) = std_mpsc::channel();
    std::thread::scope(|s| {
        let order = &order;
        s.spawn(move || sort_jobs(jobs, &fast_tx, &accurate_tx, order));
        s.spawn(move || run_fast(&fast_rx, fast, order, events, cancelled, take_turns));
        run_accurate(&accurate_rx, accurate, fast, order, events, cancelled);
    });
}

#[async_trait::async_trait]
impl SttProvider for MalayalamComboProvider {
    async fn start(
        &self,
        audio_rx: Receiver<Vec<i16>>,
        event_tx: mpsc::Sender<TranscriptEvent>,
    ) -> Result<(), SttError> {
        let official = crate::ic_official::model_present(&self.fast_dir);
        if !official && !model_present_for(SherpaModel::IndicConformerMalayalam, &self.fast_dir) {
            return Err(SttError::ModelNotFound(format!(
                "Malayalam model not found in {} (run: bun run download:malayalam)",
                self.fast_dir.display()
            )));
        }
        if !crate::indic_transcribe::model_present(&self.accurate_dir) {
            return Err(SttError::ModelNotFound(format!(
                "Indic-Transcribe model not found in {} (run: bun run download:malayalam-it)",
                self.accurate_dir.display()
            )));
        }
        let _ = event_tx.send(TranscriptEvent::Connected).await;

        let (fast_dir, accurate_dir) = (self.fast_dir.clone(), self.accurate_dir.clone());
        let (fast_threads, accurate_threads) = (self.fast_threads, self.accurate_threads);
        let cancelled = self.cancelled.clone();
        let (inference_tx, inference_rx) = mpsc::channel::<Job>(4);

        let vad_cancelled = cancelled.clone();
        let vad_event_tx = event_tx.clone();
        let vad_handle = tokio::task::spawn_blocking(move || {
            run_segmenter(audio_rx, inference_tx, vad_event_tx, vad_cancelled, MALAYALAM_PARTIALS);
        });

        let inf_event_tx = event_tx.clone();
        let inf_handle = tokio::task::spawn_blocking(move || {
            let load_start = std::time::Instant::now();
            // Both load at once.
            let (fast, accurate) = std::thread::scope(|s| {
                let acc = s.spawn(|| take_or_load(&accurate_dir, accurate_threads));
                let fast = if official {
                    crate::ic_official::take_or_load(&fast_dir, usize::try_from(fast_threads).unwrap_or(1))
                        .map_err(|e| log::error!("[ML-Combo] {e}"))
                        .ok()
                        .map(Fast::Official)
                } else {
                    load_recognizer_for(SherpaModel::IndicConformerMalayalam, &fast_dir, fast_threads).map(Fast::Sherpa)
                };
                (fast, acc.join().unwrap_or_else(|_| Err("loading panicked".into())))
            });
            let (Some(fast), Ok(mut accurate)) = (fast, accurate) else {
                log::error!("[ML-Combo] Failed to load the Malayalam models");
                let _ = inf_event_tx
                    .blocking_send(TranscriptEvent::Error("Failed to load the Malayalam speech models".into()));
                return;
            };
            log::info!(
                "[ML-Combo] Models loaded in {:.1?} (fast={}, threads={fast_threads}; accurate threads={accurate_threads})",
                load_start.elapsed(),
                if official { "official IndicConformer" } else { "IndicConformer" }
            );

            let take_turns = std::env::var("CHORUS_ML_TURNS").is_ok_and(|v| v == "1");
            let fast = Mutex::new(fast);
            run_engines(inference_rx, &fast, &mut accurate, &inf_event_tx, &cancelled, take_turns);
            log::info!("[ML-Combo] Inference task exiting");
            keep_loaded(accurate_dir, accurate_threads, accurate);
            if let Fast::Official(m) = fast.into_inner().unwrap_or_else(PoisonError::into_inner) {
                crate::ic_official::keep_loaded(fast_dir, usize::try_from(fast_threads).unwrap_or(1), m);
            }
        });

        let (_, engine) = tokio::join!(vad_handle, inf_handle);
        let _ = event_tx.send(TranscriptEvent::Disconnected).await;
        engine.map_err(|e| SttError::Crashed(e.to_string()))?;
        Ok(())
    }

    fn stop(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    fn name(&self) -> &'static str {
        "malayalam-combo"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(e: Option<TranscriptEvent>) -> String {
        match e {
            Some(TranscriptEvent::Partial { transcript, .. }) => format!("now {transcript}"),
            Some(TranscriptEvent::PartialAhead { phrase, before, transcript, whole }) => {
                let before = before.unwrap_or_else(|| "?".into());
                format!("{} {phrase} {before}>{transcript}", if whole { "whole" } else { "ahead" })
            }
            _ => "nothing".into(),
        }
    }

    #[test]
    fn previews_are_placed_by_phrase() {
        let mut o = Order::default();
        assert_eq!(kind(o.preview(1, "a", 1.0)), "now a");
        o.spoken = 1;
        // Phrase 1 is still being written while phrase 2 is spoken.
        assert_eq!(kind(o.preview(2, "b", 1.0)), "ahead 2 a>b");
        o.finish(1);
        assert_eq!(kind(o.preview(1, "late", 1.0)), "nothing");
        assert_eq!(kind(o.preview(2, "b c", 1.0)), "now b c");
        assert_eq!(o.previews_until(2), ["b", "b c"]);
    }

    #[test]
    fn an_early_preview_tells_when_the_phrase_before_was_not_heard() {
        let mut o = Order { spoken: 1, ..Order::default() };
        assert_eq!(kind(o.preview(2, "b", 1.0)), "ahead 2 ?>b");
    }

    #[test]
    fn a_whole_phrase_is_looked_at_once() {
        let mut o = Order::default();
        o.preview(1, "a", 1.0);
        o.spoken = 2;
        assert_eq!(kind(o.whole(2, "b", false)), "whole 2 a>b");
        o.finish(2);
        assert_eq!(kind(o.whole(3, "c", false)), "whole 3 b>c", "the phrase before is already written");
        assert_eq!(kind(o.whole(2, "b", false)), "nothing", "written meanwhile");
    }

    #[test]
    fn whole_phrases_are_never_skipped() {
        let (tx, rx) = std_mpsc::channel();
        use Kind::{Pause, SoFar, Whole};
        for (phrase, kind) in
            [(2, SoFar), (2, Whole), (3, SoFar), (3, Pause), (3, Whole), (4, SoFar), (4, Pause), (4, SoFar)]
        {
            tx.send(Look { phrase, audio: vec![], kind }).unwrap();
        }
        drop(tx);
        let mut looks = Looks::default();
        let seen: Vec<_> = std::iter::from_fn(|| looks.next(&rx)).map(|l| (l.phrase, l.kind)).collect();
        assert_eq!(seen, [(2, Whole), (3, Whole), (4, Pause), (4, SoFar)]);
    }

    fn seconds(p: u64, s: usize) -> Phrase {
        (p, vec![1; 16_000 * s])
    }

    fn heard(next: Option<Next>) -> (u64, usize) {
        match next {
            Some(Next::Listen((p, a))) => (p, a.iter().filter(|&&x| x == 1).count() / 16_000),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn no_waiting_sound_is_dropped_however_far_behind() {
        let (tx, rx) = std_mpsc::channel();
        for p in 1..=40 {
            tx.send(seconds(p, 3)).unwrap();
        }
        drop(tx);
        let (order, mut w) = (Mutex::new(Order::default()), Waiting::default());
        let (mut total, mut newest) = (0, 0);
        while let Some(next) = w.next(&rx, &order) {
            let (p, s) = heard(Some(next));
            assert!(p > newest && s <= 10);
            (total, newest) = (total + s, p);
        }
        assert_eq!((total, newest), (120, 40));
    }

    #[test]
    fn short_phrases_are_joined_and_long_ones_stand_alone() {
        let (tx, rx) = std_mpsc::channel();
        for (p, s) in [(1, 1), (2, 1), (3, 10), (4, 2)] {
            tx.send(seconds(p, s)).unwrap();
        }
        let (order, mut w) = (Mutex::new(Order::default()), Waiting::default());
        assert_eq!(heard(w.next(&rx, &order)), (2, 2));
        assert_eq!(heard(w.next(&rx, &order)), (3, 10));
        assert_eq!(heard(w.next(&rx, &order)), (4, 2));
    }

    #[test]
    fn when_behind_only_talk_keeps_the_quick_text() {
        const TALK: &str = "നമുക്ക് പ്രാർത്ഥിക്കാം";
        const LUKE: &str = "ലൂക്കോസ് ആറാം അധ്യായം നാല്പത്തിയാറാം വാക്യം";
        let order = Mutex::new(Order { whole: vec![(1, TALK.into()), (2, LUKE.into()), (4, String::new())], ..Order::default() });
        let keeps = |p, s: usize| Waiting::good_enough(p, 16_000 * s, &order).is_some();
        assert!(!keeps(1, 10) && !keeps(2, 10));
        assert!(keeps(1, 20) && !keeps(2, 20));
        assert!(keeps(1, 50) && keeps(2, 50));
        assert!(!keeps(4, 20) && !keeps(4, 50), "heard nothing: the accurate engine writes it");
        assert!(!keeps(3, 50), "no quick text: the accurate engine writes it");
    }

    #[test]
    fn jobs_are_numbered_in_spoken_order() {
        let (tx, jobs) = mpsc::channel(8);
        for job in [Job::Partial(vec![1]), Job::Final(vec![2]), Job::Partial(vec![3]), Job::Final(vec![4])] {
            assert!(tx.try_send(job).is_ok());
        }
        drop(tx);
        let ((ft, fr), (at, ar)) = (std_mpsc::channel(), std_mpsc::channel());
        let order = Mutex::new(Order::default());
        sort_jobs(jobs, &ft, &at, &order);
        let looks: Vec<_> = fr.try_iter().map(|l| (l.phrase, l.audio, l.kind == Kind::Whole)).collect();
        assert_eq!(looks, [(1, vec![1], false), (1, vec![2], true), (2, vec![3], false), (2, vec![4], true)]);
        assert_eq!(ar.try_iter().collect::<Vec<_>>(), [(1, vec![2]), (2, vec![4])]);
        assert_eq!(lock(&order).spoken, 2);
    }

    /// Samples of one made-up word: 0.4 s, sixteen stretches whose signs
    /// spell its number.
    const WORD: usize = 6_400;

    fn sound(word: usize) -> impl Iterator<Item = i16> {
        (0..WORD).map(move |i| if word >> (i / 400) & 1 == 1 { 8_000 } else { -8_000 })
    }

    /// The words that can be heard in `audio`; one that is cut off is not.
    fn words_in(audio: &[f32], words: &[String]) -> Vec<String> {
        let loud: Vec<f32> = audio.iter().copied().filter(|x| *x != 0.0).collect();
        loud.chunks_exact(WORD)
            .map(|w| words[(0..16).filter(|b| w[b * 400 + 200] > 0.0).map(|b| 1 << b).sum::<usize>()].clone())
            .collect()
    }

    /// One second of the sermon in the test.
    const SECOND: Duration = Duration::from_millis(10);

    /// Engines that hear every word, `slow` times slower than the laptop
    /// they were measured on (live test 2026-12-28).
    struct Heard {
        words: Vec<String>,
        slow: f64,
    }

    impl Heard {
        fn work(&self, seconds: f64) {
            std::thread::sleep(SECOND.mul_f64(seconds * self.slow));
        }
    }

    impl Quick for Heard {
        fn transcribe(&mut self, audio: &[f32]) -> String {
            self.work(0.22);
            words_in(audio, &self.words).join(" ")
        }
    }

    impl Accurate for Heard {
        fn write(&mut self, audio: &[f32], on_words: &mut dyn FnMut(&str)) -> Result<String, String> {
            let words = words_in(audio, &self.words);
            #[expect(clippy::cast_precision_loss, reason = "a few seconds")]
            let seconds = audio.len() as f64 / 16_000.0;
            // Longer pieces cost more per second.
            let cost = seconds * (0.3 + 0.02 * seconds);
            self.work(cost * 0.4);
            for n in 1..=words.len() {
                #[expect(clippy::cast_precision_loss, reason = "a few words")]
                self.work(cost * 0.6 / words.len() as f64);
                on_words(&words[..n].join(" "));
            }
            Ok(words.join(" "))
        }

        fn write_expecting_book(&mut self, audio: &[f32], go_on: &mut dyn FnMut(&str) -> bool) -> Result<String, String> {
            let _ = go_on("");
            self.write(audio, &mut |_| {})
        }
    }

    /// How one sermon went.
    struct Sermon {
        /// All words of the finished text, in the order they arrived.
        written: Vec<String>,
        /// Seconds from the end of each reference to its first text.
        shown_after: Vec<f64>,
        /// Seconds from the end of the last phrase to its finished text.
        caught_up_after: f64,
    }

    /// Speaks `phrases` almost without a pause to engines that are `slow`
    /// times slower than usual, through everything between the microphone's
    /// phrases and the finished text.
    fn preach(phrases: &[Vec<String>], references: &[&str], slow: f64) -> Sermon {
        let all: Vec<String> = phrases.concat();
        let (jobs, jobs_rx) = mpsc::channel(4);
        let (events, mut events_rx) = mpsc::channel(256);
        let heard = || Heard { words: all.clone(), slow };
        let (fast, mut accurate, cancelled) = (Mutex::new(heard()), heard(), AtomicBool::new(false));
        std::thread::scope(|s| {
            let speaker = s.spawn(move || {
                let (mut word, mut ends, mut now) = (0, Vec::new(), Instant::now());
                let mut wait_until = |seconds: f64| {
                    now += SECOND.mul_f64(seconds);
                    std::thread::sleep(now.saturating_duration_since(Instant::now()));
                };
                for phrase in phrases {
                    let mut audio = Vec::new();
                    for (n, _) in phrase.iter().enumerate() {
                        audio.extend(sound(word));
                        word += 1;
                        wait_until(0.4);
                        if n % 2 == 1 {
                            let _ = jobs.try_send(Job::Partial(audio.clone()));
                        }
                    }
                    ends.push(Instant::now());
                    wait_until(0.16);
                    let _ = jobs.try_send(Job::Pause(audio.clone()));
                    wait_until(0.54);
                    audio.resize(audio.len() + 8_320, 0);
                    assert!(jobs.blocking_send(Job::Final(audio)).is_ok());
                }
                ends
            });
            let listener = s.spawn(move || {
                let mut got = Vec::new();
                while let Some(event) = events_rx.blocking_recv() {
                    got.push((Instant::now(), event));
                }
                got
            });
            run_engines(jobs_rx, &fast, &mut accurate, &events, &cancelled, false);
            drop(events);
            let (ends, got) = (speaker.join().unwrap(), listener.join().unwrap());
            let text = |e: &TranscriptEvent| match e {
                TranscriptEvent::Partial { transcript, .. }
                | TranscriptEvent::PartialAhead { transcript, .. }
                | TranscriptEvent::Final { transcript, .. } => transcript.clone(),
                _ => String::new(),
            };
            let after = |t: Instant, phrase: usize| {
                t.saturating_duration_since(ends[phrase]).as_secs_f64() / SECOND.as_secs_f64()
            };
            let shown_after = references
                .iter()
                .map(|r| {
                    let said = phrases.iter().position(|p| p.join(" ").contains(r)).unwrap();
                    let (t, _) = got.iter().find(|(_, e)| text(e).contains(r)).unwrap_or_else(|| panic!("{r} never came"));
                    after(*t, said)
                })
                .collect();
            let mut newest = 0;
            for (_, e) in &got {
                if let TranscriptEvent::Phrase(p) = e {
                    assert!(*p >= newest, "phrase {p} came after phrase {newest}");
                    newest = *p;
                }
            }
            assert_eq!(newest, phrases.len() as u64);
            let finals = got.iter().filter(|(_, e)| matches!(e, TranscriptEvent::Final { .. }));
            Sermon {
                written: finals.clone().flat_map(|(_, e)| text(e).split(' ').map(str::to_string).collect::<Vec<_>>()).collect(),
                shown_after,
                caught_up_after: after(finals.last().unwrap().0, phrases.len() - 1),
            }
        })
    }

    /// The whole chain on slower and slower computers: every word is
    /// written once and in order, and clear references don't wait for the
    /// accurate engine to catch up.
    #[test]
    fn a_slow_computer_loses_nothing_and_still_shows_references() {
        const REFERENCES: [&str; 4] = [
            "യോഹന്നാൻ മൂന്നാം അധ്യായം പതിനാറാം വാക്യം",
            "റോമർ എട്ടാം അധ്യായം ഇരുപത്തിയെട്ടാം വാക്യം",
            "സങ്കീർത്തനം ഇരുപത്തിമൂന്നാം അധ്യായം ഒന്നാം വാക്യം",
            "ഏശയ്യാ അമ്പത്തിമൂന്നാം അധ്യായം അഞ്ചാം വാക്യം",
        ];
        let mut said = 0;
        let mut phrases: Vec<Vec<String>> = Vec::new();
        for i in 0..32 {
            // 2 to 12 words of talk, 1 to 5 s; every eighth with a reference.
            let talk = (0..2 + i * 7 % 11).map(|_| {
                said += 1;
                format!("w{said}")
            });
            let mut phrase: Vec<String> = talk.collect();
            if i % 8 == 6 {
                phrase.extend(REFERENCES[i / 8].split(' ').map(str::to_string));
            }
            phrases.push(phrase);
        }
        for slow in [1.0, 2.0, 6.0] {
            let sermon = preach(&phrases, &REFERENCES, slow);
            println!("{slow}x: {:.1?} s, caught up after {:.1} s", sermon.shown_after, sermon.caught_up_after);
            assert_eq!(sermon.written, phrases.concat(), "{slow} times slower");
            if slow > 3.0 {
                assert!(sermon.shown_after.iter().all(|s| *s < sermon.caught_up_after / 2.0));
            }
        }
    }
}
