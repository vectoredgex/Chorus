//! Updates for the control window that are only worth showing while fresh:
//! the sound bars and the live text.
//!
//! Tauri delivers events strictly in order. When the window is busy, every
//! sound-bar tick sent meanwhile waits in line, and a verse waits behind all of
//! them; on 2026-12-27 that made verses appear 90 seconds late. So only one
//! update of each kind is on its way at a time. The window reports it as shown
//! (`update_shown`) and then gets the newest one; those in between are skipped.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::events::{
    AudioLevelPayload, TranscriptPayload, EVENT_AUDIO_LEVEL, EVENT_TRANSCRIPT_FINAL,
    EVENT_TRANSCRIPT_PARTIAL,
};

/// Send the next update anyway after this long, in case the window was
/// reloaded and will never report the last one.
const GIVE_UP: Duration = Duration::from_secs(2);

/// The sound bars don't need more updates than this to look alive.
const LEVEL_EVERY: Duration = Duration::from_millis(100);

/// One kind of update. `send` runs under the lock, which keeps the order of
/// updates sent from different threads; emitting only queues, so it is quick.
struct Newest<T> {
    on_its_way: Option<Instant>,
    waiting: Option<T>,
}

impl<T> Newest<T> {
    const fn new() -> Self {
        Self {
            on_its_way: None,
            waiting: None,
        }
    }

    fn offer(&mut self, update: T, now: Instant, send: impl FnOnce(T)) {
        if self
            .on_its_way
            .is_some_and(|sent| now.duration_since(sent) < GIVE_UP)
        {
            self.waiting = Some(update);
        } else {
            self.waiting = None;
            self.on_its_way = Some(now);
            send(update);
        }
    }

    fn shown(&mut self, now: Instant, send: impl FnOnce(T)) {
        self.on_its_way = None;
        if let Some(update) = self.waiting.take() {
            self.on_its_way = Some(now);
            send(update);
        }
    }
}

struct Level {
    updates: Newest<AudioLevelPayload>,
    last: Option<Instant>,
}

/// Managed state: what is on its way to the control window.
pub struct UiUpdates {
    level: Mutex<Level>,
    partial: Mutex<Newest<TranscriptPayload>>,
}

impl UiUpdates {
    pub const fn new() -> Self {
        Self {
            level: Mutex::new(Level {
                updates: Newest::new(),
                last: None,
            }),
            partial: Mutex::new(Newest::new()),
        }
    }
}

/// Show how loud the sound is now.
pub fn send_level(app: &AppHandle, level: AudioLevelPayload) {
    let state: State<'_, UiUpdates> = app.state();
    let mut slot = state.level.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    if slot
        .last
        .is_some_and(|last| now.duration_since(last) < LEVEL_EVERY)
    {
        return;
    }
    slot.last = Some(now);
    slot.updates.offer(level, now, |l| {
        let _ = app.emit(EVENT_AUDIO_LEVEL, l);
    });
}

/// Set the sound bars to nothing. Never skipped.
pub fn send_silence(app: &AppHandle) {
    let state: State<'_, UiUpdates> = app.state();
    let mut slot = state.level.lock().unwrap_or_else(PoisonError::into_inner);
    slot.updates.waiting = None;
    let _ = app.emit(
        EVENT_AUDIO_LEVEL,
        AudioLevelPayload {
            rms: 0.0,
            peak: 0.0,
        },
    );
}

/// Show the text of the phrase being spoken.
pub fn send_partial(app: &AppHandle, text: String) {
    let state: State<'_, UiUpdates> = app.state();
    let mut slot = state.partial.lock().unwrap_or_else(PoisonError::into_inner);
    let update = TranscriptPayload {
        text,
        is_final: false,
        confidence: 0.0,
    };
    slot.offer(update, Instant::now(), |p| {
        let _ = app.emit(EVENT_TRANSCRIPT_PARTIAL, p);
    });
}

/// Show a finished sentence. Never skipped, and a live text still waiting is
/// dropped: it is older than this.
pub fn send_final(app: &AppHandle, text: String, confidence: f64) {
    let state: State<'_, UiUpdates> = app.state();
    let mut slot = state.partial.lock().unwrap_or_else(PoisonError::into_inner);
    slot.waiting = None;
    let _ = app.emit(
        EVENT_TRANSCRIPT_FINAL,
        TranscriptPayload {
            text,
            is_final: true,
            confidence,
        },
    );
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shown {
    Level,
    Partial,
}

/// The window has shown an update and can take the next one.
#[tauri::command(async)]
#[expect(clippy::needless_pass_by_value, reason = "Tauri command extractors require pass-by-value")]
pub fn update_shown(app: AppHandle, state: State<'_, UiUpdates>, kind: Shown) {
    let now = Instant::now();
    match kind {
        Shown::Level => {
            let mut slot = state.level.lock().unwrap_or_else(PoisonError::into_inner);
            slot.updates.shown(now, |l| {
                let _ = app.emit(EVENT_AUDIO_LEVEL, l);
            });
        }
        Shown::Partial => {
            let mut slot = state.partial.lock().unwrap_or_else(PoisonError::into_inner);
            slot.shown(now, |p| {
                let _ = app.emit(EVENT_TRANSCRIPT_PARTIAL, p);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_window_gets_only_the_newest_update() {
        let t = Instant::now();
        let mut sent = Vec::new();
        let mut slot = Newest::new();
        for n in 1..=50 {
            slot.offer(n, t, |u| sent.push(u));
        }
        assert_eq!(sent, [1]);
        slot.shown(t, |u| sent.push(u));
        assert_eq!(sent, [1, 50]);
        slot.shown(t, |u| sent.push(u));
        assert_eq!(sent, [1, 50]);
        slot.offer(51, t, |u| sent.push(u));
        assert_eq!(sent, [1, 50, 51]);
    }

    #[test]
    fn a_reloaded_window_is_not_waited_for_forever() {
        let t = Instant::now();
        let mut sent = Vec::new();
        let mut slot = Newest::new();
        slot.offer(1, t, |u| sent.push(u));
        slot.offer(2, t + GIVE_UP / 2, |u| sent.push(u));
        assert_eq!(sent, [1]);
        slot.offer(3, t + GIVE_UP, |u| sent.push(u));
        assert_eq!(sent, [1, 3]);
        slot.shown(t + GIVE_UP, |u| sent.push(u));
        assert_eq!(sent, [1, 3]);
    }
}
