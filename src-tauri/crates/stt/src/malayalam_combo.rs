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
use crate::whisper::{i16_to_f32, level_volume, merge_queued_finals, run_segmenter, Job};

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

/// Which phrases are finished, shared by the two engines.
#[derive(Debug, Default)]
struct Order {
    /// The newest phrase the speaker has finished.
    spoken: u64,
    /// The newest phrase the accurate engine has written.
    written: u64,
    /// The quick engine's previews of phrases not yet written.
    previews: Vec<(u64, String)>,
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
        Some(TranscriptEvent::PartialAhead { phrase, before: before?, transcript: text.to_string() })
    }

    /// The previews of every phrase up to `phrase` not yet written.
    fn previews_until(&self, phrase: u64) -> Vec<String> {
        self.previews.iter().filter(|(p, _)| *p <= phrase).map(|(_, t)| t.clone()).collect()
    }

    fn finish(&mut self, phrase: u64) {
        self.written = self.written.max(phrase);
        self.previews.retain(|(p, _)| *p > phrase);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Numbers the phrases and hands each piece of audio to its engine.
fn sort_jobs(
    mut jobs: mpsc::Receiver<Job>,
    to_fast: &std_mpsc::Sender<Phrase>,
    to_accurate: &std_mpsc::Sender<Phrase>,
    order: &Mutex<Order>,
) {
    let mut phrase = 1;
    while let Some(job) = jobs.blocking_recv() {
        // An engine that has stopped needs no more audio.
        let _ = match job {
            Job::Partial(audio) => to_fast.send((phrase, audio)),
            Job::Final(audio) => {
                lock(order).spoken = phrase;
                phrase += 1;
                to_accurate.send((phrase - 1, audio))
            }
        };
    }
}

/// The next finished phrase. Phrases waiting behind it are joined on; those
/// that do not fit are left for the next turn.
fn next_phrase(rx: &std_mpsc::Receiver<Phrase>, left: &mut Option<Phrase>) -> Option<Phrase> {
    let (first, audio) = match left.take() {
        Some(p) => p,
        None => rx.recv().ok()?,
    };
    let mut newest = first;
    let queued = rx
        .try_iter()
        .map(|(p, a)| {
            newest = p;
            Job::Final(a)
        })
        .collect();
    match merge_queued_finals(audio, queued) {
        (merged, Some(Job::Final(rest))) => {
            *left = Some((newest, rest));
            Some((first, merged))
        }
        (merged, _) => Some((newest, merged)),
    }
}

/// Writes previews of whatever is being said now.
fn run_fast(
    rx: &std_mpsc::Receiver<Phrase>,
    fast: &Mutex<Fast>,
    order: &Mutex<Order>,
    events: &mpsc::Sender<TranscriptEvent>,
    cancelled: &AtomicBool,
    take_turns: bool,
) {
    // When the next look may start while the accurate engine is writing:
    // half the time is left to it, so it is not slowed down much.
    let mut rest_until = Instant::now();
    while let Ok(mut job) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        let (phrase, audio_i16) = job;
        {
            let o = lock(order);
            let busy = o.written < o.spoken;
            if phrase <= o.spoken || (busy && (take_turns || Instant::now() < rest_until)) {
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
        let event = o.preview(phrase, &text, duration_s);
        log::info!(
            "[ML-Combo] fast {duration_s:.1}s audio in {took:.1?}{}: \"{text}\"",
            if matches!(event, Some(TranscriptEvent::PartialAhead { .. })) { " (ahead)" } else { "" }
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

/// A chapter and verse were heard but the book name was lost: find the book
/// in the quick engine's previews (two must agree), else listen to the
/// phrase again expecting a book name. Returns a transcript that names the
/// book, with the same chapter and verse, or `None`.
fn rescue_book(
    text: &str,
    previews: &[String],
    audio: &[f32],
    accurate: &mut crate::indic_transcribe::IndicTranscribe,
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
    let start = std::time::Instant::now();
    let again = accurate
        .transcribe_expecting_book(audio, RESCUE_BIAS.0, RESCUE_BIAS.1)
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
    let mut left = None;
    while let Some((phrase, audio_i16)) = next_phrase(rx, &mut left) {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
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
            if let Some(found) = rescue_book(&text, &previews, &audio, accurate) {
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
            Some(TranscriptEvent::PartialAhead { phrase, before, transcript }) => {
                format!("ahead {phrase} {before}>{transcript}")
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
    fn waiting_phrases_are_joined_under_the_newest_number() {
        let (tx, rx) = std_mpsc::channel();
        for p in 1..=3 {
            tx.send((p, vec![1; 16_000])).unwrap();
        }
        let mut left = None;
        let (phrase, audio) = next_phrase(&rx, &mut left).unwrap();
        assert!(phrase == 3 && audio.len() >= 48_000 && left.is_none());
        // Too long to join: the rest waits, still counted as unwritten.
        tx.send((4, vec![1; 16_000])).unwrap();
        tx.send((5, vec![1; 16_000 * 60])).unwrap();
        assert_eq!(next_phrase(&rx, &mut left).unwrap().0, 4);
        assert_eq!(next_phrase(&rx, &mut left).unwrap().0, 5);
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
        assert_eq!(fr.try_iter().collect::<Vec<_>>(), [(1, vec![1]), (2, vec![3])]);
        assert_eq!(ar.try_iter().collect::<Vec<_>>(), [(1, vec![2]), (2, vec![4])]);
        assert_eq!(lock(&order).spoken, 2);
    }
}
