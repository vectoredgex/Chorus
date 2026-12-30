//! The passage a sermon is about.
//!
//! A preacher names the chapter once ("Psalm 126") and then, for half an
//! hour, says only "the third verse" or repeats half a verse from it. The
//! chapters named, read or picked by hand are remembered here, so both can
//! still be found.

use std::time::{Duration, Instant};

use chorus_refparse::malayalam::{
    asks_for_next_verse, bare_verse_number, bookless_reference, ends_with_unheard_book, has_malayalam, lead_in, may_mean, named_book, read_as, names_chapter, names_numbered_title, names_other_book, spoken_verse_number, turns_to_other_book, LeadIn, QuoteMatch, VerseIndex,
};

use crate::malayalam_quotes::Ref;

/// How long a chapter is remembered after it last came up.
const REMEMBERED: Duration = Duration::from_secs(40 * 60);
/// Chapters remembered at a time.
const MOST: usize = 4;
/// Passages that can be typed in before the service.
const MOST_PLANNED: usize = 12;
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
/// "Let us come to Deuteronomy" ... "chapter 1, verse 6": how long that book
/// is the one meant.
const NAMED_BOOK_WAIT: Duration = Duration::from_secs(40);
/// How long a bare verse number goes with the chapter on screen, as in
/// `DirectDetector`.
const ON_SCREEN: Duration = Duration::from_secs(90);
/// The same when the sermon moves through the chapters of one book.
const SAME_BOOK: Duration = Duration::from_secs(10 * 60);
/// Verses remembered with the phrase that gave them.
const MOST_SHOWN: usize = 8;
/// Matthew to John.
const GOSPELS: std::ops::RangeInclusive<i32> = 40..=43;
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
    /// The chapters typed in before the service (chapter 0: the whole book).
    /// They are not forgotten.
    planned: Vec<(i32, i32)>,
    /// When a book was named last, clearly or not, and which planned ones it
    /// may be: a chapter without a book is from one of those then.
    named: Option<(Instant, Vec<i32>)>,
    /// The chapter picked by hand last; it counts above those heard.
    picked: Option<(i32, i32)>,
    unheard: Option<Instant>,
    /// When another book was named, or one that could not be made out: a
    /// chapter without a book is not from the sermon's book then.
    other_book: Option<Instant>,
    /// The same, seen in a preview: it only holds back other previews.
    unheard_preview: Option<Instant>,
    last_final: Option<(String, Instant)>,
    found: Vec<(Ref, Instant)>,
    /// What the last preview of each phrase gave. Two phrases are previewed
    /// in turns while the accurate engine writes the older one.
    previews: Vec<(u64, Ref)>,
    /// The book named last, clearly and without a chapter.
    book_named: Option<(i32, Instant)>,
    /// The phrase being read, and the newest one seen.
    phrase: u64,
    newest: u64,
    /// The latest verses shown or named, with the phrase that gave them.
    shown: Vec<(u64, Ref)>,
    /// The newest phrase when a verse was last picked by hand: whoever did
    /// that may have acted on "the next verse" already.
    picked_in: Option<u64>,
}

impl Passage {
    pub const fn new() -> Self {
        Self { chapters: Vec::new(), planned: Vec::new(), named: None, picked: None, unheard: None, other_book: None, unheard_preview: None, last_final: None, found: Vec::new(), previews: Vec::new(), book_named: None, phrase: 0, newest: 0, shown: Vec::new(), picked_in: None }
    }

    /// The passages the preacher is going to use, as (book, chapter), typed in
    /// before the service. Chapter 0 stands for the whole book.
    pub fn plan(&mut self, passages: &[(i32, i32)]) {
        self.planned.clear();
        for &p in passages {
            if !self.planned.contains(&p) && self.planned.len() < MOST_PLANNED {
                self.planned.push(p);
            }
        }
        self.named = None;
    }

    /// A verse was put on the screen by hand.
    pub fn note_picked(&mut self, verse: Ref, now: Instant) {
        self.picked = Some((verse.0, verse.1));
        self.phrase = 0;
        self.picked_in = Some(self.newest);
        self.note_shown(verse, now);
    }

    /// The engine was started again and counts its phrases from 1.
    pub fn restart(&mut self) {
        self.phrase = 0;
        self.newest = 0;
        self.picked_in = None;
        self.previews.clear();
        self.shown.iter_mut().for_each(|(phrase, _)| *phrase = 0);
    }

    /// This text of a phrase is looked at now, whatever is found in it.
    /// Phrases are counted from 1; 0 is an engine that does not count them.
    pub fn begin(&mut self, phrase: u64, text: &str, now: Instant) {
        self.note_book_named(text, now);
        self.phrase = phrase;
        self.newest = self.newest.max(phrase);
    }

    /// The verse "the next verse" said in `phrase` goes on from: the last one
    /// that came from an earlier phrase.
    fn before_phrase(&self, phrase: u64) -> Option<Ref> {
        self.shown.iter().rev().find(|(p, _)| *p == 0 || *p < phrase).map(|(_, r)| *r)
    }

    /// Where the finished text of `phrase` must go on from when a preview of it
    /// has shown a verse already: for "the next verse" the one before, or it
    /// would go on twice, and for a verse number the chapter the preview took.
    pub fn go_on_from(&self, phrase: u64, text: &str) -> Option<Ref> {
        if phrase == 0 {
            return None;
        }
        if asks_for_next_verse(text) {
            let base = self.before_phrase(phrase)?;
            return self.shown.contains(&(phrase, (base.0, base.1, base.2 + 1))).then_some(base);
        }
        let verse = bare_verse_number(text)?;
        // The verse before it: "the next verse, the 30th" says one verse twice.
        self.shown.iter().find(|(p, r)| *p == phrase && r.2 == verse).map(|(_, r)| (r.0, r.1, (verse - 1).max(1)))
    }

    /// "The next verse", in a preview.
    fn next_verse(&self, index: &VerseIndex, phrase: u64, text: &str) -> Option<QuoteMatch> {
        if phrase == 0 || self.picked_in.is_some_and(|p| phrase <= p) || !asks_for_next_verse(text) || self.belongs_elsewhere(text) {
            return None;
        }
        let (book, chapter, verse) = self.before_phrase(phrase).filter(|r| r.2 > 0)?;
        let next = [(book, chapter, verse + 1), (book, chapter + 1, 1)].into_iter().find(|&r| index.contains(r))?;
        Some(QuoteMatch { book: next.0, chapter: next.1, verse: next.2, spoken_share: 0.0, verse_share: 0.0 })
    }

    /// A verse of this chapter was shown or named, whatever found it (verse
    /// 0 for the chapter alone).
    pub fn note_shown(&mut self, (book, chapter, verse): Ref, now: Instant) {
        self.unheard = None;
        self.other_book = None;
        self.named = None;
        self.unheard_preview = None;
        self.last_final = None;
        if verse > 0 {
            self.book_named = None;
        }
        self.found.push(((book, chapter, verse), now));
        if self.shown.last().is_none_or(|(_, r)| *r != (book, chapter, verse)) {
            self.shown.push((self.phrase, (book, chapter, verse)));
            if self.shown.len() > MOST_SHOWN {
                self.shown.remove(0);
            }
        }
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
        // The only chapter planned, until another one comes up.
        if let ([], &[(book, chapter @ 1..)]) = (self.chapters.as_slice(), self.planned.as_slice()) {
            return Some((book, chapter));
        }
        let top = self.chapters.iter().max_by_key(|c| c.mentions)?;
        self.chapters
            .iter()
            .all(|c| (c.book, c.chapter) == (top.book, top.chapter) || c.mentions * 2 <= top.mentions)
            .then_some((top.book, top.chapter))
    }

    /// The book the sermon is in, when that is clear: the one that came up
    /// last, and far more often than any other. `sure` asks for more than one
    /// mention.
    fn main_book(&self, sure: bool) -> Option<i32> {
        let mentions = |book: i32| self.chapters.iter().filter(|c| c.book == book).map(|c| c.mentions).sum::<u32>();
        let book = self.chapters.iter().max_by_key(|c| c.last)?.book;
        let said = mentions(book);
        let clear = self.chapters.iter().all(|c| c.book == book || mentions(c.book) * 2 <= said);
        // Or some of its verses, one soon after the other.
        let read = || self.shown.iter().filter(|(_, r)| r.0 == book && r.2 > 0).count() >= 3;
        (clear && (!sure || said >= 2 || read())).then_some(book)
    }

    /// "Chapter 6, verse 8" with no book, or with one that can't be made out,
    /// is the only planned passage it fits.
    fn of_the_plan(&self, index: &VerseIndex, text: &str, joined: Option<&str>, now: Instant) -> Option<QuoteMatch> {
        if self.planned.is_empty() {
            return None;
        }
        let named = self.named.as_ref().filter(|(at, _)| now.duration_since(*at) < UNHEARD_WAIT);
        if let Some(m) = self.unclear_book_of_the_plan(index, text) {
            return Some(m);
        }
        let (text, said) = bookless_reference(text)
            .map(|b| (text, b))
            .or_else(|| joined.and_then(|j| bookless_reference(j).map(|b| (j, b))))?;
        let (chapter, verse) = (i32::from(said.chapter), i32::from(said.verse));
        // Said before a pause, a book's name is at the end of the phrase before.
        let whole = joined.filter(|j| bookless_reference(j).is_some_and(|b| (b.chapter, b.verse) == (said.chapter, said.verse)));
        let texts = [Some(text), whole];
        let fits = |book: i32| {
            named.is_none_or(|(_, books)| books.contains(&book)) && texts.iter().flatten().all(|t| match lead_in(t) {
                Some(LeadIn::Unclear | LeadIn::Unknown) => may_mean(t, book_name(book)),
                Some(LeadIn::Speech | LeadIn::Nothing) => !names_other_book(t, book_name(book)),
                None => false,
            }) && (!said.gospel || GOSPELS.contains(&book))
        };
        let mut books = self
            .planned
            .iter()
            .filter(|&&(b, c)| (c == 0 || c == chapter) && index.contains((b, chapter, verse)))
            .map(|&(b, _)| b)
            .filter(|&b| fits(b));
        let book = books.next()?;
        books.all(|b| b == book).then_some(QuoteMatch { book, chapter, verse, spoken_share: 0.0, verse_share: 0.0 })
    }

    /// A reference with a book that can't be made out but sounds like a planned
    /// one, whose chapter is planned too.
    fn unclear_book_of_the_plan(&self, index: &VerseIndex, text: &str) -> Option<QuoteMatch> {
        let mut found: Vec<Ref> = Vec::new();
        for &(book, chapter) in &self.planned {
            for read in read_as(text, book_name(book)) {
                let refs = chorus_refparse::detect(&read);
                let Some(r) = refs.iter().map(|d| d.reference).rfind(|r| i32::from(r.book) == book) else { continue };
                let verse = (book, i32::from(r.chapter), r.verse_start.map_or(0, i32::from));
                if (chapter == 0 || chapter == verse.1) && index.contains(verse) && !found.contains(&verse) {
                    found.push(verse);
                }
            }
        }
        let [(book, chapter, verse)] = found[..] else { return None };
        Some(QuoteMatch { book, chapter, verse, spoken_share: 0.0, verse_share: 0.0 })
    }

    /// The planned books that the book named in the text may be. `None` when
    /// it names none.
    fn planned_books_named(&self, text: &str) -> Option<Vec<i32>> {
        let unclear = matches!(lead_in(text), Some(LeadIn::Unclear | LeadIn::Unknown));
        let numbered = names_numbered_title(text);
        if self.planned.is_empty() || !(unclear || numbered || ends_with_unheard_book(text) || names_other_book(text, "")) {
            return None;
        }
        let may_be = |&book: &i32| {
            let name = book_name(book);
            !names_other_book(text, name)
                && (!numbered || name.starts_with(|c: char| c.is_ascii_digit()))
                && (!unclear || may_mean(text, name))
        };
        Some(self.planned.iter().map(|&(book, _)| book).filter(may_be).collect())
    }

    /// "Chapter 6, verse 8" with no book is from the book the sermon is in
    /// (live sermon 2026-12-29: Genesis 6:8 never shown), unless the word
    /// before it may be the name of another one.
    fn of_the_book(&self, index: &VerseIndex, text: &str, joined: Option<&str>, preview: bool, now: Instant) -> Option<QuoteMatch> {
        // "Let us come to Deuteronomy" a moment ago.
        let named = self.book_named.filter(|(_, at)| now.duration_since(*at) < NAMED_BOOK_WAIT).map(|(book, _)| book);
        let named_another = |text: &str, book: i32| names_numbered_title(text) || names_other_book(text, book_name(book));
        if named.is_none() && self.other_book.is_some_and(|at| now.duration_since(at) < UNHEARD_WAIT) {
            return None;
        }
        let (text, said) = bookless_reference(text)
            .map(|b| (text, b))
            .or_else(|| joined.filter(|_| !preview).and_then(|j| bookless_reference(j).map(|b| (j, b))))?;
        let (chapter, verse) = (i32::from(said.chapter), i32::from(said.verse));
        let lead = match lead_in(text)? {
            // What the phrase before ended with, in a preview.
            LeadIn::Nothing if preview && named.is_none() => joined.and_then(lead_in).unwrap_or(LeadIn::Nothing),
            lead => lead,
        };
        let sure = match lead {
            LeadIn::Speech => false,
            // Its name may have been lost before the first word.
            LeadIn::Nothing if !preview || named.is_some() => true,
            // The chapter being read, or the one after it.
            LeadIn::Unknown if named.is_some() || self.goes_on_with(chapter) => false,
            LeadIn::Nothing | LeadIn::Unknown | LeadIn::Unclear => return None,
        };
        let book = named.or_else(|| self.main_book(sure)).filter(|&b| !said.gospel && !named_another(text, b))?;
        index.contains((book, chapter, verse)).then_some(QuoteMatch { book, chapter, verse, spoken_share: 0.0, verse_share: 0.0 })
    }

    /// Whether `chapter` is the one of the last verse, or the one after it.
    fn goes_on_with(&self, chapter: i32) -> bool {
        self.shown.last().is_some_and(|(_, r)| chapter == r.1 || chapter == r.1 + 1)
    }

    /// Remembers a book named without its chapter, until another one is.
    fn note_book_named(&mut self, text: &str, now: Instant) {
        if let Some(book) = named_book(text) {
            self.book_named = Some((i32::from(book), now));
        } else if ends_with_unheard_book(text) || names_numbered_title(text) {
            self.book_named = None;
        }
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
        let phrase = self.phrase;
        self.previews.retain(|(p, _)| *p > phrase);
        let blocked = self.unheard.is_some_and(|at| now.duration_since(at) < UNHEARD_WAIT);
        let m = self
            .find(index, text, joined.as_deref(), blocked, false, now)
            .or_else(|| self.of_the_plan(index, text, joined.as_deref(), now).filter(|m| self.is_new(m)))
            .or_else(|| self.of_the_book(index, text, joined.as_deref(), false, now).filter(|m| self.is_new(m)));
        if self.names_another_book(text) {
            self.other_book = Some(now);
        }
        if let Some(books) = self.planned_books_named(text) {
            self.named = Some((now, books));
        }
        let m = m?;
        self.note_shown((m.book, m.chapter, m.verse), now);
        Some(m)
    }

    /// The same for a live preview, which comes seconds before the finished
    /// phrase but misreads more: two in a row must give the same verse.
    /// `before` is the preview of the phrase before, when that one is still
    /// being written. `phrase` tells the phrases apart. `whole`: the phrase is
    /// over and this is all of it, so one look will do.
    pub fn hear_preview(
        &mut self,
        index: &VerseIndex,
        phrase: u64,
        before: Option<&str>,
        text: &str,
        whole: bool,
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
        let found = self
            .next_verse(index, phrase, text)
            .filter(|m| self.is_new(m))
            .or_else(|| self.find(index, text, joined.as_deref(), blocked, true, now))
            .or_else(|| {
                let clear = before.is_none_or(|b| self.planned_books_named(b).is_none());
                clear.then(|| self.of_the_plan(index, text, joined.as_deref(), now)).flatten().filter(|m| self.is_new(m))
            })
            .or_else(|| {
                let clear = self.book_named.is_some() || !before.is_some_and(|b| self.names_another_book(b));
                clear.then(|| self.of_the_book(index, text, joined.as_deref(), true, now)).flatten().filter(|m| self.is_new(m))
            });
        let seen = found.as_ref().map(|m| (phrase, (m.book, m.chapter, m.verse)));
        let again = seen.is_some_and(|s| self.previews.contains(&s));
        self.previews.retain(|(p, _)| *p != phrase && p + 3 > phrase);
        self.previews.extend(seen);
        let m = found.filter(|_| again || whole)?;
        let last_final = self.last_final.take();
        self.note_shown((m.book, m.chapter, m.verse), now);
        self.last_final = last_final;
        Some(m)
    }

    /// Whether a book or chapter of its own is named: verse numbers near it
    /// are not the passage's.
    fn belongs_elsewhere(&self, text: &str) -> bool {
        let main_book = self.main().map_or("", |(book, _)| book_name(book));
        ends_with_unheard_book(text)
            || names_chapter(text)
            || names_numbered_title(text)
            || turns_to_other_book(text, main_book)
    }

    /// Whether a book other than the sermon's is named, clearly or not.
    fn names_another_book(&self, text: &str) -> bool {
        let book = self.main_book(false).map_or("", book_name);
        ends_with_unheard_book(text)
            || names_numbered_title(text)
            || turns_to_other_book(text, book)
            || matches!(lead_in(text), Some(LeadIn::Unclear | LeadIn::Unknown))
    }

    /// Not found a moment ago.
    fn is_new(&self, m: &QuoteMatch) -> bool {
        !self.found.iter().any(|(r, _)| *r == (m.book, m.chapter, m.verse))
    }

    /// The chapter shown last, for a verse number when no chapter stands out.
    /// In a preview, a moment ago is enough: the finished text will be read
    /// that way too. Longer when the sermon went on to it in the same book.
    fn on_screen(&self, now: Instant, preview: bool) -> Option<(i32, i32)> {
        let on = self.shown.last().map(|(_, r)| (r.0, r.1))?;
        let since = now.duration_since(self.chapters.iter().find(|c| (c.book, c.chapter) == on)?.last);
        let most = self.chapters.iter().map(|c| c.mentions).max()?;
        let same_book = self.chapters.iter().all(|c| c.book == on.0 || c.mentions * 2 <= most);
        (preview && since < ON_SCREEN || same_book && since < SAME_BOOK).then_some(on)
    }

    fn find(&self, index: &VerseIndex, text: &str, joined: Option<&str>, blocked: bool, preview: bool, now: Instant) -> Option<QuoteMatch> {
        let bare = || {
            if blocked {
                return None;
            }
            let (book, chapter) = self.main().or_else(|| self.on_screen(now, preview))?;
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
            .filter(|m| self.is_new(m))
    }

    /// The chapters whose verses may be read out: those that came up, then
    /// those planned.
    fn known(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        let heard = self.chapters.iter().map(|c| (c.book, c.chapter));
        let new = |p: &&(i32, i32)| p.1 > 0 && !self.chapters.iter().any(|c| (c.book, c.chapter) == **p);
        heard.chain(self.planned.iter().filter(new).copied())
    }

    fn read_out(&self, index: &VerseIndex, text: &str, joined: Option<&str>, number: Option<i32>) -> Option<QuoteMatch> {
        let latest = joined.unwrap_or(text);
        let chapters = index.may_hold(latest, self.known());
        if chapters.is_empty() {
            return None;
        }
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
            .find_map(|t| chapters.iter().find_map(|&c| index.find_in_chapter(&t, c, number)))
    }
}

fn book_name(number: i32) -> &'static str {
    crate::direct::books::BOOKS.iter().find(|b| b.number == number).map_or("", |b| b.name)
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
            (1, 5, 22, "മെഥൂശലഹിനെ ജനിപ്പിച്ച ശേഷം ഹാനോൿ മൂന്നൂറു സംവത്സരം ദൈവത്തോടുകൂടെ നടക്കയും"),
            (1, 6, 8, "എന്നാൽ നോഹെക്കു യഹോവയുടെ കൃപ ലഭിച്ചു."),
            (43, 6, 8, "ശിഷ്യന്മാരിൽ ഒരുത്തനായി ശിമോൻ പത്രൊസിന്റെ സഹോദരനായ അന്ത്രെയാസ് അവനോടു:"),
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
        let see = |p: &mut Passage, phrase, text: &str, at| {
            p.hear_preview(&index(), phrase, None, text, false, at).map(|m| (m.book, m.chapter, m.verse))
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

    // Live sermon on Noah, 2026-12-29: no book said, Genesis meant.
    #[test]
    fn a_chapter_without_a_book_is_from_the_sermons_book() {
        const GEN_5_22: &str = "കൃപ നോഹയ്ക്ക് ലഭിക്കുകയാണ് ആൻറ്റി അതിൻ്റെ അഞ്ചാം അദ്ധ്യായം ഇരുപത്തിരണ്ടാമത്തെ വാക്യം ഒന്ന് വായിച്ചാട്ടെ";
        const GEN_6_8: &str = "ഒരു കാലഘട്ടമായിരുന്നു ആറാം അധ്യായം എട്ടാമത്തെ വാക്യം ഒന്ന് വായിച്ചാട്ടെ അവിടെ മുതലാണ്";
        const BARE_6_8: &str = "ആറാം അധ്യായം എട്ടാമത്തെ വാക്യം";
        let (mut p, t) = (Passage::new(), Instant::now());
        assert_eq!(hear(&mut p, GEN_6_8, t), None, "no book yet");
        p.note_shown((1, 7, 9), t + MIN);
        assert_eq!(hear(&mut p, BARE_6_8, t + MIN * 2), None, "a book name may be lost, Genesis named once");
        assert_eq!(hear(&mut p, GEN_5_22, t + MIN * 4), Some((1, 5, 22)));
        assert_eq!(hear(&mut p, GEN_6_8, t + MIN * 6), Some((1, 6, 8)));
        assert_eq!(hear(&mut p, GEN_6_8, t + MIN * 6), None, "just shown");
        assert_eq!(hear(&mut p, BARE_6_8, t + MIN * 8), Some((1, 6, 8)), "Genesis for minutes now");
        // In two pieces.
        assert_eq!(hear(&mut p, "ആറാം അധ്യായം", t + MIN * 10), None);
        assert_eq!(hear(&mut p, "എട്ടാമത്തെ വാക്യം", t + MIN * 10 + Duration::from_secs(3)), Some((1, 6, 8)));
        // Previews: twice the same, and never when the chapter comes first.
        let (a, b) = (t + MIN * 12, t + MIN * 12 + Duration::from_secs(1));
        assert!(p.hear_preview(&index(), 1, None, BARE_6_8, false, a).is_none());
        assert!(p.hear_preview(&index(), 1, None, BARE_6_8, false, b).is_none());
        assert!(p.hear_preview(&index(), 2, None, GEN_6_8, false, a).is_none());
        assert!(p.hear_preview(&index(), 2, None, GEN_6_8, false, b).is_some());
    }

    #[test]
    fn a_chapter_after_an_unclear_book_is_not_from_the_sermons_book() {
        let (mut p, t) = (Passage::new(), Instant::now());
        p.note_shown((1, 7, 9), t);
        p.note_shown((1, 5, 22), t);
        let later = |m: u32| t + MIN * m;
        for (m, said) in [
            (1, "നിശയാവ് ആറാം അധ്യായം എട്ടാം വാക്യം"),
            (3, "ബിസിനസ് വിശേഷം ആറാം അധ്യായത്തിന്റെ എട്ടാമത്തെ വാക്യം"),
            (5, "പുസ്തകം ആറാം അധ്യായം അതിൻ്റെ എട്ടാമത്തെ വാക്യം"),
            (7, "സുവിശേഷം ആറാം അധ്യായം എട്ടാം വാക്യം"),
        ] {
            assert_eq!(hear(&mut p, said, later(m)), None, "{said}");
        }
        // The unclear book was named just before the pause.
        assert_eq!(hear(&mut p, "യോഹന്നാൻ എഴുതിയ ഒന്നാം ലേഖനം", later(9)), None);
        assert_eq!(hear(&mut p, "ആറാം അധ്യായം എട്ടാം വാക്യം", later(9) + Duration::from_secs(3)), None);
        assert_eq!(hear(&mut p, "ആറാം അധ്യായം എട്ടാം വാക്യം", later(11)), Some((1, 6, 8)));
        // Another book has come up: which one is meant is not clear.
        p.note_shown((43, 3, 3), later(13));
        assert_eq!(hear(&mut p, "ആയിരുന്നു ആറാം അധ്യായം എട്ടാം വാക്യം", later(15)), None);
    }

    // Live sermon 2026-12-30: what the finished text gave seconds later.
    #[test]
    fn short_requests_show_at_the_first_whole_look() {
        let (mut p, t) = (Passage::new(), Instant::now());
        let s = Duration::from_secs(1);
        let look = |p: &mut Passage, phrase: u64, text: &str, at: Instant| {
            p.begin(phrase, text, at);
            p.hear_preview(&index(), phrase, Some(""), text, true, at).map(|m| (m.book, m.chapter, m.verse))
        };
        p.begin(1, "", t);
        p.note_shown((19, 126, 3), t);
        assert_eq!(look(&mut p, 2, "ആൻറ്റി അടുത്ത വാക്കിയൊന്ന് വായിച്ചാട്ടെ", t + s * 9), Some((19, 126, 4)), "next verse");
        // The finished text goes on from the verse before, not twice.
        assert_eq!(p.go_on_from(2, "അടുത്ത വാക്യം ഒന്ന് വായിച്ചാട്ടെ"), Some((19, 126, 3)));
        assert_eq!(p.go_on_from(3, "അടുത്ത വാക്യം ഒന്ന് വായിച്ചാട്ടെ"), None, "a new request");
        assert_eq!(look(&mut p, 3, "അതിന്റെ അഞ്ചാമത്തെ വാക്ക് ഒന്ന് വായിച്ചാട്ടെ", t + s * 20), Some((19, 126, 5)), "verse 5");
        assert_eq!(p.go_on_from(3, "അതിന്റെ അഞ്ചാമത്തെ വാക്യം"), Some((19, 126, 4)));
        // Picked by hand while it was said: whoever did that heard it too.
        p.note_picked((19, 126, 3), t + s * 30);
        assert_eq!(look(&mut p, 3, "അടുത്ത വാക്യം", t + s * 31), None);
        // The engine is started again and counts from 1.
        p.restart();
        assert_eq!(look(&mut p, 1, "അടുത്ത വാക്യം", t + MIN * 3), Some((19, 126, 4)));
    }

    #[test]
    fn a_book_named_first_and_its_chapter_after_a_pause() {
        let (mut p, t) = (Passage::new(), Instant::now());
        let s = Duration::from_secs(1);
        p.note_shown((43, 3, 3), t);
        p.begin(4, "ഇനി ഉൽപ്പത്തി പുസ്തകത്തിലേക്ക് വരാം", t + MIN);
        assert_eq!(hear(&mut p, "ഇനി ഉൽപ്പത്തി പുസ്തകത്തിലേക്ക് വരാം", t + MIN), None);
        p.begin(5, "ആറാം മധ്യായ എട്ടാമത്തെ വാക്യം", t + MIN + s * 4);
        assert_eq!(hear(&mut p, "ആറാം മധ്യായ എട്ടാമത്തെ വാക്യം", t + MIN + s * 4), Some((1, 6, 8)));
        // Too long ago.
        p.begin(6, "ഇനി യോഹന്നാൻ സുവിശേഷം", t + MIN * 3);
        p.begin(7, "ആറാം അധ്യായം എട്ടാമത്തെ വാക്യം", t + MIN * 5);
        assert_ne!(hear(&mut p, "ആറാം അധ്യായം എട്ടാമത്തെ വാക്യം", t + MIN * 5), Some((43, 6, 8)));
    }

    #[test]
    fn a_person_with_the_name_of_a_book_leaves_the_passage() {
        let (mut p, t) = (Passage::new(), Instant::now());
        let s = Duration::from_secs(1);
        p.note_shown((19, 126, 4), t);
        assert_eq!(hear(&mut p, "നൂന്റെ മകൻ യോശുവയും കാലേബും വസ്ത്രം കീറി", t + s * 5), None);
        assert_eq!(hear(&mut p, "മൂന്നാമത്തെ വാക്യം", t + s * 15), Some((19, 126, 3)));
    }

    // Two chapters of one book, neither far ahead: the last one is meant, for
    // longer than after a change of book.
    #[test]
    fn a_verse_number_goes_with_the_later_chapter_of_the_book() {
        let (mut p, t) = (Passage::new(), Instant::now());
        p.note_shown((1, 5, 22), t);
        p.note_shown((1, 6, 9), t + MIN);
        assert_eq!(hear(&mut p, "എട്ടാമത്തെ വാക്യം", t + MIN * 4), Some((1, 6, 8)));
        p.note_shown((19, 126, 3), t + MIN * 5);
        assert_eq!(hear(&mut p, "നാലാമത്തെ വാക്യം", t + MIN * 8), None);
    }

    // Typed in before the service.
    #[test]
    fn planned_passages() {
        let s = Duration::from_secs(1);
        let (mut p, t) = (Passage::new(), Instant::now());
        p.plan(&[(1, 5), (1, 6), (43, 3)]);
        // No book said, nothing shown yet.
        assert_eq!(hear(&mut p, "ആറാം അധ്യായം എട്ടാമത്തെ വാക്യം", t), Some((1, 6, 8)));
        // Genesis, misheard.
        assert_eq!(hear(&mut p, "ഉപ്പട്ടി പുസ്തകം അഞ്ചാം അധ്യായം ഇരുപത്തിരണ്ടാമത്തെ വാക്യം", t + MIN * 2), Some((1, 5, 22)));
        // A name before a pause, unclear or of another book.
        assert_eq!(hear(&mut p, "ഉപ്പട്ടി പുസ്തകം", t + MIN * 4), None);
        assert_eq!(hear(&mut p, "ആറാം അധ്യായം എട്ടാം വാക്യം", t + MIN * 4 + s * 3), Some((1, 6, 8)));
        for (m, before, said) in [
            (6, "", "നിശയാവ് ആറാം അധ്യായം എട്ടാം വാക്യം"),
            (8, "", "സുവിശേഷം ആറാം അധ്യായം എട്ടാം വാക്യം"),
            (10, "", "ഒന്നാം ലേഖനം ആറാം അധ്യായം എട്ടാം വാക്യം"),
            (12, "യെശയ്യാ പ്രവചനം", "ആറാം അധ്യായം എട്ടാം വാക്യം"),
            (14, "യോഹന്നാൻ എഴുതിയ ഒന്നാം ലേഖനം", "ആറാം അധ്യായം എട്ടാം വാക്യം"),
        ] {
            let t = t + MIN * m;
            if !before.is_empty() {
                assert_eq!(hear(&mut p, before, t), None);
            }
            assert_eq!(hear(&mut p, said, t + s * 3), None, "{before} {said}");
        }
        // The words of a reference without "chapter" and "verse".
        assert_eq!(hear(&mut p, "വോഹന്നാൻ മൂന്നിന്റെ മൂന്ന്", t + MIN * 15), Some((43, 3, 3)));
        // Not taken back by a chapter that isn't planned, and gone when cleared.
        assert_eq!(hear(&mut p, "സുവിശേഷം മൂന്നാം അധ്യായം മൂന്നാം വാക്യം", t + MIN * 16), Some((43, 3, 3)));
        // Named before the pause: John's first letter, not Genesis.
        p.plan(&[(1, 6), (62, 3)]);
        assert_eq!(hear(&mut p, "യോഹന്നാൻ എഴുതിയ ഒന്നാം ലേഖനം", t + MIN * 40), None);
        assert_eq!(hear(&mut p, "ആറാം അധ്യായം എട്ടാം വാക്യം", t + MIN * 40 + s * 10), None);
        p.plan(&[]);
        assert_eq!(hear(&mut p, "ഉപ്പട്ടി പുസ്തകം ആറാം അധ്യായം എട്ടാം വാക്യം", t + MIN * 60), None);
    }

    #[test]
    fn a_plan_that_fits_twice_says_nothing() {
        let (mut p, t) = (Passage::new(), Instant::now());
        p.plan(&[(1, 0), (43, 6)]);
        assert_eq!(hear(&mut p, "ആറാം അധ്യായം എട്ടാം വാക്യം", t), None, "Genesis or John");
        assert_eq!(hear(&mut p, "സുവിശേഷം ആറാം അധ്യായം എട്ടാം വാക്യം", t + MIN), Some((43, 6, 8)));
        assert_eq!(hear(&mut p, "അഞ്ചാം അധ്യായം ഇരുപത്തിരണ്ടാം വാക്യം", t + MIN * 3), Some((1, 5, 22)));
    }

    #[test]
    fn verses_of_a_planned_chapter_are_known() {
        let (mut p, t) = (Passage::new(), Instant::now());
        p.plan(&[(43, 3), (19, 126)]);
        let said = "കണ്ണുനീരോട് വിതയ്ക്കുന്നവൻ ആർപ്പോട് കൊയ്യാൻ സാധ്യതയുണ്ട് ആണോ";
        assert_eq!(hear(&mut p, "മൂന്നാം വാക്യം", t), None, "of two chapters");
        assert_eq!(hear(&mut p, said, t + MIN), Some((19, 126, 5)));
        p = Passage::new();
        p.plan(&[(19, 126)]);
        assert_eq!(hear(&mut p, "മൂന്നാം വാക്യം", t), Some((19, 126, 3)), "the only one");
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
