//! Malayalam verses recognised while they are read out.
//!
//! Looks at every live preview as well as finished phrases, so a verse can
//! show while the preacher is still reading it. A verse seen in a preview
//! must be seen again in the next look; a finished phrase is trusted alone.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use chorus_refparse::malayalam::{has_malayalam, spoken_verse_number, QuoteMatch, VerseIndex};

/// A pause longer than this separates two readings.
const JOIN_GAP: Duration = Duration::from_secs(8);
/// How long a verse number ("verse 24") helps to find the verse.
const NUMBER_WAIT: Duration = Duration::from_secs(20);
/// How long after a verse the next one is expected.
const READING_ON: Duration = Duration::from_secs(30);
/// How many of the latest words are tried on their own, for any verse and
/// for the next verse.
const TAILS: [usize; 2] = [12, 8];
const NEXT_TAILS: [usize; 4] = [10, 7, 5, 4];
/// A verse just found is not announced again for this long.
const REPEAT_WAIT: Duration = Duration::from_secs(20);

/// How long a verse read out overrides a misheard reference to it.
const CORRECTS_FOR: Duration = Duration::from_secs(10);

/// Book, chapter and verse numbers.
pub type Ref = (i32, i32, i32);

const fn key(m: &QuoteMatch) -> Ref {
    (m.book, m.chapter, m.verse)
}

/// Follows one speaker's transcripts and reports verses as they are read.
#[derive(Debug, Default)]
pub struct MalayalamQuotes {
    /// The previous finished phrase.
    last_final: Option<(String, Instant)>,
    /// The verse number heard last.
    number: Option<(i32, Instant)>,
    /// What the previous preview of the phrase being written matched, and the
    /// previous one running ahead of it. The two come in turns, so one must
    /// not make the other forget.
    preview: Option<Ref>,
    ahead: Option<Ref>,
    announced: VecDeque<(Ref, Instant)>,
    /// The verse on screen, which the speaker may read on from.
    current: Option<(Ref, Instant)>,
}

impl MalayalamQuotes {
    pub const fn new() -> Self {
        Self { last_final: None, number: None, preview: None, ahead: None, announced: VecDeque::new(), current: None }
    }

    /// Whether a verse just read out shows that a reference to `verse` was
    /// misheard: same verse number, other book or chapter ("Luke 8:24"
    /// heard while Matthew 7:24 is being read).
    pub fn contradicts(&self, book: i32, chapter: i32, verse: i32, now: Instant) -> bool {
        self.announced.iter().any(|((b, c, v), at)| {
            now.duration_since(*at) < CORRECTS_FOR && *v == verse && (*b, *c) != (book, chapter)
        })
    }

    /// The verse being read out, once it is certain.
    pub fn hear(&mut self, index: &VerseIndex, text: &str, is_final: bool, now: Instant) -> Option<QuoteMatch> {
        if !has_malayalam(text) {
            return None;
        }
        self.announced.retain(|(_, at)| now.duration_since(*at) < REPEAT_WAIT);
        // Previews misread numbers, so only a finished phrase counts later;
        // within a preview its own number is used.
        let own_number = spoken_verse_number(text);
        let number = own_number.or_else(|| {
            self.number.filter(|(_, at)| now.duration_since(*at) < NUMBER_WAIT).map(|(n, _)| n)
        });
        let joined = self
            .last_final
            .as_ref()
            .filter(|(_, at)| now.duration_since(*at) < JOIN_GAP)
            .map(|(before, _)| format!("{before} {text}"));
        let find = |t: &str| index.find(t).or_else(|| index.find_numbered(t, number?));
        let is_new = |m: &QuoteMatch| !self.announced.iter().any(|(r, _)| *r == key(m));
        let current = self.current.filter(|(_, at)| now.duration_since(*at) < READING_ON).map(|(r, _)| r);
        let latest = joined.as_deref().unwrap_or(text);
        // The phrase alone first; short ones are read with the one before.
        // Then only the latest words: someone reading on without a pause is
        // already in the next verse.
        let found = find(text)
            .filter(is_new)
            .or_else(|| find(joined.as_deref()?).filter(is_new))
            .or_else(|| TAILS.iter().find_map(|&n| find(last_words(latest, n)?).filter(is_new)))
            .or_else(|| {
                let current = current?;
                NEXT_TAILS.iter().find_map(|&n| {
                    index.find_next(last_words(latest, n).unwrap_or(latest), current).filter(is_new)
                })
            });

        // Verses with nearly the same wording: the one next in the reading
        // is the one meant (Deuteronomy 12:16, not 15:23).
        let found = found.map(|m| match current.and_then(|c| index.next_if_alike(latest, c, &m)) {
            Some(next) if is_new(&next) => next,
            _ => m,
        });

        if is_final {
            self.last_final = Some((text.to_string(), now));
            if let Some(n) = own_number {
                self.number = Some((n, now));
            }
        }
        let seen_before = std::mem::replace(
            &mut self.preview,
            if is_final { None } else { found.as_ref().map(key) },
        );
        let m = found?;
        if !is_final && seen_before != Some(key(&m)) && self.ahead != Some(key(&m)) {
            return None;
        }
        self.announced.push_back((key(&m), now));
        self.current = Some((key(&m), now));
        Some(m)
    }

    /// Like [`hear`](Self::hear) for a preview of a phrase whose
    /// predecessor is still being written: `before`, a preview of that
    /// phrase, stands in for its final text.
    pub fn hear_early(&mut self, index: &VerseIndex, before: &str, text: &str, now: Instant) -> Option<QuoteMatch> {
        let last_final = self.last_final.replace((before.to_string(), now));
        // The number may have changed in the phrase not written yet.
        let number = self.number.take();
        std::mem::swap(&mut self.preview, &mut self.ahead);
        let found = self.hear(index, text, false, now);
        std::mem::swap(&mut self.preview, &mut self.ahead);
        self.last_final = last_final;
        self.number = number;
        found
    }

    /// The verse the reading may go on from.
    pub const fn current(&self) -> Option<(Ref, Instant)> {
        self.current
    }

    /// Puts back what [`current`](Self::current) gave, after a phrase older
    /// than the verse on screen was handled.
    pub const fn set_current(&mut self, current: Option<(Ref, Instant)>) {
        self.current = current;
    }

    /// A spoken reference was shown: the reading may go on from there.
    pub fn note_reference(&mut self, book: i32, chapter: i32, verse: i32, now: Instant) {
        self.current = Some(((book, chapter, verse), now));
    }
}

/// The last `n` words, or `None` when there are no more than that.
fn last_words(text: &str, n: usize) -> Option<&str> {
    let (at, _) = text.rmatch_indices(' ').nth(n.checked_sub(1)?)?;
    Some(&text[at + 1..])
}

#[cfg(test)]
mod tests {
    use super::*;

    // Live test 2026-12-23; verse texts are the 1910 Bible (ML1910).
    fn index() -> VerseIndex {
        VerseIndex::new(vec![
            (40, 7, 24, "ആകയാൽ എന്റെ ഈ വചനങ്ങളെ കേട്ടു ചെയ്യുന്നവൻ ഒക്കെയും പാറമേൽ വീടു പണിത ബുദ്ധിയുള്ള മനുഷ്യനോടു തുല്യനാകുന്നു."),
            (40, 7, 26, "എന്റെ ഈ വചനങ്ങളെ കേട്ടു ചെയ്യാത്തവൻ ഒക്കെയും മണലിന്മേൽ വീടുപണിത മനുഷ്യനോടു തുല്യനാകുന്നു."),
            (42, 6, 46, "നിങ്ങൾ എന്നെ കർത്താവേ, കർത്താവേ എന്നു വിളിക്കയും ഞാൻ പറയുന്നതു ചെയ്യാതിരിക്കയും ചെയ്യുന്നതു എന്തു?"),
            (42, 6, 47, "എന്റെ അടുക്കൽ വന്നു എന്റെ വചനം കേട്ടു ചെയ്യുന്നവൻ എല്ലാം ഇന്നവനോടു തുല്യൻ എന്നു ഞാൻ കാണിച്ചു തരാം."),
        ])
    }

    fn hear(q: &mut MalayalamQuotes, t: &str, is_final: bool, at: Instant) -> Option<Ref> {
        q.hear(&index(), t, is_final, at).as_ref().map(key)
    }

    const BOTH: &str = "എന്റെ ഈ വചനങ്ങളെ കേട്ട് ചെയ്യുന്നവനൊക്കെയും";
    const MORE: &str = "എന്റെ ഈ വചനങ്ങളെ കേട്ട് ചെയ്യുന്നവനൊക്കെയും പാറമേൽ വീട് പണിത ബുദ്ധിയുള്ള";

    #[test]
    fn preview_shows_on_the_second_look_and_once() {
        let (mut q, t) = (MalayalamQuotes::new(), Instant::now());
        assert_eq!(hear(&mut q, MORE, false, t), None);
        assert_eq!(hear(&mut q, MORE, false, t), Some((40, 7, 24)));
        assert_eq!(hear(&mut q, MORE, true, t), None);
    }

    // Live sermon 2026-12-30, Numbers 14:9: a phrase and the one after it are
    // previewed in turns, and each forgot what the other had seen.
    #[test]
    fn previews_of_two_phrases_in_turns() {
        const OTHER: &str = "ഒരു പ്രത്യേകമായ സാഹചര്യത്തിലാണ് ഇത് പറയുന്നത്";
        let (mut q, t) = (MalayalamQuotes::new(), Instant::now());
        let early = |q: &mut MalayalamQuotes, text: &str| q.hear_early(&index(), OTHER, text, t).as_ref().map(key);
        assert_eq!(early(&mut q, MORE), None);
        assert_eq!(hear(&mut q, OTHER, false, t), None);
        assert_eq!(early(&mut q, MORE), Some((40, 7, 24)));
    }

    #[test]
    fn verse_split_by_a_pause_is_joined() {
        let (mut q, t) = (MalayalamQuotes::new(), Instant::now());
        hear(&mut q, "എന്റെ ഈ വചനങ്ങളെ", true, t);
        assert_eq!(hear(&mut q, "കേട്ട് ചെയ്യുന്നവനൊക്കെയും പാറമേൽ വീട് പണിത", true, t), Some((40, 7, 24)));
    }

    #[test]
    fn verse_number_alone_shows_nothing() {
        let (mut q, t) = (MalayalamQuotes::new(), Instant::now());
        assert_eq!(hear(&mut q, "ഇരുപത്തിനാലാം വാക്യം ആകയാൽ", true, t), None);
        assert_eq!(hear(&mut q, "ഒരു പ്രത്യേകമായ സാഹചര്യത്തിലാണ് ഇത് പറയുന്നത്", true, t), None);
    }

    #[test]
    fn verse_number_tells_alike_verses_apart() {
        let (mut q, t) = (MalayalamQuotes::new(), Instant::now());
        assert_eq!(hear(&mut q, BOTH, true, t), None);
        let mut q = MalayalamQuotes::new();
        hear(&mut q, "ഇരുപത്തിനാലാം വാക്യം ആകയാൽ", true, t);
        assert_eq!(hear(&mut q, BOTH, true, t), Some((40, 7, 24)));
    }

    #[test]
    fn reading_corrects_a_misheard_reference() {
        let (mut q, t) = (MalayalamQuotes::new(), Instant::now());
        hear(&mut q, MORE, true, t);
        assert!(q.contradicts(42, 8, 24, t));
        assert!(!q.contradicts(40, 7, 24, t));
        assert!(!q.contradicts(43, 3, 16, t));
    }

    /// Live test 2026-12-23: 6:47 took ten seconds because it followed 6:46
    /// without a pause.
    #[test]
    fn next_verse_shows_while_reading_on() {
        let (mut q, t) = (MalayalamQuotes::new(), Instant::now());
        let first = "വിളിക്കുകയും ഞാൻ പറയുന്നത് ചെയ്യാതിരിക്കുകയും ചെയ്യുന്നത് എന്ത്";
        assert_eq!(hear(&mut q, first, true, t), Some((42, 6, 46)));
        let on = "വിളിക്കുകയും ഞാൻ പറയുന്നത് ചെയ്യാതിരിക്കുകയും ചെയ്യുന്നത് എന്ത് എന്റെ അടുക്കിൽ വന്ന് എന്റെ വചനം കേട്ട് ചെയ്യുന്നവൻ";
        assert_eq!(hear(&mut q, on, false, t), None);
        assert_eq!(hear(&mut q, on, false, t), Some((42, 6, 47)));
    }

    #[test]
    fn reading_on_starts_from_a_spoken_reference() {
        let (mut q, t) = (MalayalamQuotes::new(), Instant::now());
        q.note_reference(42, 6, 46, t);
        assert_eq!(hear(&mut q, "ഒരു പ്രത്യേകമായ സാഹചര്യത്തിലാണ് ഇത് പറയുന്നത്", true, t), None);
        assert_eq!(hear(&mut q, "എന്റെ അടുക്കൽ വന്ന് എന്റെ വചനം", true, t), Some((42, 6, 47)));
    }
}
