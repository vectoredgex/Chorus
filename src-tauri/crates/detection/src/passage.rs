//! The passage a sermon is about.
//!
//! A preacher names the chapter once ("Psalm 126") and then, for half an
//! hour, says only "the third verse" or repeats half a verse from it. The
//! chapters named, read or picked by hand are remembered here, so both can
//! still be found.

use std::time::{Duration, Instant};

use chorus_refparse::malayalam::{
    bare_verse_number, ends_with_unheard_book, has_malayalam, names_chapter, names_numbered_title, names_other_book, spoken_verse_number, QuoteMatch, VerseIndex,
};

use crate::malayalam_quotes::Ref;

/// How long a chapter is remembered after it last came up.
const REMEMBERED: Duration = Duration::from_secs(40 * 60);
/// Chapters remembered at a time.
const MOST: usize = 4;
/// Hearing the chapter again this soon is still the same mention.
const SAME_MENTION: Duration = Duration::from_secs(20);
/// After a chapter or a book that could not be made out, a verse number
/// belongs to that one, not to the passage.
const UNHEARD_WAIT: Duration = Duration::from_secs(20);
/// The same verse is not found again for this long: a sermon keeps coming
/// back to the words of its verse.
const REPEAT_WAIT: Duration = Duration::from_secs(60);
/// A pause longer than this separates two readings.
const JOIN_GAP: Duration = Duration::from_secs(8);
/// How many of the latest words are tried on their own.
const TAILS: [usize; 3] = [12, 8, 6];
/// How many words in a row are tried anywhere in the phrase, for a short
/// verse said in the middle of other words.
const SHORT: [usize; 2] = [5, 4];

#[derive(Debug, Clone, Copy)]
struct Chapter {
    book: i32,
    chapter: i32,
    mentions: u32,
    last: Instant,
}

/// Remembers which chapters a sermon is about.
#[derive(Debug, Default)]
pub struct Passage {
    chapters: Vec<Chapter>,
    /// The chapter picked by hand last; it counts above those heard.
    picked: Option<(i32, i32)>,
    unheard: Option<Instant>,
    /// The same, seen in a preview: it only holds back other previews.
    unheard_preview: Option<Instant>,
    last_final: Option<(String, Instant)>,
    found: Vec<(Ref, Instant)>,
    /// What the last preview gave, with its phrase.
    preview: Option<(u64, Ref)>,
}

impl Passage {
    pub const fn new() -> Self {
        Self { chapters: Vec::new(), picked: None, unheard: None, unheard_preview: None, last_final: None, found: Vec::new(), preview: None }
    }

    /// A verse was put on the screen by hand.
    pub fn note_picked(&mut self, verse: Ref, now: Instant) {
        self.picked = Some((verse.0, verse.1));
        self.note_shown(verse, now);
    }

    /// A verse of this chapter was shown or named, whatever found it (verse
    /// 0 for the chapter alone).
    pub fn note_shown(&mut self, (book, chapter, verse): Ref, now: Instant) {
        self.unheard = None;
        self.unheard_preview = None;
        self.last_final = None;
        self.found.push(((book, chapter, verse), now));
        if let Some(c) = self.chapters.iter_mut().find(|c| (c.book, c.chapter) == (book, chapter)) {
            if now.duration_since(c.last) >= SAME_MENTION {
                c.mentions += 1;
            }
            c.last = now;
            return;
        }
        self.chapters.push(Chapter { book, chapter, mentions: 1, last: now });
        if self.chapters.len() > MOST {
            let least = (0..MOST).min_by_key(|&i| {
                let c = self.chapters[i];
                (self.picked == Some((c.book, c.chapter)), c.mentions, c.last)
            });
            if let Some(i) = least {
                self.chapters.remove(i);
            }
        }
    }

    fn forget_old(&mut self, now: Instant) {
        self.chapters.retain(|c| now.duration_since(c.last) < REMEMBERED);
        self.found.retain(|(_, at)| now.duration_since(*at) < REPEAT_WAIT);
        let known = |p: &(i32, i32)| self.chapters.iter().any(|c| (c.book, c.chapter) == *p);
        self.picked = self.picked.filter(known);
    }

    /// The chapter a bare verse number belongs to. `None` when it could be
    /// one of several: a verse from the wrong chapter is worse than none.
    fn main(&self) -> Option<(i32, i32)> {
        if self.picked.is_some() {
            return self.picked;
        }
        let top = self.chapters.iter().max_by_key(|c| c.mentions)?;
        self.chapters
            .iter()
            .all(|c| (c.book, c.chapter) == (top.book, top.chapter) || c.mentions * 2 <= top.mentions)
            .then_some((top.book, top.chapter))
    }

    /// The verse of the passage meant by a finished phrase in which no
    /// reference and no verse was found.
    pub fn hear(&mut self, index: &VerseIndex, text: &str, now: Instant) -> Option<QuoteMatch> {
        if !has_malayalam(text) {
            return None;
        }
        self.forget_old(now);
        let joined = self
            .last_final
            .replace((text.to_string(), now))
            .filter(|(_, at)| now.duration_since(*at) < JOIN_GAP)
            .map(|(before, _)| format!("{before} {text}"));
        if self.belongs_elsewhere(text) {
            self.unheard = Some(now);
        }
        self.preview = None;
        let blocked = self.unheard.is_some_and(|at| now.duration_since(at) < UNHEARD_WAIT);
        let m = self.find(index, text, joined.as_deref(), blocked)?;
        self.note_shown((m.book, m.chapter, m.verse), now);
        Some(m)
    }

    /// The same for a live preview, which comes seconds before the finished
    /// phrase but misreads more: two in a row must give the same verse.
    /// `before` is the preview of the phrase before, when that one is still
    /// being written. `phrase` tells the phrases apart.
    pub fn hear_preview(
        &mut self,
        index: &VerseIndex,
        phrase: u64,
        before: Option<&str>,
        text: &str,
        now: Instant,
    ) -> Option<QuoteMatch> {
        if !has_malayalam(text) {
            return None;
        }
        self.forget_old(now);
        let last = before.or_else(|| {
            self.last_final.as_ref().filter(|(_, at)| now.duration_since(*at) < JOIN_GAP).map(|(t, _)| t.as_str())
        });
        let joined = last.map(|before| format!("{before} {text}"));
        if self.belongs_elsewhere(text) || before.is_some_and(|b| self.belongs_elsewhere(b)) {
            self.unheard_preview = Some(now);
        }
        let blocked =
            [self.unheard, self.unheard_preview].into_iter().flatten().any(|at| now.duration_since(at) < UNHEARD_WAIT);
        let found = self.find(index, text, joined.as_deref(), blocked);
        let seen = found.as_ref().map(|m| (phrase, (m.book, m.chapter, m.verse)));
        let again = std::mem::replace(&mut self.preview, seen) == seen;
        let m = found.filter(|_| again)?;
        let last_final = self.last_final.take();
        self.note_shown((m.book, m.chapter, m.verse), now);
        self.last_final = last_final;
        Some(m)
    }

    /// Whether a book or chapter of its own is named: verse numbers near it
    /// are not the passage's.
    fn belongs_elsewhere(&self, text: &str) -> bool {
        let main_book = self.main().map_or("", |(book, _)| {
            crate::direct::books::BOOKS.iter().find(|b| b.number == book).map_or("", |b| b.name)
        });
        ends_with_unheard_book(text)
            || names_chapter(text)
            || names_numbered_title(text)
            || names_other_book(text, main_book)
    }

    fn find(&self, index: &VerseIndex, text: &str, joined: Option<&str>, blocked: bool) -> Option<QuoteMatch> {
        let bare = || {
            if blocked {
                return None;
            }
            let (book, chapter) = self.main()?;
            let verse = bare_verse_number(text)?;
            index.contains((book, chapter, verse)).then_some(QuoteMatch {
                book,
                chapter,
                verse,
                spoken_share: 0.0,
                verse_share: 0.0,
            })
        };
        self.read_out(index, text, joined, spoken_verse_number(text))
            .or_else(bare)
            .filter(|m| !self.found.iter().any(|(r, _)| *r == (m.book, m.chapter, m.verse)))
    }

    fn read_out(&self, index: &VerseIndex, text: &str, joined: Option<&str>, number: Option<i32>) -> Option<QuoteMatch> {
        let latest = joined.unwrap_or(text);
        let words: Vec<&str> = latest.split_whitespace().collect();
        let tails = TAILS.iter().filter_map(|&n| Some(words.get(words.len().checked_sub(n)?..)?.join(" ")));
        let own = text.split_whitespace().count();
        let mut looks = [Some(text), joined]
            .into_iter()
            .flatten()
            .map(str::to_string)
            .chain(tails)
            .chain(SHORT.iter().flat_map(|&n| {
                // Only those that reach into the newest phrase.
                words.windows(n).skip(words.len().saturating_sub(own + n - 1)).map(|w| w.join(" "))
            }));
        looks
            .find_map(|t| self.chapters.iter().find_map(|c| index.find_in_chapter(&t, (c.book, c.chapter), number)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Sermon on Psalm 126, live test 2026-12-27; verse texts are ML1910.
    fn index() -> VerseIndex {
        VerseIndex::new(vec![
            (19, 126, 3, "യഹോവ ഞങ്ങളിൽ വങ്കാര്യങ്ങളെ ചെയ്തിരിക്കുന്നു; അതുകൊണ്ടു ഞങ്ങൾ സന്തോഷിക്കുന്നു."),
            (19, 126, 4, "യഹോവേ, തെക്കെനാട്ടിലെ തോടുകളെപ്പോലെ ഞങ്ങളുടെ പ്രവാസികളെ മടക്കിവരുത്തേണമേ."),
            (19, 126, 5, "കണ്ണുനീരോടെ വിതെക്കുന്നവർ ആർപ്പോടെ കൊയ്യും."),
            (43, 3, 3, "യേശു അവനോടു: ആമേൻ, ആമേൻ, ഞാൻ നിന്നോടു പറയുന്നു: പുതുതായി ജനിച്ചില്ല എങ്കിൽ ദൈവരാജ്യം കാണ്മാൻ ആർക്കും കഴികയില്ല എന്നു ഉത്തരം പറഞ്ഞു."),
        ])
    }

    fn hear(p: &mut Passage, text: &str, now: Instant) -> Option<Ref> {
        p.hear(&index(), text, now).map(|m| (m.book, m.chapter, m.verse))
    }

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn a_verse_number_belongs_to_the_passage() {
        let (mut p, t) = (Passage::new(), Instant::now());
        assert_eq!(hear(&mut p, "മൂന്നാമത്തെ വാക്യം", t), None, "no passage yet");
        p.note_picked((19, 126, 1), t);
        assert_eq!(hear(&mut p, "ഹാലേലുയ്യ ആ മൂന്നാമത്തെ വാക്യം എന്നാ പറഞ്ഞത്", t + MIN * 20), Some((19, 126, 3)));
        assert_eq!(hear(&mut p, "ഇതിനകത്ത് നാലും അഞ്ചും വാക്യങ്ങൾ നമ്മളെ", t + MIN * 22), Some((19, 126, 4)));
        assert_eq!(hear(&mut p, "രണ്ട് വാക്യങ്ങൾ വായിക്കാം", t + MIN * 23), None, "a count");
        assert_eq!(hear(&mut p, "ഒൻപതാം വാക്യം", t + MIN * 24), None, "no such verse");
        assert_eq!(hear(&mut p, "മൂന്നാമത്തെ വാക്യം", t + MIN * 90), None, "long ago");
    }

    #[test]
    fn previews_must_agree_twice() {
        let (mut p, t) = (Passage::new(), Instant::now());
        let s = Duration::from_secs(1);
        let mut see = |p: &mut Passage, phrase, text: &str, at| {
            p.hear_preview(&index(), phrase, None, text, at).map(|m| (m.book, m.chapter, m.verse))
        };
        p.note_picked((19, 126, 1), t);
        let (third, fourth) = ("ആ മൂന്നാമത്തെ വാക്യം", "ആ നാലാമത്തെ വാക്യം");
        assert_eq!(see(&mut p, 1, third, t + s), None, "seen once");
        assert_eq!(see(&mut p, 1, fourth, t + s * 2), None, "another number");
        assert_eq!(see(&mut p, 1, third, t + s * 3), None);
        assert_eq!(see(&mut p, 2, third, t + s * 4), None, "another phrase");
        assert_eq!(see(&mut p, 2, third, t + s * 5), Some((19, 126, 3)));
        // The finished phrase does not show it again, but corrects it.
        assert_eq!(hear(&mut p, third, t + s * 9), None);
        assert_eq!(hear(&mut p, fourth, t + s * 10), Some((19, 126, 4)));
        // Live test 2026-12-23: another book named in a preview before.
        let t = t + MIN * 5;
        assert_eq!(see(&mut p, 3, "യോഹന്നാൻ എഴുതിയ ഒന്നാം ലേഖനം", t), None);
        assert_eq!(see(&mut p, 4, third, t + s), None);
        assert_eq!(see(&mut p, 4, third, t + s * 2), None);
        let t = t + MIN;
        assert_eq!(see(&mut p, 5, "ഒന്നാം ലേഖനം", t), None);
        assert_eq!(see(&mut p, 6, third, t + s), None);
        assert_eq!(see(&mut p, 6, third, t + s * 2), None);
    }

    #[test]
    fn a_short_verse_is_found_among_other_words() {
        let (mut p, t) = (Passage::new(), Instant::now());
        let said = "കണ്ണുനീരോട് വിതയ്ക്കുന്നവൻ ആർപ്പോട് കൊയ്യാൻ സാധ്യതയുണ്ട് ആണോ";
        p.note_picked((43, 3, 1), t);
        assert_eq!(hear(&mut p, said, t), None, "not in John 3");
        p.note_shown((19, 126, 0), t);
        assert_eq!(hear(&mut p, said, t + MIN), Some((19, 126, 5)));
        assert_eq!(hear(&mut p, said, t + MIN + MIN / 2), None, "just shown");
    }

    #[test]
    fn no_guess_between_two_passages_or_after_another_book() {
        let (mut p, t) = (Passage::new(), Instant::now());
        p.note_shown((19, 126, 1), t);
        p.note_shown((43, 3, 1), t + MIN);
        assert_eq!(hear(&mut p, "മൂന്നാം വാക്യം", t + MIN * 3), None);
        p.note_shown((19, 126, 1), t + MIN * 4);
        assert_eq!(hear(&mut p, "മൂന്നാം വാക്യം", t + MIN * 6), Some((19, 126, 3)));
        // Live test 2026-12-23: a letter named, its chapter not.
        assert_eq!(hear(&mut p, "യോഹന്നാൻ എഴുതിയ ഒന്നാം ലേഖനം", t + MIN * 8), None);
        assert_eq!(hear(&mut p, "നാലാം വാക്യം", t + MIN * 8 + Duration::from_secs(1)), None);
    }
}
