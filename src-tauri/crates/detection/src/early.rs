//! References heard while an earlier phrase is still being written.
//!
//! With two Malayalam engines the quick one is already previewing the next
//! phrase while the accurate one finishes the last. Those early previews
//! are read here, apart from [`DirectDetector`]: it follows one phrase at a
//! time and would take them for part of the unfinished one. Only references
//! that need nothing from an earlier phrase (book, chapter and verse all
//! named) are reported, and like any preview they need a second look that
//! agrees.

use chorus_refparse::malayalam::{carry_tail, has_reference_words, join_pieces};

use crate::types::{Detection, DetectionSource, VerseRef};
use crate::{DirectDetector, PartialConfirmer};

type Ref = (i32, i32, i32);

const fn key(v: &VerseRef) -> Ref {
    (v.book_number, v.chapter, v.verse_start)
}

/// How a phrase that was not heard may have ended: a number that belongs to
/// what follows ("first" ... "John", "twenty" ... "third psalm").
const UNKNOWN_ENDINGS: [&str; 2] = ["ഒന്നാം", "ഇരുപത്തി"];

/// Reads previews that run ahead of the finished text, and keeps an older
/// phrase, written later, from replacing what they put on screen.
#[derive(Debug, Default)]
pub struct EarlyListener {
    phrase: u64,
    confirmer: PartialConfirmer,
    /// The newest verse shown early, with its phrase.
    shown: Option<(u64, Ref)>,
    /// A verse shown early from its wording, which the main detector has not
    /// been told about.
    read_out: Option<(u64, Ref)>,
}

impl EarlyListener {
    pub const fn new() -> Self {
        Self { phrase: 0, confirmer: PartialConfirmer::new(), shown: None, read_out: None }
    }

    /// Complete references in a preview of `phrase`. `before` is the latest
    /// preview of the phrase before it, if there was one. `whole`: the phrase is over and this
    /// is all of it, so its numbers can no longer grow and one look will do
    /// (all logs up to 2026-12-29: 58 of 59 such looks were right).
    pub fn hear(&mut self, phrase: u64, before: Option<&str>, text: &str, whole: bool) -> Vec<Detection> {
        if phrase != self.phrase {
            self.phrase = phrase;
            self.confirmer = PartialConfirmer::new();
        }
        let (mut found, settled) = read_alone(text);
        // "First" ... "John 3:16": a reference that reads differently
        // joined onto the phrase before waits for the accurate text.
        let mut keep_if_the_same_after = |start: &str| {
            if !found.is_empty() {
                let joined: Vec<Ref> =
                    read_alone(&join_pieces(start, text)).0.iter().map(|d| key(&d.verse_ref)).collect();
                found.retain(|d| joined.contains(&key(&d.verse_ref)));
            }
        };
        match before {
            Some(before) if has_reference_words(before) => {
                if let Some(start) = carry_tail(before) {
                    keep_if_the_same_after(&start);
                }
            }
            Some(_) => {}
            // Not known: only what no number before it could change.
            None => UNKNOWN_ENDINGS.into_iter().for_each(keep_if_the_same_after),
        }
        self.confirmer.filter_settled(found, whole, &settled)
    }

    /// `found`, heard early in `phrase`, is going on screen.
    pub fn note_shown(&mut self, phrase: u64, found: &[Detection]) {
        if let Some(d) = found.last() {
            self.shown = Some((phrase, key(&d.verse_ref)));
        }
    }

    /// The verse shown early in `phrase` was recognised from its wording.
    pub fn note_read_out(&mut self, phrase: u64, verse: Ref) {
        self.read_out = Some((phrase, verse));
    }

    /// That verse, once the finished text has reached `phrase`: the main
    /// detector needs it for "the next verse", and will not find it itself.
    pub fn take_read_out(&mut self, phrase: u64) -> Option<Ref> {
        self.read_out.take_if(|(p, _)| *p <= phrase).map(|(_, r)| r)
    }

    /// Whether text of `phrase` is older than the verse on screen.
    pub fn is_late(&self, phrase: u64) -> bool {
        self.shown.is_some_and(|(p, _)| phrase < p)
    }

    /// Turns verses spoken before the one already on screen into
    /// suggestions: they stay in the list but do not replace it.
    pub fn keep_newest_on_screen(&self, phrase: u64, found: &mut [Detection]) {
        let Some((_, shown)) = self.shown else { return };
        let older = if self.is_late(phrase) {
            found.len()
        } else {
            // Phrases written together: those named before the shown verse.
            found.iter().position(|d| key(&d.verse_ref) == shown).unwrap_or(0)
        };
        for d in &mut found[..older] {
            if key(&d.verse_ref) != shown {
                d.source = DetectionSource::Semantic { similarity: d.confidence };
            }
        }
    }

    /// A finished phrase was handled; an early verse from it, or from one
    /// before it, needs no more care.
    pub fn finished(&mut self, phrase: u64) {
        if self.shown.is_some_and(|(p, _)| p < phrase) {
            self.shown = None;
        }
    }
}

/// References in `text` read with no memory of what was said before.
fn read_alone(text: &str) -> (Vec<Detection>, Vec<Ref>) {
    let mut detector = DirectDetector::new();
    let mut found = detector.detect_utterance(text, false);
    found.retain(|d| !d.is_chapter_only);
    (found, detector.settled().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LUKE: &str = "ലൂക്കോസ് ആറാം അധ്യായം നാല്പത്തിയാറാം വാക്യം";
    /// 40, or the beginning of 46.
    const OPEN: &str = "ലൂക്കോസ് ആറാം അധ്യായം നാല്പത്";
    const JOHN: &str = "യോഹന്നാൻ മൂന്നാം അധ്യായം പതിനാറാം വാക്യം";

    fn refs(found: &[Detection]) -> Vec<Ref> {
        found.iter().map(|d| key(&d.verse_ref)).collect()
    }

    #[test]
    fn a_reference_that_may_change_shows_after_two_looks() {
        let mut e = EarlyListener::new();
        assert!(e.hear(2, Some("നമുക്ക് പ്രാർത്ഥിക്കാം"), OPEN, false).is_empty());
        assert_eq!(refs(&e.hear(2, Some("നമുക്ക് പ്രാർത്ഥിക്കാം"), OPEN, false)), [(42, 6, 40)]);
    }

    #[test]
    fn a_complete_reference_shows_at_the_first_look() {
        let mut e = EarlyListener::new();
        assert_eq!(refs(&e.hear(2, Some("നമുക്ക് പ്രാർത്ഥിക്കാം"), LUKE, false)), [(42, 6, 46)]);
    }

    #[test]
    fn one_look_at_a_whole_phrase_is_enough() {
        let mut e = EarlyListener::new();
        assert_eq!(refs(&e.hear(2, Some(""), LUKE, true)), [(42, 6, 46)]);
        assert!(!refs(&e.hear(3, Some("ഒന്നാം"), JOHN, true)).contains(&(43, 3, 16)), "may be 1 John");
    }

    #[test]
    fn looks_at_two_phrases_do_not_confirm_each_other() {
        let mut e = EarlyListener::new();
        assert!(e.hear(2, Some(""), OPEN, false).is_empty());
        assert!(e.hear(3, Some(""), OPEN, false).is_empty());
    }

    #[test]
    fn verse_without_its_book_waits() {
        let mut e = EarlyListener::new();
        for _ in 0..3 {
            assert!(e.hear(2, Some(LUKE), "നാല്പത്തിയേഴാം വാക്യം", false).is_empty());
        }
    }

    #[test]
    fn numbered_book_cut_by_a_pause_waits() {
        let mut e = EarlyListener::new();
        for _ in 0..3 {
            assert!(!refs(&e.hear(2, Some("ഒന്നാം"), JOHN, false)).contains(&(43, 3, 16)));
        }
    }

    #[test]
    fn a_phrase_before_that_was_not_heard_only_holds_back_what_it_could_change() {
        const PSALM: &str = "മൂന്നാം സങ്കീർത്തനം നാലാം വാക്യം";
        let shown = |text: &str| refs(&EarlyListener::new().hear(2, None, text, true));
        assert_eq!(shown(LUKE), [(42, 6, 46)]);
        assert_eq!(shown(&format!("നമുക്ക് വായിക്കാം {JOHN}")), [(43, 3, 16)]);
        assert!(!shown(JOHN).contains(&(43, 3, 16)), "may be 1 John");
        assert!(!shown(PSALM).contains(&(19, 3, 4)), "may be Psalm 23");
    }

    #[test]
    fn main_detector_learns_an_early_read_out_in_its_turn() {
        let mut e = EarlyListener::new();
        e.note_read_out(3, (42, 6, 47));
        assert_eq!(e.take_read_out(2), None);
        assert_eq!(e.take_read_out(3), Some((42, 6, 47)));
        assert_eq!(e.take_read_out(3), None);
    }

    #[test]
    fn older_phrase_does_not_replace_a_newer_verse() {
        let mut e = EarlyListener::new();
        let john = read_alone(JOHN).0;
        e.note_shown(2, &john);
        let on_screen = |found: &[Detection]| -> Vec<Ref> {
            found
                .iter()
                .filter(|d| matches!(d.source, DetectionSource::DirectReference))
                .map(|d| key(&d.verse_ref))
                .collect()
        };
        let mut late = read_alone(LUKE).0;
        e.keep_newest_on_screen(1, &mut late);
        assert!(late.len() == 1 && on_screen(&late).is_empty());
        e.finished(1);
        // Written together with the older phrase: only the newer one shows.
        let mut both = [read_alone(LUKE).0, john.clone()].concat();
        e.keep_newest_on_screen(2, &mut both);
        assert_eq!(on_screen(&both), [(43, 3, 16)]);
        // The accurate text corrects an early misreading.
        let mut fixed = read_alone(LUKE).0;
        e.keep_newest_on_screen(2, &mut fixed);
        assert_eq!(on_screen(&fixed), [(42, 6, 46)]);
        e.finished(3);
        let mut next = [read_alone(LUKE).0, john].concat();
        e.keep_newest_on_screen(4, &mut next);
        assert_eq!(on_screen(&next).len(), 2);
    }
}
