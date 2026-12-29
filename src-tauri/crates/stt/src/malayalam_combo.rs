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

/// The quick engine.
enum Fast {
    Official(IcOfficial),
    Sherpa(sherpa_onnx::OfflineRecognizer),
}

impl Fast {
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

/// Sound for the quick engine: a phrase so far, or a whole one that has to
/// wait for the accurate engine.
#[derive(Debug, PartialEq, Eq)]
struct Look {
    phrase: u64,
    audio: Vec<i16>,
    whole: bool,
}

/// Which phrases are finished, shared by the two engines.
#[derive(Debug, Default)]
struct Order {
    /// The newest phrase the speaker has finished.
    spoken: u64,
    /// The newest phrase the accurate engine has written.
    written: u64,
    /// The quick engine's previews of phrases not yet written.
    previews: Vec<(u64, String)>,
    /// Its text of whole phrases that wait for the accurate engine.
    whole: Vec<(u64, String)>,
    /// The last preview of the newest written phrase.
    behind: Option<(u64, String)>,
}

impl Order {
    /// The event for a preview of `phrase`, or `None` when it came too late
    /// (its phrase is written) or cannot be placed safely.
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
        // Without a look at the phrase before, "First ..." could be missed
        // ahead of "John 3:16": say nothing until it is written.
        Some(TranscriptEvent::PartialAhead { phrase, before: before?, transcript: text.to_string(), whole: false })
    }

    /// The event for the quick engine's text of a whole phrase that waits.
    fn whole(&mut self, phrase: u64, text: &str) -> Option<TranscriptEvent> {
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
        self.previews.push((phrase, text.to_string()));
        if text.is_empty() {
            return None;
        }
        Some(TranscriptEvent::PartialAhead { phrase, before: before?, transcript: text.to_string(), whole: true })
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
            Job::Partial(audio) => to_fast.send(Look { phrase, audio, whole: false }).is_ok(),
            Job::Final(audio) => {
                let waits = {
                    let mut o = lock(order);
                    o.spoken = phrase;
                    o.written + 1 < phrase
                };
                if waits {
                    let _ = to_fast.send(Look { phrase, audio: audio.clone(), whole: true });
                }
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
/// newest look at the phrase being spoken.
#[derive(Debug, Default)]
struct Looks {
    whole: VecDeque<Look>,
    so_far: Option<Look>,
}

impl Looks {
    fn next(&mut self, rx: &std_mpsc::Receiver<Look>) -> Option<Look> {
        if self.whole.is_empty() && self.so_far.is_none() {
            self.add(rx.recv().ok()?);
        }
        while let Ok(look) = rx.try_recv() {
            self.add(look);
        }
        self.whole.pop_front().or_else(|| self.so_far.take())
    }

    fn add(&mut self, look: Look) {
        if look.whole {
            self.whole.push_back(look);
        } else {
            self.so_far = Some(look);
        }
    }
}

/// Writes previews of whatever is being said now.
fn run_fast(
    rx: &std_mpsc::Receiver<Look>,
    fast: &Mutex<Fast>,
    order: &Mutex<Order>,
    events: &mpsc::Sender<TranscriptEvent>,
    cancelled: &AtomicBool,
    take_turns: bool,
) {
    // When the next look may start while the accurate engine is writing:
    // half the time is left to it, so it is not slowed down much.
    let mut rest_until = Instant::now();
    let mut looks = Looks::default();
    while let Some(Look { phrase, audio: audio_i16, whole }) = looks.next(rx) {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        {
            let o = lock(order);
            let busy = o.written < o.spoken;
            let skip = if whole {
                take_turns || phrase <= o.written
            } else {
                phrase <= o.spoken || (busy && (take_turns || Instant::now() < rest_until))
            };
            if skip {
                continue;
            }
        }
        let mut audio = i16_to_f32(&audio_i16);
        level_volume(&mut audio);
        #[expect(clippy::cast_precision_loss, reason = "audio sample count fits in f64")]
        let duration_s = audio_i16.len() as f64 / 16_000.0;
        let start = Instant::now();
        let text = lock(fast).transcribe(&audio);
        let took: Duration = start.elapsed();
        rest_until = Instant::now() + took;
        // Sent under the lock, so it cannot slip behind its own final.
        let mut o = lock(order);
        let event = if whole { o.whole(phrase, &text) } else { o.preview(phrase, &text, duration_s) };
        log::info!(
            "[ML-Combo] fast {duration_s:.1}s audio in {took:.1?}{}: \"{text}\"",
            match event {
                _ if whole => " (whole)",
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
    accurate: &mut crate::indic_transcribe::IndicTranscribe,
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
        .transcribe_expecting_book(audio, RESCUE_BIAS, &mut go_on)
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
    accurate: &mut crate::indic_transcribe::IndicTranscribe,
    fast: &Mutex<Fast>,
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
        let text = match accurate.transcribe_with(&audio, &mut on_words) {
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
            let order = Mutex::new(Order::default());
            let fast = Mutex::new(fast);
            let (fast_tx, fast_rx) = std_mpsc::channel();
            let (accurate_tx, accurate_rx) = std_mpsc::channel();
            std::thread::scope(|s| {
                let (order, fast, cancelled) = (&order, &fast, &*cancelled);
                let fast_events = inf_event_tx.clone();
                s.spawn(move || sort_jobs(inference_rx, &fast_tx, &accurate_tx, order));
                s.spawn(move || run_fast(&fast_rx, fast, order, &fast_events, cancelled, take_turns));
                run_accurate(&accurate_rx, &mut accurate, fast, order, &inf_event_tx, cancelled);
            });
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
    fn no_early_preview_when_the_phrase_before_was_not_heard() {
        let mut o = Order { spoken: 1, ..Order::default() };
        assert_eq!(kind(o.preview(2, "b", 1.0)), "nothing");
    }

    #[test]
    fn a_whole_phrase_that_waits_is_looked_at_once() {
        let mut o = Order::default();
        o.preview(1, "a", 1.0);
        o.spoken = 2;
        assert_eq!(kind(o.whole(2, "b")), "whole 2 a>b");
        o.finish(2);
        assert_eq!(kind(o.whole(3, "c")), "whole 3 b>c", "the phrase before is already written");
        assert_eq!(kind(o.whole(2, "b")), "nothing", "written meanwhile");
    }

    #[test]
    fn whole_phrases_are_never_skipped() {
        let (tx, rx) = std_mpsc::channel();
        for (phrase, whole) in [(2, false), (2, true), (3, false), (3, true), (4, false), (4, false)] {
            tx.send(Look { phrase, audio: vec![], whole }).unwrap();
        }
        drop(tx);
        let mut looks = Looks::default();
        let seen: Vec<_> = std::iter::from_fn(|| looks.next(&rx)).map(|l| (l.phrase, l.whole)).collect();
        assert_eq!(seen, [(2, true), (3, true), (4, false)]);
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
        let looks: Vec<_> = fr.try_iter().map(|l| (l.phrase, l.audio, l.whole)).collect();
        assert_eq!(looks, [(1, vec![1], false), (2, vec![3], false), (2, vec![4], true)], "phrase 2 has to wait");
        assert_eq!(ar.try_iter().collect::<Vec<_>>(), [(1, vec![2]), (2, vec![4])]);
        assert_eq!(lock(&order).spoken, 2);
    }
}
