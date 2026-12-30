//! Reading a passage aloud, verse after verse.
//!
//! While it is on, the next verse is shown when the last words of the one on
//! screen are read, so it is there when the reader gets to it. Without it a
//! verse shows only once some of its own words were heard. The operator
//! switches it on, or the speaker does by naming several verses
//! ("verses 1 to 6"); it moves on by one verse each time a verse was heard
//! to its end, never by itself.

use std::time::{Duration, Instant};

use chorus_refparse::malayalam::{has_malayalam, outline, VerseIndex};

use crate::malayalam_quotes::Ref;

/// How many of the latest phrases are kept to look for the end of a verse in.
const PHRASES: usize = 4;
/// Words of a verse left behind may be written down this much later.
const LEFT_WAIT: Duration = Duration::from_secs(40);
/// Words heard this long before the button is pressed still count: it may be
/// pressed while the verse is being read. Older ones are done with.
const BEFORE_PRESS: Duration = Duration::from_secs(8);
/// The button is often pressed just before the passage comes up: a new
/// chapter this soon after it does not switch it off.
const SETTLE: Duration = Duration::from_secs(20);

#[derive(Debug)]
struct Phrase {
    id: u64,
    sounds: Vec<char>,
    /// How much of it belongs to verses already left.
    used: usize,
    /// When its words last changed.
    heard: Instant,
}

/// Follows someone reading a passage aloud.
#[derive(Debug, Default)]
pub struct ReadAlong {
    on: bool,
    /// The last verse of the passage named, if one was.
    until: Option<i32>,
    current: Option<Ref>,
    phrases: Vec<Phrase>,
    left: Vec<(Ref, Instant)>,
    /// When the operator switched it on.
    pressed: Option<Instant>,
    /// Phrases before this one were over when it was switched on.
    from: u64,
}

impl ReadAlong {
    pub const fn new() -> Self {
        Self { on: false, until: None, current: None, phrases: Vec::new(), left: Vec::new(), pressed: None, from: 0 }
    }

    pub const fn is_on(&self) -> bool {
        self.on
    }

    /// Listening starts again: phrases are counted from the beginning.
    pub fn restart(&mut self) {
        self.phrases.clear();
        self.left.clear();
        self.from = 0;
        self.switch(false, Instant::now());
    }

    /// The operator's button. By hand it goes on to the end of the chapter.
    pub fn switch(&mut self, on: bool, now: Instant) {
        self.on = on;
        self.until = None;
        self.pressed = on.then_some(now);
        if on {
            // What was read before does not move it on (live sermon
            // 2026-12-28: a verse read 20 s earlier did, at once).
            if let Some(old) = self.phrases.iter().rfind(|p| now.duration_since(p.heard) > BEFORE_PRESS) {
                self.from = old.id + 1;
            }
            self.phrases.retain(|p| p.id >= self.from);
        }
    }

    /// A verse was put on screen by hand, maybe one that was read before.
    pub fn note_picked(&mut self, verse: Ref, now: Instant) {
        self.left.clear();
        self.note_shown(verse, None, now);
    }

    /// A verse is on screen. `last`: the last one of a passage that was
    /// named ("verses 1 to 6").
    pub fn note_shown(&mut self, verse: Ref, last: Option<i32>, now: Instant) {
        if self.just_left(verse, now) {
            // The slower engine naming what is already behind.
            return;
        }
        let last = last.filter(|&l| l > verse.2);
        if last.is_some() {
            if !self.on {
                // Only what is read after the passage was named moves it on.
                // Real sermon on Job (2026-12-30): Job 1:1 was read, then
                // "1:1 to 5" named in the same breath, and Job 1:2 came up
                // at once though nobody read it.
                for p in &mut self.phrases {
                    p.used = p.sounds.len();
                }
            }
            self.on = true;
            self.until = last;
        } else if self.pressed.is_some_and(|at| now.duration_since(at) < SETTLE) {
            self.until = None;
        } else if self.current.is_some_and(|c| (c.0, c.1) != (verse.0, verse.1))
            || self.until.is_some_and(|u| verse.2 > u)
        {
            // Somewhere else now: that reading is over.
            self.on = false;
            self.until = None;
        }
        if self.current != Some(verse) {
            self.current = Some(verse);
        }
    }

    /// Whether `verse` was read and left just now. Its words can still come
    /// in from the slower engine and must not bring it back.
    pub fn just_left(&self, verse: Ref, now: Instant) -> bool {
        self.on && self.left.iter().any(|(r, at)| *r == verse && now.duration_since(*at) < LEFT_WAIT)
    }

    /// What is heard: a preview or the finished text of `phrase`.
    pub fn hear(&mut self, phrase: u64, text: &str, now: Instant) {
        if phrase < self.from || !has_malayalam(text) {
            return;
        }
        let sounds = outline(text);
        if let Some(p) = self.phrases.iter_mut().find(|p| p.id == phrase) {
            p.used = p.used.min(sounds.len());
            if p.sounds != sounds {
                p.sounds = sounds;
                p.heard = now;
            }
            return;
        }
        let at = self.phrases.partition_point(|p| p.id < phrase);
        self.phrases.insert(at, Phrase { id: phrase, sounds, used: 0, heard: now });
        if self.phrases.len() > PHRASES {
            self.phrases.remove(0);
        }
    }

    /// The verse to go on to, when the one on screen was read to its end.
    pub fn next(&mut self, index: &VerseIndex, now: Instant) -> Option<Ref> {
        let current = self.current.filter(|_| self.on)?;
        let spoken: Vec<char> = self.phrases.iter().flat_map(|p| &p.sounds[p.used..]).copied().collect();
        let mut end = index.read_to_the_end(&spoken, current)?;
        for p in &mut self.phrases {
            let part = end.min(p.sounds.len() - p.used);
            p.used += part;
            end -= part;
        }
        self.left.retain(|(_, at)| now.duration_since(*at) < LEFT_WAIT);
        self.left.push((current, now));
        let next = (current.0, current.1, current.2 + 1);
        if self.until.is_some_and(|u| next.2 > u) || !index.contains(next) {
            self.on = false;
            self.until = None;
            return None;
        }
        self.current = Some(next);
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V3: &str = "യഹോവ ഞങ്ങളിൽ വങ്കാര്യങ്ങളെ ചെയ്തിരിക്കുന്നു; അതുകൊണ്ടു ഞങ്ങൾ സന്തോഷിക്കുന്നു.";
    const V4: &str = "യഹോവേ, തെക്കെനാട്ടിലെ തോടുകളെപ്പോലെ ഞങ്ങളുടെ പ്രവാസികളെ മടക്കിവരുത്തേണമേ.";
    const V5: &str = "കണ്ണുനീരോടെ വിതെക്കുന്നവർ ആർപ്പോടെ കൊയ്യും.";

    fn index() -> VerseIndex {
        VerseIndex::new(vec![(19, 126, 3, V3), (19, 126, 4, V4), (19, 126, 5, V5)])
    }

    fn read(r: &mut ReadAlong, phrase: u64, text: &str, now: Instant) -> Option<i32> {
        r.hear(phrase, text, now);
        r.next(&index(), now).map(|v| v.2)
    }

    #[test]
    fn goes_on_when_a_verse_was_read_to_its_end() {
        let (mut r, t) = (ReadAlong::new(), Instant::now());
        r.note_shown((19, 126, 3), None, t);
        assert_eq!(read(&mut r, 1, V3, t), None, "switched off");
        r = ReadAlong::new();
        r.note_shown((19, 126, 3), None, t);
        r.switch(true, t);
        assert_eq!(read(&mut r, 1, "യഹോവ ഞങ്ങളിൽ വങ്കാര്യങ്ങളെ", t), None, "half way");
        assert_eq!(read(&mut r, 1, V3, t), Some(4));
        assert_eq!(read(&mut r, 1, V3, t), None, "the same words again");
        assert!(r.just_left((19, 126, 3), t));
        assert_eq!(read(&mut r, 2, "ഇത് എന്താണ് പറയുന്നത് എന്ന് നമുക്ക് നോക്കാം", t), None, "own words");
        assert_eq!(read(&mut r, 3, V4, t), Some(5));
        assert_eq!(read(&mut r, 4, V5, t), None, "end of the chapter");
        assert!(!r.is_on());
    }

    #[test]
    fn a_named_range_switches_it_on_and_ends_it() {
        let (mut r, t) = (ReadAlong::new(), Instant::now());
        r.note_shown((19, 126, 3), Some(4), t);
        assert!(r.is_on());
        assert_eq!(read(&mut r, 1, V3, t), Some(4));
        r.note_shown((19, 126, 3), Some(4), t);
        assert_eq!(read(&mut r, 2, V4, t), None, "end of the range");
        assert!(!r.is_on());
    }

    #[test]
    fn another_passage_switches_it_off() {
        let (mut r, t) = (ReadAlong::new(), Instant::now());
        r.note_shown((19, 126, 3), None, t);
        r.switch(true, t);
        r.note_shown((43, 3, 16), None, t + Duration::from_secs(60));
        assert!(!r.is_on());
    }

    #[test]
    fn a_verse_read_before_the_press_does_not_count() {
        let (mut r, t) = (ReadAlong::new(), Instant::now());
        let after = |s| t + Duration::from_secs(s);
        r.note_shown((19, 126, 3), None, t);
        r.hear(1, V3, t);
        r.switch(true, after(20));
        assert_eq!(read(&mut r, 2, "കുറെ വാക്കുകൾ കൂടി", after(21)), None);
        assert_eq!(read(&mut r, 1, V3, after(22)), None, "written down late by the slower engine");
        assert_eq!(read(&mut r, 3, V3, after(30)), Some(4), "read again");
    }

    #[test]
    fn pressed_while_the_verse_is_being_read() {
        let (mut r, t) = (ReadAlong::new(), Instant::now());
        r.note_shown((19, 126, 3), None, t);
        r.hear(1, "യഹോവ ഞങ്ങളിൽ വങ്കാര്യങ്ങളെ", t);
        r.switch(true, t + Duration::from_secs(1));
        assert_eq!(read(&mut r, 1, V3, t + Duration::from_secs(3)), Some(4));
    }

    #[test]
    fn pressed_just_before_the_passage_comes_up() {
        let (mut r, t) = (ReadAlong::new(), Instant::now());
        r.note_shown((43, 3, 16), None, t);
        r.switch(true, t);
        r.note_shown((19, 126, 3), None, t + Duration::from_secs(2));
        assert!(r.is_on());
        assert_eq!(read(&mut r, 1, V3, t + Duration::from_secs(9)), Some(4));
    }

    #[test]
    fn a_range_is_understood() {
        for (spoken, last) in [
            ("ഒന്ന് മുതൽ ആറ് വരെയുള്ള വാക്യങ്ങൾ", 6),
            ("ഒന്ന് മുതൽ രണ്ട് വരെ", 2),
            ("ഒന്നാം വാക്യം മുതൽ മൂന്നാം വാക്യം വരെ", 3),
            ("ഒന്നാമത്തെ വാക്യം മുതൽ നാലാമത്തെ വാക്യം വരെ", 4),
            ("ഒന്ന് രണ്ട് മൂന്ന് വാക്യങ്ങൾ", 3),
        ] {
            let mut d = crate::DirectDetector::new();
            let found = d.detect_utterance(&format!("സങ്കീർത്തനം നൂറ്റി ഇരുപത്തിയാറാം അധ്യായം {spoken}"), true);
            assert_eq!(found.len(), 1, "{spoken}");
            let v = &found[0].verse_ref;
            assert_eq!((v.book_number, v.chapter, v.verse_start, v.verse_end), (19, 126, 1, Some(last)), "{spoken}");
        }
    }
}
