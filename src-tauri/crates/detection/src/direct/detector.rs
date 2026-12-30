use std::collections::VecDeque;
use std::sync::LazyLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;

use super::automaton::{lowercase_in_place, BookMatch, BookMatcher};
use super::context::ReferenceContext;
use super::fuzzy;
use super::parser;
use super::versification;
use crate::types::{Detection, DetectionSource, VerseRef};

/// Translation command patterns — maps spoken phrases to translation abbreviations.
const TRANSLATION_COMMANDS: &[(&str, &str)] = &[
    // NIV
    ("give me niv", "NIV"),
    ("read in niv", "NIV"),
    ("switch to niv", "NIV"),
    ("in the niv", "NIV"),
    ("can i have it in niv", "NIV"),
    ("can i have that in niv", "NIV"),
    ("show me niv", "NIV"),
    ("new international version", "NIV"),
    ("in new international", "NIV"),
    // ESV
    ("give me esv", "ESV"),
    ("read in esv", "ESV"),
    ("switch to esv", "ESV"),
    ("in the esv", "ESV"),
    ("can i have it in esv", "ESV"),
    ("can i have that in esv", "ESV"),
    ("show me esv", "ESV"),
    ("english standard version", "ESV"),
    ("in english standard", "ESV"),
    // NASB
    ("give me nasb", "NASB"),
    ("read in nasb", "NASB"),
    ("switch to nasb", "NASB"),
    ("in the nasb", "NASB"),
    ("can i have it in nasb", "NASB"),
    ("can i have that in nasb", "NASB"),
    ("show me nasb", "NASB"),
    ("new american standard", "NASB"),
    ("in new american", "NASB"),
    // NKJV
    ("give me nkjv", "NKJV"),
    ("read in nkjv", "NKJV"),
    ("switch to nkjv", "NKJV"),
    ("in the nkjv", "NKJV"),
    ("can i have it in nkjv", "NKJV"),
    ("can i have that in nkjv", "NKJV"),
    ("show me nkjv", "NKJV"),
    ("new king james", "NKJV"),
    ("in new king james", "NKJV"),
    // NLT
    ("give me nlt", "NLT"),
    ("read in nlt", "NLT"),
    ("switch to nlt", "NLT"),
    ("in the nlt", "NLT"),
    ("can i have it in nlt", "NLT"),
    ("can i have that in nlt", "NLT"),
    ("show me nlt", "NLT"),
    ("new living translation", "NLT"),
    ("in new living", "NLT"),
    // KJV
    ("give me kjv", "KJV"),
    ("read in kjv", "KJV"),
    ("switch to kjv", "KJV"),
    ("in the kjv", "KJV"),
    ("can i have it in kjv", "KJV"),
    ("can i have that in kjv", "KJV"),
    ("show me kjv", "KJV"),
    ("king james version", "KJV"),
    ("king james", "KJV"),
    ("in king james", "KJV"),
    // AMP
    ("give me amp", "AMP"),
    ("give me amplified", "AMP"),
    ("read in amplified", "AMP"),
    ("switch to amplified", "AMP"),
    ("in the amplified", "AMP"),
    ("can i have it in amplified", "AMP"),
    ("can i have that in amplified", "AMP"),
    ("can i have it in amp", "AMP"),
    ("can i have that in amp", "AMP"),
    ("show me amplified", "AMP"),
    ("show me amp", "AMP"),
    ("amplified bible", "AMP"),
    ("amplified version", "AMP"),
    ("amplified translation", "AMP"),
    ("in amplified version", "AMP"),
    ("in amplified translation", "AMP"),
    // SpaRV (Spanish - Reina-Valera 1909)
    ("give me reina valera", "SpaRV"),
    ("read in reina valera", "SpaRV"),
    ("switch to reina valera", "SpaRV"),
    ("in reina valera", "SpaRV"),
    ("can i have it in reina valera", "SpaRV"),
    ("can i have that in reina valera", "SpaRV"),
    ("show me reina valera", "SpaRV"),
    ("give me spanish", "SpaRV"),
    ("read in spanish", "SpaRV"),
    ("switch to spanish", "SpaRV"),
    ("in spanish", "SpaRV"),
    ("can i have it in spanish", "SpaRV"),
    ("can i have that in spanish", "SpaRV"),
    ("spanish version", "SpaRV"),
    ("spanish translation", "SpaRV"),
    // FreJND (French - J.N. Darby)
    ("give me french", "FreJND"),
    ("read in french", "FreJND"),
    ("switch to french", "FreJND"),
    ("in french", "FreJND"),
    ("can i have it in french", "FreJND"),
    ("can i have that in french", "FreJND"),
    ("show me french", "FreJND"),
    ("french version", "FreJND"),
    ("french translation", "FreJND"),
    ("darby french", "FreJND"),
    // PorBLivre (Portuguese - Biblia Livre)
    ("give me portuguese", "PorBLivre"),
    ("read in portuguese", "PorBLivre"),
    ("switch to portuguese", "PorBLivre"),
    ("in portuguese", "PorBLivre"),
    ("can i have it in portuguese", "PorBLivre"),
    ("can i have that in portuguese", "PorBLivre"),
    ("show me portuguese", "PorBLivre"),
    ("portuguese version", "PorBLivre"),
    ("portuguese translation", "PorBLivre"),
    ("biblia livre", "PorBLivre"),
    // MSG (The Message)
    ("give me message", "MSG"),
    ("give me the message", "MSG"),
    ("read in message", "MSG"),
    ("read in the message", "MSG"),
    ("switch to message", "MSG"),
    ("switch to the message", "MSG"),
    ("in the message", "MSG"),
    ("can i have it in message", "MSG"),
    ("can i have that in message", "MSG"),
    ("can i have it in the message", "MSG"),
    ("can i have that in the message", "MSG"),
    ("show me message", "MSG"),
    ("show me the message", "MSG"),
    ("message version", "MSG"),
    ("message translation", "MSG"),
    ("message bible", "MSG"),
    // HCSB (Holman Christian Standard Bible) - must come before CSB to avoid substring matches
    ("give me hcsb", "HCSB"),
    ("read in hcsb", "HCSB"),
    ("switch to hcsb", "HCSB"),
    ("in the hcsb", "HCSB"),
    ("can i have it in hcsb", "HCSB"),
    ("can i have that in hcsb", "HCSB"),
    ("show me hcsb", "HCSB"),
    ("holman christian standard", "HCSB"),
    ("holman christian", "HCSB"),
    ("in holman christian", "HCSB"),
    // CSB (Christian Standard Bible)
    ("give me csb", "CSB"),
    ("read in csb", "CSB"),
    ("switch to csb", "CSB"),
    ("in the csb", "CSB"),
    ("can i have it in csb", "CSB"),
    ("can i have that in csb", "CSB"),
    ("show me csb", "CSB"),
    ("christian standard bible", "CSB"),
    ("christian standard", "CSB"),
    ("in christian standard", "CSB"),
    // NRSV (New Revised Standard Version) - must come before RSV to avoid substring matches
    ("give me nrsv", "NRSV"),
    ("read in nrsv", "NRSV"),
    ("switch to nrsv", "NRSV"),
    ("in the nrsv", "NRSV"),
    ("can i have it in nrsv", "NRSV"),
    ("can i have that in nrsv", "NRSV"),
    ("show me nrsv", "NRSV"),
    ("new revised standard version", "NRSV"),
    ("new revised standard", "NRSV"),
    ("in new revised standard", "NRSV"),
    // RSV (Revised Standard Version)
    ("give me rsv", "RSV"),
    ("read in rsv", "RSV"),
    ("switch to rsv", "RSV"),
    ("in the rsv", "RSV"),
    ("can i have it in rsv", "RSV"),
    ("can i have that in rsv", "RSV"),
    ("show me rsv", "RSV"),
    ("revised standard version", "RSV"),
    ("revised standard", "RSV"),
    ("in revised standard", "RSV"),
    // NET (New English Translation)
    ("give me net", "NET"),
    ("read in net", "NET"),
    ("switch to net", "NET"),
    ("in the net", "NET"),
    ("can i have it in net", "NET"),
    ("can i have that in net", "NET"),
    ("show me net", "NET"),
    ("new english translation", "NET"),
    ("in new english", "NET"),
    // CEV (Contemporary English Version)
    ("give me cev", "CEV"),
    ("read in cev", "CEV"),
    ("switch to cev", "CEV"),
    ("in the cev", "CEV"),
    ("can i have it in cev", "CEV"),
    ("can i have that in cev", "CEV"),
    ("show me cev", "CEV"),
    ("contemporary english", "CEV"),
    ("contemporary english version", "CEV"),
    ("in contemporary english", "CEV"),
    // GNT/GNB (Good News Translation / Good News Bible)
    ("give me gnt", "GNT"),
    ("give me gnb", "GNT"),
    ("read in gnt", "GNT"),
    ("read in gnb", "GNT"),
    ("switch to gnt", "GNT"),
    ("switch to gnb", "GNT"),
    ("in the gnt", "GNT"),
    ("in the gnb", "GNT"),
    ("can i have it in gnt", "GNT"),
    ("can i have that in gnt", "GNT"),
    ("show me gnt", "GNT"),
    ("show me gnb", "GNT"),
    ("good news", "GNT"),
    ("good news translation", "GNT"),
    ("good news bible", "GNT"),
    ("in good news", "GNT"),
];

/// Maximum chapter count per book (`book_number` 1-66).
/// Used to reject impossible references like "Mark 30:1" (Mark has 16 chapters).
const MAX_CHAPTERS: [i32; 67] = [
    0,   // index 0 unused
    50,  // 1  Genesis
    40,  // 2  Exodus
    27,  // 3  Leviticus
    36,  // 4  Numbers
    34,  // 5  Deuteronomy
    24,  // 6  Joshua
    21,  // 7  Judges
    4,   // 8  Ruth
    31,  // 9  1 Samuel
    24,  // 10 2 Samuel
    22,  // 11 1 Kings
    25,  // 12 2 Kings
    29,  // 13 1 Chronicles
    36,  // 14 2 Chronicles
    10,  // 15 Ezra
    13,  // 16 Nehemiah
    10,  // 17 Esther
    42,  // 18 Job
    150, // 19 Psalms
    31,  // 20 Proverbs
    12,  // 21 Ecclesiastes
    8,   // 22 Song of Solomon
    66,  // 23 Isaiah
    52,  // 24 Jeremiah
    5,   // 25 Lamentations
    48,  // 26 Ezekiel
    12,  // 27 Daniel
    14,  // 28 Hosea
    3,   // 29 Joel
    9,   // 30 Amos
    1,   // 31 Obadiah
    4,   // 32 Jonah
    7,   // 33 Micah
    3,   // 34 Nahum
    3,   // 35 Habakkuk
    3,   // 36 Zephaniah
    2,   // 37 Haggai
    14,  // 38 Zechariah
    4,   // 39 Malachi
    28,  // 40 Matthew
    16,  // 41 Mark
    24,  // 42 Luke
    21,  // 43 John
    28,  // 44 Acts
    16,  // 45 Romans
    16,  // 46 1 Corinthians
    13,  // 47 2 Corinthians
    6,   // 48 Galatians
    6,   // 49 Ephesians
    4,   // 50 Philippians
    4,   // 51 Colossians
    5,   // 52 1 Thessalonians
    3,   // 53 2 Thessalonians
    6,   // 54 1 Timothy
    4,   // 55 2 Timothy
    3,   // 56 Titus
    1,   // 57 Philemon
    13,  // 58 Hebrews
    5,   // 59 James
    5,   // 60 1 Peter
    3,   // 61 2 Peter
    5,   // 62 1 John
    1,   // 63 2 John
    1,   // 64 3 John
    1,   // 65 Jude
    22,  // 66 Revelation
];

/// Check if a book/chapter combination is valid.
fn is_valid_reference(book_number: i32, chapter: i32) -> bool {
    if !(1..=66).contains(&book_number) {
        return false;
    }
    #[expect(clippy::cast_sign_loss, reason = "book_number validated to be 1..=66")]
    let max_ch = MAX_CHAPTERS[book_number as usize];
    chapter >= 1 && chapter <= max_ch
}

/// Drop a verse-range end that can't exist (past the chapter's last verse or
/// before the start), so a bad range end doesn't invalidate a valid start.
fn clamp_verse_end(verse_ref: &mut VerseRef) {
    if let (Some(end), Some(max)) = (
        verse_ref.verse_end,
        versification::max_verse(verse_ref.book_number, verse_ref.chapter),
    ) {
        if end > max || end < verse_ref.verse_start {
            verse_ref.verse_end = None;
        }
    }
}

/// Filler phrases commonly found in sermon transcripts that confuse detection.
/// These are stripped (case-insensitively) before the text reaches the automaton.
const FILLER_PHRASES: &[&str] = &[
    "please open your bibles to",
    "let us turn to",
    "let's turn to",
    "go to the book of",
    "the book of",
    "book of",
    "if you turn to",
    "if you'll turn to",
    "we will be reading from",
    "we read in",
    "the bible says in",
    "it says in",
    "as we see in",
    "as written in",
    "let's go to",
    "turn in your bibles to",
    "turn in your bible to",
];

/// Joins runs of three or more space-separated digits into one number, so a
/// spelled-out chapter ("psalm 1 1 2") becomes "psalm 112".
///
/// Two-token runs are left alone: they are nearly always a chapter/verse pair,
/// and collapsing "Galatians 5 1" into chapter 51 is unrecoverable. Three-token
/// runs stay ambiguous ("romans 8 2 8" could be 8:28), but are rare enough that
/// collapsing them is the better default.
static SPACED_DIGITS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:\d\s+){2,}\d\b").expect("literal pattern is valid"));

fn collapse_spaced_digits(text: &str) -> String {
    SPACED_DIGITS
        .replace_all(text, |caps: &regex::Captures| caps[0].replace(' ', ""))
        .to_string()
}

/// Strip common sermon filler phrases from transcript text so they do not
/// confuse the Aho-Corasick automaton or the parser.
///
/// Performs simple case-insensitive removal of each phrase in [`FILLER_PHRASES`],
/// plus a special pattern for "look at" when followed by what looks like a book name
/// (starts with an uppercase letter).
fn clean_transcript(text: &str) -> String {
    let mut result = collapse_spaced_digits(text);

    // Remove fixed filler phrases (case-insensitive)
    for phrase in FILLER_PHRASES {
        loop {
            let lower = lowercase_in_place(&result);
            if let Some(pos) = lower.find(phrase) {
                result = format!("{}{}", &result[..pos], &result[pos + phrase.len()..]);
            } else {
                break;
            }
        }
    }

    // Handle "look at" only when followed by a word starting with an uppercase letter
    // (heuristic for a book name).
    loop {
        let lower = lowercase_in_place(&result);
        if let Some(pos) = lower.find("look at") {
            let after_pos = pos + "look at".len();
            let after = &result[after_pos..];
            let trimmed = after.trim_start();
            if let Some(ch) = trimmed.chars().next() {
                if ch.is_ascii_uppercase() {
                    // Remove "look at" (keep the rest including the book name)
                    result = format!("{}{}", &result[..pos], &result[after_pos..]);
                    continue;
                }
            }
            break; // "look at" not followed by uppercase — leave it
        }
        break;
    }

    // Collapse multiple spaces and trim
    let mut prev_space = false;
    let collapsed: String = result
        .chars()
        .filter(|&c| {
            if c == ' ' {
                if prev_space {
                    return false;
                }
                prev_space = true;
            } else {
                prev_space = false;
            }
            true
        })
        .collect();

    collapsed.trim().to_string()
}

/// How long to wait for an incomplete reference to be completed (15 seconds).
/// Preachers often pause between book name and chapter/verse.
const INCOMPLETE_REF_TIMEOUT_MS: u128 = 15_000;

/// Confidence for contextual (book-less) detections resolved against the last
/// book heard. All deliberately >= 0.90: that keeps the semantic FTS pass
/// suppressed for the utterance and stays above the 0.80 auto-queue threshold.
const CONTEXTUAL_CHAPTER_VERSE_CONFIDENCE: f64 = 0.95;
const CONTEXTUAL_VERSE_ONLY_CONFIDENCE: f64 = 0.92;
const CONTEXTUAL_BARE_COLON_CONFIDENCE: f64 = 0.90;

/// Two bare numbers ("4 5", or Whisper's "4.5") with no book, no colon and
/// no "chapter"/"verse" word, when they are NOT correcting a reference that
/// was just rejected. Below the 0.80 auto-queue threshold, so the operator
/// confirms. Live test: a mumble transcribed "4.5, Taiwan." right after
/// "Luke chapter 5 verse 2" jumped the screen to Luke 4:5.
const CONTEXTUAL_LOOSE_PAIR_CONFIDENCE: f64 = 0.78;

/// Bare "N:M" (no "chapter"/"verse" keyword) is the riskiest contextual
/// pattern — it can match times of day — so it only resolves against context
/// updated within this window. Corrections ("Revelation 20:22... 22:20")
/// arrive within seconds.
const BARE_COLON_CONTEXT_WINDOW_SECS: u64 = 30;

/// An incomplete reference waiting for verse completion.
#[derive(Debug, Clone)]
struct IncompleteRef {
    verse_ref: VerseRef,
    timestamp: Instant,
    /// When true, the chapter field is a default (1), not explicitly spoken.
    /// Bare numbers should be interpreted as chapter, not verse.
    chapter_is_default: bool,
}

/// Main orchestrator for direct Bible reference detection.
///
/// Uses Aho-Corasick automaton for fast book name matching, then parses
/// chapter:verse patterns (both numeric and spoken forms) and maintains
/// context for resolving partial references.
///
/// Supports incomplete reference handling: when a chapter-only reference
/// is detected (e.g., "Genesis 3"), it's held for up to 5 seconds waiting
/// for a verse completion (e.g., "verse 16"). If no completion arrives,
/// the chapter-only reference is emitted defaulting to verse 1.
/// Phrases that indicate the user wants to go back to a previous verse.
const PREVIOUS_VERSE_PHRASES: &[&str] = &[
    "previous verse",
    "last verse",
    "that verse again",
    "go back to that verse",
    "back to that verse",
    "the same verse",
    "repeat that verse",
];

/// Bible names that are also ordinary words.
const EVERYDAY_BIBLE_NAMES: &[&str] =
    &["amp", "amplified", "french", "message", "net", "portuguese", "spanish"];

/// Whether `text` (lowercase) asks for the Bible that `pattern` names.
///
/// Where the name is an ordinary word, "in the message of the cross" and "he
/// preached in Spanish" must not change the Bible on the screen: it has to be
/// the last thing named, in a request.
fn asks_for_bible(text: &str, pattern: &str) -> bool {
    const REQUESTS: &[&str] = &["read", "show", "give", "switch", "change", "have", "put", "want", "use"];
    let Some(at) = text.find(pattern) else { return false };
    if !pattern.split(' ').next_back().is_some_and(|w| EVERYDAY_BIBLE_NAMES.contains(&w)) {
        return true;
    }
    let (before, after) = (&text[..at], &text[at + pattern.len()..]);
    if after.starts_with(char::is_alphanumeric) {
        return false;
    }
    let next = after.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty());
    let asked = |t: &str| t.split_whitespace().any(|w| REQUESTS.contains(&w));
    matches!(next, None | Some("please" | "version" | "translation" | "bible"))
        && (before.trim().is_empty() || asked(before) || asked(pattern))
}

pub struct DirectDetector {
    matcher: BookMatcher,
    context: ReferenceContext,
    /// Set while reading a Malayalam preview: no book from context.
    no_context_book: bool,
    /// With `no_context_book`: "next verse" still counts, since it goes on
    /// from the verse on screen.
    context_next_only: bool,
    /// Pending incomplete reference waiting for verse completion.
    incomplete: Option<IncompleteRef>,
    /// Recently detected verses for "previous verse" navigation (most recent first).
    recent_detections: VecDeque<VerseRef>,
    /// Chorus reference engine: decides complete references it is sure of.
    chorus: chorus_refparse::Detector,
    /// Text of the previous call, to recognise partials of the same utterance.
    chorus_prev_text: String,
    /// Set while partials of one utterance are arriving; cleared by its final.
    utterance_open: bool,
    /// References from the last text that the speaker has already talked
    /// past (see [`settled`](Self::settled)).
    settled: Vec<(i32, i32, i32)>,
    /// Context as it stood before the current utterance started, so relative
    /// follow-ups ("the next verse") don't advance again on every partial.
    chorus_snapshot: Option<chorus_refparse::Reference>,
    /// The pending incomplete reference before the current utterance
    /// started, so a partial ("Five.") and its final don't both apply it
    /// (live test: "2 Chronicles 15" + "Five" became 5:5).
    incomplete_snapshot: Option<IncompleteRef>,
    /// When a non-existent reference was last heard; a bare number pair soon
    /// after it is a correction ("Revelation 20 22 … 22 20").
    last_rejected_at: Option<std::time::Instant>,
    /// Malayalam: the start of a reference cut off by a pause
    /// ("സങ്കീർത്തനം" … "ഇരുപത്തിമൂന്ന്" … "ഒന്നാം വാക്യം"), with when its
    /// utterance ended. The next utterance is read joined onto it.
    ml_carry: Option<(String, Instant)>,
    /// Malayalam: the last finished text, when it gave a verse. Its number may
    /// have been cut by a pause ("20" … "6th verse" is 26).
    ml_found_in: Option<(String, Instant)>,
    /// Malayalam: the last text named a verse that does not exist.
    ml_impossible: bool,
    /// The verse clearly named in the last text that does not exist
    /// ([`missing`](Self::missing)).
    missing: Option<(i32, i32, i32)>,
    /// Malayalam: when a phrase ended by naming a book that could not be
    /// made out. The last book must not be filled in for it.
    unheard_book: Option<Instant>,
    /// Malayalam: a chapter and verse heard without their book, waiting for
    /// the app to look up the candidate verses ([`take_bookless_request`]).
    ///
    /// [`take_bookless_request`]: Self::take_bookless_request
    bookless_request: Option<BooklessRequest>,
    /// Malayalam: a bookless reference whose candidate verses are known,
    /// matched against what the speaker says next.
    bookless: Option<PendingBookless>,
}

/// A chapter and verse heard without a book: the app looks up this verse in
/// each of `books` (Malayalam Bible) and passes the texts to
/// [`DirectDetector::supply_bookless_texts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BooklessRequest {
    pub chapter: i32,
    pub verse: i32,
    pub books: Vec<i32>,
}

#[derive(Debug)]
struct PendingBookless {
    chapter: i32,
    verse: i32,
    /// (book number, verse text) for every book that has this verse.
    texts: Vec<(i32, String)>,
    /// Everything said since the reference, reference included.
    heard: String,
    finals_left: u8,
    started: Instant,
}

/// How long after a book that could not be made out a chapter still belongs
/// to it.
const UNHEARD_BOOK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long, and for how many more finished phrases, a bookless reference
/// waits for its verse to be read out.
const BOOKLESS_WAIT: std::time::Duration = std::time::Duration::from_secs(45);
const BOOKLESS_FINALS: u8 = 3;
/// The verse read out must match this much of one candidate's wording...
const BOOKLESS_MIN_SCORE: f64 = 0.6;
/// ...and beat every other candidate by this much. Measured on a live
/// sermon (2026-12-20) against every gospel chapter:verse: the right verse
/// scored 0.9, no wrong one passed both rules.
const BOOKLESS_MARGIN: f64 = 0.3;
/// Verses shorter than this (in sound-outline runs) are not told apart by
/// their wording.
const BOOKLESS_MIN_SIZE: usize = 15;

/// A pause longer than this ends a Malayalam reference for good.
/// Counted from one finished text to the next, so it includes the time the
/// next piece takes to say and to write (up to 5 s in the live tests).
const ML_JOIN_GAP: std::time::Duration = std::time::Duration::from_secs(8);
/// The same when the next piece says "its …" ("അതിന്റെ പതിനഞ്ചാം വാക്യം"):
/// that points back to the chapter by itself.
const ML_JOIN_GAP_ITS: std::time::Duration = std::time::Duration::from_secs(20);


impl DirectDetector {
    pub fn new() -> Self {
        DirectDetector {
            matcher: BookMatcher::new(),
            context: ReferenceContext::new(),
            no_context_book: false,
            context_next_only: false,
            incomplete: None,
            recent_detections: VecDeque::with_capacity(5),
            chorus: chorus_refparse::Detector::new(),
            chorus_prev_text: String::new(),
            utterance_open: false,
            settled: Vec::new(),
            chorus_snapshot: None,
            incomplete_snapshot: None,
            last_rejected_at: None,
            ml_carry: None,
            ml_found_in: None,
            ml_impossible: false,
            missing: None,
            unheard_book: None,
            bookless_request: None,
            bookless: None,
        }
    }

    /// (book, chapter, verse) clearly named in the last text although no Bible
    /// has it: "John 3:50". For a note to the operator.
    pub fn missing(&self) -> Option<(i32, i32, i32)> {
        self.missing
    }

    /// A chapter and verse heard without their book (Malayalam), for the
    /// app to look up. Taken once.
    pub fn take_bookless_request(&mut self) -> Option<BooklessRequest> {
        self.bookless_request.take()
    }

    /// The verse texts for the last [`BooklessRequest`], as (book number,
    /// text) for each book that has that verse. Returns the verse at once if
    /// what was already said reads it out clearly; otherwise the next few
    /// finished phrases are compared too.
    pub fn supply_bookless_texts(&mut self, chapter: i32, verse: i32, texts: Vec<(i32, String)>) -> Vec<Detection> {
        let Some(p) = self.bookless.as_mut().filter(|p| p.chapter == chapter && p.verse == verse) else {
            return Vec::new();
        };
        p.texts = texts;
        self.resolve_bookless()
    }

    /// The one candidate verse whose wording was clearly read out.
    fn resolve_bookless(&mut self) -> Vec<Detection> {
        let Some(p) = &self.bookless else { return Vec::new() };
        let mut scores: Vec<(f64, i32)> = p
            .texts
            .iter()
            .map(|(book, text)| {
                let size_ok = chorus_refparse::malayalam::verse_text_size(text) >= BOOKLESS_MIN_SIZE;
                let s = chorus_refparse::malayalam::verse_text_score(&p.heard, text);
                (if size_ok { s } else { 0.0 }, *book)
            })
            .collect();
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let Some(&(best, book)) = scores.first() else { return Vec::new() };
        let second = scores.get(1).map_or(0.0, |s| s.0);
        log::info!(
            "[BOOKLESS] {}:{} best book {book} score {best:.2}, next {second:.2}",
            p.chapter,
            p.verse
        );
        if best < BOOKLESS_MIN_SCORE || best - second < BOOKLESS_MARGIN {
            return Vec::new();
        }
        let (chapter, verse, heard) = (p.chapter, p.verse, p.heard.clone());
        vec![self.note_read_out(book, chapter, verse, &heard, 0.85)]
    }

    /// A verse recognised by its wording: makes it the current verse (so
    /// "next verse" follows on from it) and ends any wait for a lost book.
    pub fn note_read_out(&mut self, book: i32, chapter: i32, verse: i32, heard: &str, confidence: f64) -> Detection {
        self.bookless = None;
        self.bookless_request = None;
        let book_name = super::books::BOOKS
            .iter()
            .find(|b| b.number == book)
            .map_or_else(String::new, |b| b.name.to_string());
        let vr = VerseRef { book_number: book, book_name, chapter, verse_start: verse, verse_end: None };
        self.push_recent(&vr);
        self.context.update(&vr);
        self.chorus.set_last(Some(to_chorus_ref(&vr)));
        self.make_direct_detection(&vr, confidence, heard, 0, heard.len())
    }

    /// Makes this the current verse again, also as it stood before the phrase
    /// being read: "the next verse" in the text to come goes on from here.
    pub fn go_on_from(&mut self, book: i32, chapter: i32, verse: i32) {
        let vr = VerseRef { book_number: book, book_name: String::new(), chapter, verse_start: verse, verse_end: None };
        self.chorus.set_last(Some(to_chorus_ref(&vr)));
        self.chorus_snapshot = self.chorus.last();
    }

    /// Malayalam finals: start, feed or drop a bookless reference.
    /// `joined` is the final read with any carried start; `text` the final
    /// alone. Returns detections and whether a bookless reference started.
    fn track_bookless(&mut self, joined: &str, text: &str, found: bool) -> (Vec<Detection>, bool) {
        if found {
            // A new complete reference: the speaker has moved on.
            self.bookless = None;
            return (Vec::new(), false);
        }
        let heard_again = chorus_refparse::malayalam::bookless_reference(joined).filter(|b| {
            self.bookless
                .as_ref()
                .is_none_or(|p| (p.chapter, p.verse) != (i32::from(b.chapter), i32::from(b.verse)))
        });
        if let Some(b) = heard_again {
            let books: Vec<i32> = if b.gospel { (40..=43).collect() } else { (1..=66).collect() };
            let (chapter, verse) = (i32::from(b.chapter), i32::from(b.verse));
            self.bookless_request = Some(BooklessRequest { chapter, verse, books });
            self.bookless = Some(PendingBookless {
                chapter,
                verse,
                texts: Vec::new(),
                heard: joined.to_string(),
                finals_left: BOOKLESS_FINALS,
                started: Instant::now(),
            });
            return (Vec::new(), true);
        }
        let Some(p) = self.bookless.as_mut() else { return (Vec::new(), false) };
        if p.finals_left == 0 || p.started.elapsed() > BOOKLESS_WAIT {
            self.bookless = None;
            return (Vec::new(), false);
        }
        p.finals_left -= 1;
        p.heard.push(' ');
        p.heard.push_str(text);
        (self.resolve_bookless(), false)
    }

    /// Recent detections for context tracking.
    pub fn recent_detections(&self) -> &VecDeque<VerseRef> {
        &self.recent_detections
    }

    /// Check if the transcript contains a translation switching command.
    /// Returns the translation abbreviation if found (e.g., "NIV", "ESV").
    ///
    /// Matches both full phrases ("new international version") and bare
    /// abbreviations ("NIV", "AMP") as standalone words.
    pub fn detect_translation_command(&self, text: &str) -> Option<String> {
        let lower = text.to_lowercase();

        // First check full phrases (higher confidence)
        for (pattern, abbrev) in TRANSLATION_COMMANDS {
            if asks_for_bible(&lower, pattern) {
                log::info!("[DET-DIRECT] Translation command detected: {abbrev}");
                return Some(abbrev.to_string());
            }
        }

        // Then check bare abbreviations as standalone words
        // Split into words and check each against known abbreviations
        let words: Vec<&str> = lower
            .split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
            .collect();

        for word in &words {
            // "a Spanish man", "the message of the cross": not a Bible.
            if words.len() > 1 && EVERYDAY_BIBLE_NAMES.contains(word) {
                continue;
            }
            let matched = match *word {
                "niv" => Some("NIV"),
                "esv" => Some("ESV"),
                "nasb" => Some("NASB"),
                "nkjv" => Some("NKJV"),
                "nlt" => Some("NLT"),
                "kjv" => Some("KJV"),
                "amp" | "amplified" => Some("AMP"),
                "sparv" | "spanish" => Some("SpaRV"),
                "frejnd" | "french" => Some("FreJND"),
                "porblivre" | "portuguese" => Some("PorBLivre"),
                "msg" | "message" => Some("MSG"),
                "csb" => Some("CSB"),
                "hcsb" => Some("HCSB"),
                "rsv" => Some("RSV"),
                "nrsv" => Some("NRSV"),
                "net" => Some("NET"),
                "cev" => Some("CEV"),
                "gnt" | "gnb" => Some("GNT"),
                _ => None,
            };
            if let Some(abbrev) = matched {
                log::info!("[DET-DIRECT] Translation abbreviation detected: {abbrev}");
                return Some(abbrev.to_string());
            }
        }

        None
    }

    /// Detect Bible references in the given transcript text.
    ///
    /// Returns a list of Detection objects for each reference found.
    /// Whether `text` names a book together with a chapter and verse of its own.
    ///
    /// A reference parked from an earlier partial must not complete itself using
    /// numbers that belong to a newly stated one. Saying "Psalm" (which parks
    /// Psalms 1) and then "Psalm 103 verse 5" means Psalms 103:5 — but the
    /// continuation path saw only "verse 5" and produced Psalms 1:5. Likewise a
    /// partial trailing into "…Psalm 13" made the next "Psalm 15 verse 4" land
    /// on Psalms 13:4.
    ///
    /// Deliberately narrow: text with no book name in it — "verse 22", or a
    /// bare "22 20" correction — is not a complete reference, so genuine
    /// continuations still work.
    fn text_names_complete_reference(&self, text: &str) -> bool {
        self.matcher.find_books(text).iter().any(|book_match| {
            parser::parse_reference(text, book_match).is_some_and(|r| {
                r.verse_start > 0
                    && is_valid_reference(r.book_number, r.chapter)
                    && versification::is_valid_verse(r.book_number, r.chapter, r.verse_start)
            })
        })
    }

    /// Detect Bible references in a transcript (partial or final).
    ///
    /// The Chorus engine runs first. When it finds complete references
    /// (book, chapter and verse) that exist in the Bible, those win. Otherwise
    /// the original detector handles the text: held chapter-only references,
    /// streaming completions, corrections and "previous verse" commands.
    pub fn detect(&mut self, text: &str) -> Vec<Detection> {
        let same_utterance = is_same_utterance(&self.chorus_prev_text, text);
        self.detect_inner(text, same_utterance)
    }

    /// Like [`detect`], for callers that know which transcript is the final
    /// one of an utterance (the app and the replay). Everything between two
    /// finals is one utterance, however much the engine rewrites it
    /// ("Then next source" -> "Till next shows" -> "Tell next"), so a
    /// follow-up like "next verse" moves on exactly once. And a new
    /// utterance always counts as new, even when it repeats the last one
    /// word for word ("Next verse." ... "Next verse.").
    pub fn detect_utterance(&mut self, text: &str, is_final: bool) -> Vec<Detection> {
        // "കൊരിന്ത്യർ രണ്ടിന്റെ മൂന്ന്" may go on as 2 Corinthians 3: a preview
        // that stops there would flash a wrong verse, so wait for more.
        if !is_final && chorus_refparse::malayalam::number_still_open(text) {
            return Vec::new();
        }
        // A final can be dropped when the detection queue is full; sharing
        // no word at all with the last text means a new utterance anyway.
        let same_utterance = self.utterance_open
            && (is_same_utterance(&self.chorus_prev_text, text) || shares_a_word(&self.chorus_prev_text, text));
        self.utterance_open = !is_final;
        if !chorus_refparse::malayalam::has_malayalam(text) {
            self.ml_carry = None;
            return self.detect_inner(text, same_utterance);
        }
        // Malayalam speakers pause inside a reference, and every pause ends
        // an utterance. Read this one joined onto a recent unfinished start.
        let fresh = self
            .ml_carry
            .as_ref()
            .filter(|(start, at)| {
                let says_its = chorus_refparse::malayalam::begins_with_its(text)
                    && chorus_refparse::malayalam::names_chapter(start);
                at.elapsed() <= if says_its { ML_JOIN_GAP_ITS } else { ML_JOIN_GAP }
                    && !chorus_refparse::malayalam::asks_for_next_verse(text)
                    && !chorus_refparse::malayalam::stands_alone(start, text)
            })
            .map(|(t, _)| t.clone());
        let finished = self
            .ml_found_in
            .as_ref()
            .filter(|(_, at)| at.elapsed() <= ML_JOIN_GAP)
            .and_then(|(before, _)| chorus_refparse::malayalam::finish_cut_number(before, text))
            // Only when there is such a verse (not Jude 1:26).
            .filter(|joined| {
                chorus_refparse::detect(joined).iter().any(|d| {
                    let r = &d.reference;
                    let last = super::versification::max_verse(i32::from(r.book), i32::from(r.chapter));
                    d.source == chorus_refparse::Source::Explicit
                        && r.verse_start.is_some_and(|v| last.is_none_or(|last| i32::from(v) <= last))
                })
            });
        let joined = match &fresh {
            _ if finished.is_some() => finished.unwrap_or_default(),
            Some(start) => chorus_refparse::malayalam::join_pieces(start, text),
            None => text.to_string(),
        };
        // A Malayalam preview names no book of its own: wait for the final
        // rather than fill in the last book. The quick engine often drops
        // or garbles a book name, and the last book is then wrong.
        let unheard = self.unheard_book.is_some_and(|at| at.elapsed() <= UNHEARD_BOOK_WAIT);
        self.no_context_book = !is_final || unheard;
        self.context_next_only = is_final && unheard;
        let mut out = self.detect_inner(&joined, same_utterance);
        self.no_context_book = false;
        self.context_next_only = false;
        if is_final {
            if !out.is_empty() {
                self.unheard_book = None;
            } else if unheard
                && (chorus_refparse::malayalam::bookless_reference(text).is_some()
                    || chorus_refparse::malayalam::names_chapter(text))
            {
                // The speaker is now in a book we did not hear: "next verse"
                // must not go on from the old one.
                self.chorus.set_last(None);
                self.context = ReferenceContext::new();
            }
            if chorus_refparse::malayalam::ends_with_unheard_book(text) {
                self.unheard_book = Some(Instant::now());
            }
        }
        if is_final {
            self.ml_found_in = (!out.is_empty()).then(|| (joined.clone(), Instant::now()));
        }
        let mut bookless_started = false;
        if is_final {
            let found = !out.is_empty();
            let (resolved, started) = self.track_bookless(&joined, text, found);
            out.extend(resolved);
            bookless_started = started;
        }
        if is_final {
            // Carry on only while each piece adds something to a reference;
            // chatter in between ends it. A reference already complete but
            // for its book is not carried: its verse wording decides it.
            // A phrase that found one reference and then names the next
            // book ("… Exodus 20:1-6, Deuteronomy" | "chapter 4 …") carries
            // that book on.
            let next_book = !out.is_empty() && chorus_refparse::malayalam::ends_with_book(text);
            self.ml_carry = if (out.is_empty() || next_book)
                && !bookless_started
                && !self.ml_impossible
                && !chorus_refparse::malayalam::asks_for_next_verse(text)
                && chorus_refparse::malayalam::has_reference_words(text) {
                chorus_refparse::malayalam::carry_tail(&joined).map(|tail| (tail, Instant::now()))
            } else {
                None
            };
        }
        out
    }

    fn detect_inner(&mut self, text: &str, same_utterance: bool) -> Vec<Detection> {
        self.ml_impossible = false;
        self.missing = None;
        // What an earlier partial of this utterance found. If this rewrite of
        // the utterance finds nothing ("Till next shows." -> "Tell next."),
        // that earlier result still stands.
        let found_so_far = self.chorus.last();
        if same_utterance {
            self.chorus.set_last(self.chorus_snapshot);
            self.incomplete = self.incomplete_snapshot.clone();
        } else {
            self.chorus_snapshot = self.chorus.last();
            self.incomplete_snapshot = self.incomplete.clone();
        }
        self.chorus_prev_text = text.to_string();

        // "we sang verse two of the hymn" is about a song, not Scripture.
        self.settled.clear();
        if chorus_refparse::is_song_verse(text) {
            return Vec::new();
        }

        let chorus_hits = self.chorus_hits(text);
        let out = if chorus_hits.is_empty() && self.ml_impossible {
            // Isaiah 4:9: chapter 4 has six verses. Show nothing rather than
            // read its numbers against the chapter on screen.
            self.incomplete = None;
            Vec::new()
        } else if chorus_hits.is_empty() && chorus_refparse::names_unheard_book(text) {
            // "the book of <misheard> chapter 4 verse 3": wait for a clear
            // repeat rather than fill in the last book (live test: Luke 4:3
            // shown for Ezekiel 4:3).
            Vec::new()
        } else if chorus_hits.is_empty() {
            self.detect_base(text)
        } else {
            self.incomplete = None;
            let mut out = Vec::with_capacity(chorus_hits.len());
            for (vr, confidence) in chorus_hits {
                out.push(self.make_direct_detection(&vr, confidence, text, 0, text.len()));
                self.push_recent(&vr);
                self.context.update(&vr);
            }
            out
        };
        if let Some(d) = out.last() {
            self.chorus.set_last(Some(to_chorus_ref(&d.verse_ref)));
        } else if same_utterance {
            self.chorus.set_last(found_so_far);
        }
        out
    }

    /// Verse-level references from the Chorus engine that really exist.
    /// References in the last detected text that are followed by at least
    /// two more words, as (book, chapter, verse). The speaker has moved on,
    /// so a later partial is unlikely to change the numbers, and the partial
    /// confirmer can show them without waiting for a second partial.
    pub fn settled(&self) -> &[(i32, i32, i32)] {
        &self.settled
    }

    fn chorus_hits(&mut self, text: &str) -> Vec<(VerseRef, f64)> {
        use chorus_refparse::Confidence;
        self.settled.clear();
        let tokens = chorus_refparse::normalize(text);
        let words_after = |matched: &str| -> usize {
            let m: Vec<&str> = matched.split_whitespace().collect();
            if m.is_empty() || m.len() > tokens.len() {
                return 0;
            }
            (0..=tokens.len() - m.len())
                .rev()
                .find(|&p| tokens[p..p + m.len()].iter().zip(&m).all(|(a, b)| a == b))
                .map_or(0, |p| {
                    tokens[p + m.len()..]
                        .iter()
                        .filter(|w| w.chars().any(char::is_alphabetic))
                        .count()
                })
        };
        let mut settled = Vec::new();
        let mut found = self.chorus.detect(text);
        // "The last verse of chapter 3".
        if chorus_refparse::malayalam::names_last_verse(text) {
            for r in found.iter_mut().map(|d| &mut d.reference) {
                if r.verse_start.is_some_and(|v| u32::from(v) == chorus_refparse::malayalam::LAST_VERSE) {
                    r.verse_start = versification::last_verse(i32::from(r.book), i32::from(r.chapter))
                        .and_then(|v| v.try_into().ok());
                }
            }
        }
        let only_one = found.len() == 1;
        let impossible = |d: &chorus_refparse::Detection| {
            let r = d.reference;
            let (book, chapter, verse) = (i32::from(r.book), i32::from(r.chapter), i32::from(r.verse_start?));
            (!is_valid_reference(book, chapter) || !versification::is_valid_verse(book, chapter, verse))
                .then_some((book, chapter, verse))
        };
        self.ml_impossible =
            chorus_refparse::malayalam::has_malayalam(text) && found.iter().any(|d| impossible(d).is_some());
        self.missing = found
            .iter()
            .filter(|d| d.confidence == Confidence::High && d.source == chorus_refparse::Source::Explicit)
            .find_map(impossible);
        let hits = found
            .into_iter()
            .filter(|d| d.confidence >= Confidence::Medium)
            .filter(|d| {
                !self.no_context_book
                    || d.source != chorus_refparse::Source::Context
                    || (self.context_next_only && d.matched.contains("next"))
            })
            .filter_map(|d| {
                let is_settled = d.confidence == Confidence::High
                    && d.source != chorus_refparse::Source::Fuzzy
                    && (words_after(&d.matched) >= 2
                        || (only_one
                            && d.source == chorus_refparse::Source::Explicit
                            && chorus_refparse::malayalam::is_complete(text)));
                let r = d.reference;
                let verse = i32::from(r.verse_start?);
                let book_number = i32::from(r.book);
                let chapter = i32::from(r.chapter);
                if !is_valid_reference(book_number, chapter)
                    || !versification::is_valid_verse(book_number, chapter, verse)
                {
                    return None;
                }
                let book_name = super::books::BOOKS
                    .iter()
                    .find(|b| b.number == book_number)
                    .map_or_else(|| r.book().name.to_string(), |b| b.name.to_string());
                let mut vr = VerseRef {
                    book_number,
                    book_name,
                    chapter,
                    verse_start: verse,
                    verse_end: r.verse_end.map(i32::from),
                };
                clamp_verse_end(&mut vr);
                // A guessed (misheard) book name stays below the auto-queue
                // threshold, so the operator confirms it before it goes live.
                let confidence = if d.source == chorus_refparse::Source::Fuzzy {
                    0.75
                } else if d.confidence == Confidence::High {
                    1.0
                } else {
                    0.85
                };
                if is_settled {
                    settled.push((vr.book_number, vr.chapter, vr.verse_start));
                }
                Some((vr, confidence))
            })
            .collect();
        self.settled = settled;
        hits
    }

    /// The original Rhema direct detector.
    fn detect_base(&mut self, text: &str) -> Vec<Detection> {
        // Step 0: Clean filler phrases from the transcript
        let cleaned = clean_transcript(text);
        let text = &cleaned;

        let mut detections = Vec::new();

        // Step 0b: Check for "previous verse" / "last verse" navigation commands
        if let Some(prev_detection) = self.check_previous_verse_command(text) {
            detections.push(prev_detection);
            return detections;
        }

        // Step 0c: Check if there's a pending incomplete reference.
        // Try to complete it with chapter/verse continuation, or expire on timeout.
        if let Some(ref incomplete) = self.incomplete.clone() {
            let elapsed = incomplete.timestamp.elapsed().as_millis();
            if elapsed > INCOMPLETE_REF_TIMEOUT_MS {
                // Timeout: clean up pending state (EDGE-02).
                self.incomplete = None;
            } else if self.text_names_complete_reference(text) {
                // The speaker has named a whole reference in this utterance, so
                // one parked from an earlier partial is stale. Drop it and let
                // the book matcher below read what was actually said.
                self.incomplete = None;
            } else if let Some(cont) =
                parser::try_extract_continuation(text, incomplete.chapter_is_default)
            {
                match cont {
                    parser::Continuation::ChapterAndVerse(ch, v) => {
                        let mut completed = incomplete.verse_ref.clone();
                        completed.chapter = ch;
                        completed.verse_start = v;
                        if is_valid_reference(completed.book_number, completed.chapter)
                            && versification::is_valid_verse(
                                completed.book_number,
                                completed.chapter,
                                completed.verse_start,
                            )
                        {
                            clamp_verse_end(&mut completed);
                            detections.push(self.make_direct_detection(
                                &completed,
                                compute_confidence(&completed, &completed),
                                text,
                                0,
                                text.len(),
                            ));
                            self.push_recent(&completed);
                            self.context.update(&completed);
                            self.incomplete = None;
                        } else {
                            // The naive completion doesn't exist — the text
                            // may be a correction ("22 20" after "Revelation
                            // 20"), so retry it contextually.
                            self.remember_rejected(&completed);
                            self.incomplete = None;
                            if let Some(d) = self.try_contextual_detection(text) {
                                detections.push(d);
                            }
                        }
                        return detections;
                    }
                    parser::Continuation::VerseOnly(v) => {
                        let mut completed = incomplete.verse_ref.clone();
                        completed.verse_start = v;
                        if is_valid_reference(completed.book_number, completed.chapter)
                            && versification::is_valid_verse(
                                completed.book_number,
                                completed.chapter,
                                completed.verse_start,
                            )
                        {
                            clamp_verse_end(&mut completed);
                            detections.push(self.make_direct_detection(
                                &completed,
                                compute_confidence(&completed, &completed),
                                text,
                                0,
                                text.len(),
                            ));
                            self.push_recent(&completed);
                            self.context.update(&completed);
                            self.incomplete = None;
                        } else {
                            self.remember_rejected(&completed);
                            self.incomplete = None;
                            if let Some(d) = self.try_contextual_detection(text) {
                                detections.push(d);
                            }
                        }
                        return detections;
                    }
                    parser::Continuation::ChapterOnly(ch) => {
                        // Update chapter, reset timeout, keep waiting for verse.
                        let mut updated = incomplete.verse_ref.clone();
                        updated.chapter = ch;
                        self.incomplete = Some(IncompleteRef {
                            verse_ref: updated.clone(),
                            timestamp: Instant::now(),
                            chapter_is_default: false,
                        });
                        self.context.update(&updated);
                        // Fall through to book matcher (text may also contain a new book)
                    }
                }
            }
        }

        // Step 1: Find all book name matches using Aho-Corasick
        let book_matches = self.matcher.find_books(text);

        // Step 1b: If the automaton found nothing, try fuzzy matching as fallback
        let fuzzy_matches: Vec<BookMatch>;
        let effective_matches: &[BookMatch] = if book_matches.is_empty() {
            fuzzy_matches = fuzzy::fuzzy_find_books(text)
                .into_iter()
                .map(|fm| BookMatch {
                    book_number: fm.book_number,
                    book_name: fm.book_name,
                    start: fm.start,
                    end: fm.end,
                })
                .collect();
            &fuzzy_matches
        } else {
            &book_matches
        };

        // Step 2 & 3: Parse references and resolve context
        let mut rejected_reference = false;
        for book_match in effective_matches {
            if let Some(verse_ref) = parser::parse_reference(text, book_match) {
                // Resolve any partial references using context
                let mut resolved = self.context.resolve(&verse_ref);

                // Skip if we couldn't resolve to a meaningful reference
                if resolved.book_number == 0 || resolved.chapter == 0 {
                    self.context.update(&verse_ref);
                    continue;
                }

                // Skip impossible references (e.g., "Mark 30:1" — Mark has 16 chapters)
                if resolved.chapter > 0
                    && !is_valid_reference(resolved.book_number, resolved.chapter)
                {
                    self.remember_rejected(&resolved);
                    rejected_reference = true;
                    continue;
                }

                // Chapter-only: hold for refinement, don't emit yet.
                // The full reference (with verse) will arrive when the user
                // finishes speaking and will be emitted then.
                if resolved.verse_start == 0 {
                    // Detect if chapter was explicitly spoken or defaulted.
                    let after_book = text[book_match.end..].trim();
                    let has_explicit_chapter = parser::starts_with_number(after_book)
                        || after_book.to_lowercase().starts_with("chapter");
                    self.incomplete = Some(IncompleteRef {
                        verse_ref: resolved.clone(),
                        timestamp: Instant::now(),
                        chapter_is_default: !has_explicit_chapter,
                    });
                    self.context.update(&resolved);
                    continue;
                }

                // Skip non-existent verses (e.g., "Revelation 20:22" — Rev 20
                // ends at verse 15), but remember the book/chapter so a
                // follow-up correction without the book name ("22:20") can
                // still resolve (issue #141).
                if !versification::is_valid_verse(
                    resolved.book_number,
                    resolved.chapter,
                    resolved.verse_start,
                ) {
                    self.remember_rejected(&resolved);
                    rejected_reference = true;
                    continue;
                }
                clamp_verse_end(&mut resolved);

                // Full reference — also clear any pending incomplete
                self.incomplete = None;

                // Repeated citations in one utterance ("Revelation 20:22
                // Revelation 20:22 sorry…") parse once per book match —
                // emit each distinct reference only once.
                if detections.iter().any(|d: &Detection| {
                    d.verse_ref.book_number == resolved.book_number
                        && d.verse_ref.chapter == resolved.chapter
                        && d.verse_ref.verse_start == resolved.verse_start
                }) {
                    continue;
                }

                let confidence = compute_confidence(&resolved, &verse_ref);
                let snippet = extract_snippet(text, book_match.start, book_match.end);

                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "timestamp millis won't exceed u64 for centuries"
                )]
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;

                let detection = Detection {
                    verse_ref: resolved.clone(),
                    verse_id: None,
                    confidence,
                    source: DetectionSource::DirectReference,
                    transcript_snippet: snippet,
                    detected_at: now,
                    is_chapter_only: false,
                };

                // Track in recent detections for "previous verse" support
                self.push_recent(&resolved);

                detections.push(detection);
                self.context.update(&resolved);
            }
        }

        // Step 4: Try to resolve a book-less reference ("22 20", "verse 5",
        // "chapter 22 verse 20") against the last book heard (issue #141).
        // Runs when the text has no book name at all, or when every parsed
        // reference was rejected as non-existent — the trailing numbers may
        // be a correction ("Revelation 20 22. 22 20.").
        if detections.is_empty() && (effective_matches.is_empty() || rejected_reference) {
            if let Some(detection) = self.try_contextual_detection(text) {
                detections.push(detection);
            }
        }

        detections
    }

    /// Resolve a book-less reference against recent context. Returns a
    /// detection for chapter+verse patterns; a chapter-only pattern parks an
    /// [`IncompleteRef`] (reusing the normal completion machinery) and
    /// returns `None`.
    fn try_contextual_detection(&mut self, text: &str) -> Option<Detection> {
        if self.no_context_book {
            return None;
        }
        let (book_number, book_name) = {
            let (num, name) = self.context.last_book()?;
            (num, name.to_string())
        };

        let Some(contextual) = parser::parse_contextual(text) else {
            // No keyword or colon pattern — fall back to adjacent number
            // pairs ("22 20": Deepgram never renders spoken chapter:verse
            // corrections with a colon). Same tight window as bare colons;
            // the last pair that exists in the context book wins.
            if !self.context.is_fresh(BARE_COLON_CONTEXT_WINDOW_SECS) {
                return None;
            }
            let (chapter, verse) = parser::extract_adjacent_number_pairs(text)
                .into_iter()
                .rev()
                .find(|&(ch, v)| {
                    is_valid_reference(book_number, ch)
                        && versification::is_valid_verse(book_number, ch, v)
                })?;
            let verse_ref = VerseRef {
                book_number,
                book_name,
                chapter,
                verse_start: verse,
                verse_end: None,
            };
            let correcting = self
                .last_rejected_at
                .is_some_and(|t| t.elapsed().as_secs() < BARE_COLON_CONTEXT_WINDOW_SECS);
            self.push_recent(&verse_ref);
            self.context.update(&verse_ref);
            self.incomplete = None;
            return Some(self.make_direct_detection(
                &verse_ref,
                if correcting { CONTEXTUAL_BARE_COLON_CONFIDENCE } else { CONTEXTUAL_LOOSE_PAIR_CONFIDENCE },
                text,
                0,
                text.len(),
            ));
        };

        let (chapter, verse, confidence) = match contextual {
            parser::ContextualRef::ChapterVerse {
                chapter,
                verse,
                keyword_anchored,
            } => {
                // Bare "N:M" only counts shortly after a citation — it's the
                // pattern most likely to be something else (a time of day).
                if !keyword_anchored && !self.context.is_fresh(BARE_COLON_CONTEXT_WINDOW_SECS) {
                    return None;
                }
                let confidence = if keyword_anchored {
                    CONTEXTUAL_CHAPTER_VERSE_CONFIDENCE
                } else {
                    CONTEXTUAL_BARE_COLON_CONFIDENCE
                };
                (chapter, verse, confidence)
            }
            parser::ContextualRef::VerseOnly(verse) => (
                self.context.last_chapter()?,
                verse,
                CONTEXTUAL_VERSE_ONLY_CONFIDENCE,
            ),
            parser::ContextualRef::ChapterOnly(chapter) => {
                if !is_valid_reference(book_number, chapter) {
                    return None;
                }
                let verse_ref = VerseRef {
                    book_number,
                    book_name,
                    chapter,
                    verse_start: 0,
                    verse_end: None,
                };
                self.context.update(&verse_ref);
                self.incomplete = Some(IncompleteRef {
                    verse_ref,
                    timestamp: Instant::now(),
                    chapter_is_default: false,
                });
                return None;
            }
        };

        if !is_valid_reference(book_number, chapter)
            || !versification::is_valid_verse(book_number, chapter, verse)
        {
            return None;
        }

        let verse_ref = VerseRef {
            book_number,
            book_name,
            chapter,
            verse_start: verse,
            verse_end: None,
        };
        self.push_recent(&verse_ref);
        self.context.update(&verse_ref);
        self.incomplete = None;
        Some(self.make_direct_detection(&verse_ref, confidence, text, 0, text.len()))
    }

    /// Book numbers explicitly named in the text (after transcript cleaning).
    /// Lets the app layer keep reading mode from reinterpreting numbers that
    /// belong to a spoken reference for a different book.
    pub fn mentioned_books(&self, text: &str) -> Vec<i32> {
        let cleaned = clean_transcript(text);
        self.matcher
            .find_books(&cleaned)
            .iter()
            .map(|m| m.book_number)
            .collect()
    }

    /// Record a rejected reference's book (and chapter, when the chapter
    /// itself is valid) as context, so a follow-up correction that omits the
    /// book name can still resolve.
    fn remember_rejected(&mut self, verse_ref: &VerseRef) {
        self.last_rejected_at = Some(std::time::Instant::now());
        let mut ctx_ref = verse_ref.clone();
        ctx_ref.verse_start = 0;
        ctx_ref.verse_end = None;
        if !is_valid_reference(ctx_ref.book_number, ctx_ref.chapter) {
            ctx_ref.chapter = 0;
        }
        self.context.update(&ctx_ref);
    }

    /// Check if text contains a "previous verse" / "last verse" command.
    fn check_previous_verse_command(&self, text: &str) -> Option<Detection> {
        let lower = text.to_lowercase();
        for phrase in PREVIOUS_VERSE_PHRASES {
            if lower.contains(phrase) {
                if let Some(prev_ref) = self.recent_detections.front() {
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "timestamp millis won't exceed u64 for centuries"
                    )]
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64;
                    return Some(Detection {
                        verse_ref: prev_ref.clone(),
                        verse_id: None,
                        confidence: 0.92,
                        source: DetectionSource::DirectReference,
                        transcript_snippet: text.to_string(),
                        detected_at: now,
                        is_chapter_only: false,
                    });
                }
            }
        }
        None
    }

    /// Push a verse ref to the recent detections queue (max 5).
    fn push_recent(&mut self, verse_ref: &VerseRef) {
        // Don't push duplicates of the most recent
        if let Some(front) = self.recent_detections.front() {
            if front.book_number == verse_ref.book_number
                && front.chapter == verse_ref.chapter
                && front.verse_start == verse_ref.verse_start
            {
                return;
            }
        }
        self.recent_detections.push_front(verse_ref.clone());
        if self.recent_detections.len() > 5 {
            self.recent_detections.pop_back();
        }
    }

    /// Build a Detection from a resolved `VerseRef`.
    #[expect(
        clippy::unused_self,
        reason = "method kept on self for future extensibility"
    )]
    fn make_direct_detection(
        &self,
        verse_ref: &VerseRef,
        confidence: f64,
        text: &str,
        start: usize,
        end: usize,
    ) -> Detection {
        let snippet = extract_snippet(text, start, end.min(text.len()));
        #[expect(
            clippy::cast_possible_truncation,
            reason = "timestamp millis won't exceed u64 for centuries"
        )]
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        Detection {
            verse_ref: verse_ref.clone(),
            verse_id: None,
            confidence,
            source: DetectionSource::DirectReference,
            transcript_snippet: snippet,
            detected_at: now,
            is_chapter_only: false,
        }
    }

    /// Test helper: backdate the pending incomplete reference past its
    /// timeout without sleeping.
    #[cfg(test)]
    fn expire_incomplete(&mut self) {
        if let Some(ref mut inc) = self.incomplete {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "timeout constant is far below u64::MAX millis"
            )]
            let past = std::time::Duration::from_millis(INCOMPLETE_REF_TIMEOUT_MS as u64 + 1_000);
            if let Some(ts) = Instant::now().checked_sub(past) {
                inc.timestamp = ts;
            }
        }
    }
}

/// True when the two texts have any word of three or more letters in common.
fn shares_a_word(prev: &str, text: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        s.split_whitespace()
            .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase())
            .filter(|w| w.len() >= 3)
            .collect()
    };
    let a = words(prev);
    words(text).iter().any(|w| a.contains(w))
}

/// Partials of one utterance share most of their opening text.
fn is_same_utterance(prev: &str, text: &str) -> bool {
    // Compare words, not characters: Parakeet re-punctuates and re-cases
    // earlier words between partials ("Now look at" -> "Now, look at"), and
    // a character comparison then took the growing utterance for a new one,
    // so "the next verse" advanced again on every partial (measured in the
    // sermon replay: John 3:17, then 3:19, then 3:21).
    fn words(s: &str) -> Vec<String> {
        s.split_whitespace()
            .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase())
            .filter(|w| !w.is_empty())
            .collect()
    }
    let (a, b) = (words(prev), words(text));
    let shorter = a.len().min(b.len());
    if shorter == 0 {
        return false;
    }
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    // Short partials ("Now look") need every word to agree.
    if shorter < 3 {
        return common == shorter;
    }
    common * 10 >= shorter * 6
}

fn to_chorus_ref(v: &VerseRef) -> chorus_refparse::Reference {
    chorus_refparse::Reference {
        book: u8::try_from(v.book_number).unwrap_or(1).clamp(1, 66),
        chapter: u16::try_from(v.chapter).unwrap_or(1).max(1),
        verse_start: u16::try_from(v.verse_start).ok().filter(|v| *v > 0),
        verse_end: v.verse_end.and_then(|e| u16::try_from(e).ok()),
    }
}

impl Default for DirectDetector {
    fn default() -> Self {
        Self::new()
    }
}

/// Compute a confidence score for the detection.
/// Full explicit references (book + chapter + verse) get 1.0.
/// References missing some parts get lower scores.
fn compute_confidence(_resolved: &VerseRef, original: &VerseRef) -> f64 {
    let mut confidence: f64 = 0.90;

    // Bonus for having explicit chapter
    if original.chapter > 0 {
        confidence += 0.04;
    }

    // Bonus for having explicit verse
    if original.verse_start > 0 {
        confidence += 0.04;
    }

    // Bonus for having explicit book
    if original.book_number > 0 {
        confidence += 0.02;
    }

    confidence.min(1.0_f64)
}

/// The start of the character that byte `at` falls in, or the end of the text.
/// Malayalam letters take three bytes, so counting bytes can land inside one.
fn char_start(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Extract a snippet of text around the reference for context.
fn extract_snippet(text: &str, start: usize, end: usize) -> String {
    let (start, end) = (char_start(text, start), char_start(text, end));
    let snippet_start = char_start(text, start.saturating_sub(30));
    let snippet_end = char_start(text, end + 30);

    // Adjust to word boundaries
    let snippet_start = text[snippet_start..start]
        .rfind(' ')
        .map_or(snippet_start, |p| snippet_start + p + 1);

    let snippet_end = text[end..snippet_end].find(' ').map_or(snippet_end, |p| {
        // Find the end of the relevant portion (after a few more words)
        let after_space = end + p + 1;
        text[after_space..snippet_end]
            .find(' ')
            .map_or(snippet_end, |p2| after_space + p2)
    });

    text[snippet_start..snippet_end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LUK_6_46: &str = "നിങ്ങൾ എന്നെ കർത്താവേ, കർത്താവേ എന്നു വിളിക്കയും ഞാൻ പറയുന്നതു ചെയ്യാതിരിക്കയും ചെയ്യുന്നതു എന്തു?";
    const MAR_6_46: &str = "അവരെ പറഞ്ഞയച്ചു വിട്ടശേഷം താൻ പ്രാർത്ഥിപ്പാൻ മലയിലേക്കു പോയി.";
    const JOH_6_46: &str = "പിതാവിനെ ആരെങ്കിലും കണ്ടിട്ടുണ്ടു എന്നല്ല, ദൈവത്തിന്റെ അടുക്കൽനിന്നു വന്നവൻ മാത്രം പിതാവിനെ കണ്ടിട്ടുണ്ടു.";

    fn gospel_texts() -> Vec<(i32, String)> {
        vec![(41, MAR_6_46.into()), (42, LUK_6_46.into()), (43, JOH_6_46.into())]
    }

    #[test]
    fn malayalam_number_cut_by_a_pause_is_finished() {
        let hear = |first: &str, second: &str| {
            let mut d = DirectDetector::new();
            d.detect_utterance(first, true);
            let r = d.detect_utterance(second, true);
            r.first().map(|r| (r.verse_ref.book_number, r.verse_ref.chapter, r.verse_ref.verse_start))
        };
        let kings = "ഒന്ന് രാജാക്കന്മാരുടെ പുസ്തകം നാലാം അദ്ധ്യായം ഇരുപതാം";
        assert_eq!(hear(kings, "ആറാം വാക്യം"), Some((11, 4, 26)));
        assert_eq!(hear(kings, "ഇരുപത്തിയാറ്"), Some((11, 4, 26)));
        // The verse was complete, or there is no such verse (Jude has 25).
        assert_eq!(hear(&format!("{kings} വാക്യം"), "ആറാം വാക്യം"), Some((11, 4, 6)));
        assert_eq!(hear("യൂദാ ഒന്നാം അധ്യായം ഇരുപത്", "ആറാം വാക്യം"), Some((65, 1, 6)));
    }

    #[test]
    fn test_bookless_gospel_found_from_verse_read_out() {
        // Live test 2026-12-20: "Luke's gospel 6:46" with the book name lost,
        // then the verse read out over the next phrase.
        let mut d = DirectDetector::new();
        let first = d.detect_utterance("മത്തായിയുടെ സുവിശേഷം ഏഴാം അധ്യായത്തിൽ തന്നെ ഒരു ഒരു ഒരു വാക്യം ആകുവാൻ ഇരുപത്തിനാലാം വാക്യം ആകയാൽ", true);
        assert_eq!(first.len(), 1);
        let out = d.detect_utterance(
            "സുവിശേഷം ആറാം അധ്യായത്തിന്റെ നാല്പത്തിയാറാമത്തെ വാക്യം വായിക്കുമ്പോൾ നിങ്ങളെന്നെ കർത്താവേ കർത്താവേ എന്ന്",
            true,
        );
        assert!(out.is_empty(), "no guess from the last book: {out:?}");
        let req = d.take_bookless_request().expect("asks for the verse texts");
        assert_eq!((req.chapter, req.verse), (6, 46));
        assert_eq!(req.books, vec![40, 41, 42, 43]);
        // Not yet enough of the verse read out to be sure.
        assert!(d.supply_bookless_texts(6, 46, gospel_texts()).is_empty());
        let out = d.detect_utterance("വിളിക്കുകയും ഞാൻ പറയുന്നത് ചെയ്യാതിരിക്കുകയും ചെയ്യുന്നതെന്ത്", true);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!((out[0].verse_ref.book_number, out[0].verse_ref.chapter, out[0].verse_ref.verse_start), (42, 6, 46));
    }

    #[test]
    fn test_bookless_without_the_verse_read_shows_nothing() {
        let mut d = DirectDetector::new();
        d.detect_utterance("സുവിശേഷം ആറാം അധ്യായത്തിന്റെ നാല്പത്തിയാറാമത്തെ വാക്യം", true);
        let req = d.take_bookless_request().unwrap();
        assert!(d.supply_bookless_texts(req.chapter, req.verse, gospel_texts()).is_empty());
        for talk in [
            "അപ്പോൾ ഈ ഫൗണ്ടേഷൻ എന്ന് പറയാവുന്ന ഒരു വീടിന്റെ ഫൗണ്ടേഷൻ",
            "ഒരു പ്രത്യേകമായ സാഹചര്യത്തിലാണ് ഇത് പറയുന്നത്",
            "യേശു കർത്താവിൻ്റെ ഒരു പ്രഭാഷണമാണ്",
            // Past the wait: even the verse itself no longer counts.
            "നിങ്ങൾ എന്നെ കർത്താവേ കർത്താവേ എന്നു വിളിക്കയും ഞാൻ പറയുന്നതു ചെയ്യാതിരിക്കയും ചെയ്യുന്നതു എന്തു",
        ] {
            assert!(d.detect_utterance(talk, true).is_empty(), "{talk}");
        }
    }

    #[test]
    fn test_basic_reference() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("Jesus said in John 3:16 that God loved the world");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "John");
        assert_eq!(results[0].verse_ref.chapter, 3);
        assert_eq!(results[0].verse_ref.verse_start, 16);
    }

    #[test]
    fn test_detect_collapsed_fixed() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("open to Galatians 5 12");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Galatians");
        assert_eq!(results[0].verse_ref.chapter, 5);
        assert_eq!(results[0].verse_ref.verse_start, 12);
    }

    #[test]
    fn test_detect_collapsed_fixed2() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("open to Galatians 5 1");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Galatians");
        assert_eq!(results[0].verse_ref.chapter, 5);
        assert_eq!(results[0].verse_ref.verse_start, 1);
    }

    #[test]
    fn test_detect_collapsed_basic_digits() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("David in Psalm 1 1 2 verse one now says");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Psalms");
        assert_eq!(results[0].verse_ref.chapter, 112);
        assert_eq!(results[0].verse_ref.verse_start, 1);
    }

    #[test]
    fn test_single_digit_chapter_and_verse_survive_collapsing() {
        for (text, book, chapter, verse) in [
            ("open to Galatians 5 1", "Galatians", 5, 1),
            ("turn to John 3 5", "John", 3, 5),
            ("let's read Genesis 1 1", "Genesis", 1, 1),
            ("Romans 8 1 is our text", "Romans", 8, 1),
        ] {
            let mut detector = DirectDetector::new();
            let results = detector.detect(text);
            assert!(!results.is_empty(), "no detection for {text:?}");
            assert_eq!(results[0].verse_ref.book_name, book, "book for {text:?}");
            assert_eq!(
                results[0].verse_ref.chapter, chapter,
                "chapter for {text:?}"
            );
            assert_eq!(
                results[0].verse_ref.verse_start, verse,
                "verse for {text:?}"
            );
        }
    }

    /// Collapsing "Genesis 1 1" to chapter 11 used to leave a chapter-only
    /// pending reference, which the next segment ("verse 5") completed into
    /// Genesis 11:5 — a wrong verse emitted with full confidence.
    #[test]
    fn test_collapsing_does_not_poison_pending_chapter() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("let's turn to Genesis 1 1");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Genesis");
        assert_eq!(results[0].verse_ref.chapter, 1);
        assert_eq!(results[0].verse_ref.verse_start, 1);
        assert!(detector.incomplete.is_none());
    }

    #[test]
    fn test_collapses_basic_digits() {
        assert_eq!(collapse_spaced_digits("john 1 1 2"), "john 112");
    }

    #[test]
    fn test_does_not_collapse_single_digit() {
        assert_eq!(collapse_spaced_digits("john 1"), "john 1");
    }

    #[test]
    fn test_does_not_collapse_chapter_verse_pair() {
        assert_eq!(collapse_spaced_digits("john 1 6"), "john 1 6");
        assert_eq!(collapse_spaced_digits("galatians 5 1"), "galatians 5 1");
    }

    #[test]
    fn test_collapses_only_runs_of_three_or_more() {
        assert_eq!(
            collapse_spaced_digits("john 1 1 romans 8 2 8"),
            "john 1 1 romans 828"
        );
    }

    #[test]
    fn test_collapses_digits_with_multiple_spaces() {
        assert_eq!(collapse_spaced_digits("john 1   1   2"), "john 112");
    }

    #[test]
    fn test_collapses_digits_with_surrounding_spaces() {
        assert_eq!(collapse_spaced_digits(" john 1 1 2 "), " john 112 ");
    }

    #[test]
    fn test_punctuation_breaks_a_digit_run() {
        assert_eq!(collapse_spaced_digits("john 1, 1 2"), "john 1, 1 2");
        assert_eq!(collapse_spaced_digits("john 1, 1 2 3"), "john 1, 123");
    }

    #[test]
    fn test_does_not_collapse_existing_verse_format() {
        assert_eq!(collapse_spaced_digits("john 3:16"), "john 3:16");
    }

    #[test]
    fn test_does_not_collapse_decimal_numbers() {
        assert_eq!(collapse_spaced_digits("value 1.2"), "value 1.2");
    }

    #[test]
    fn test_does_not_collapse_alphanumeric_sequences() {
        assert_eq!(collapse_spaced_digits("a1 2b"), "a1 2b");
    }

    #[test]
    fn test_spoken_reference() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("David in Psalm thirty two verse one now says");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Psalms");
        assert_eq!(results[0].verse_ref.chapter, 32);
        assert_eq!(results[0].verse_ref.verse_start, 1);
    }

    #[test]
    fn test_verse_range() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("Let's read Romans 8:28-30 together");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Romans");
        assert_eq!(results[0].verse_ref.chapter, 8);
        assert_eq!(results[0].verse_ref.verse_start, 28);
        assert_eq!(results[0].verse_ref.verse_end, Some(30));
    }

    #[test]
    fn test_numbered_book() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("Paul wrote in 1 Corinthians 13:4 about love");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "1 Corinthians");
        assert_eq!(results[0].verse_ref.chapter, 13);
        assert_eq!(results[0].verse_ref.verse_start, 4);
    }

    #[test]
    fn test_chapter_only_held_as_incomplete() {
        // Chapter-only references are NOT emitted — just held as incomplete for refinement
        let mut detector = DirectDetector::new();
        let results = detector.detect("Genesis 3 is about the fall of man");
        assert!(results.is_empty()); // No emission
        assert!(detector.incomplete.is_some()); // Held for refinement
        let inc = detector.incomplete.as_ref().unwrap();
        assert_eq!(inc.verse_ref.book_name, "Genesis");
        assert_eq!(inc.verse_ref.chapter, 3);
    }

    #[test]
    fn test_chapter_only_no_duplicate_on_repeat() {
        // Same book+chapter in a subsequent call — still held, no emission
        let mut detector = DirectDetector::new();
        let results = detector.detect("Genesis 3");
        assert!(results.is_empty());
        assert!(detector.incomplete.is_some());

        // Same text again — still held
        let results = detector.detect("Genesis 3");
        assert!(results.is_empty());
        assert!(detector.incomplete.is_some());
    }

    #[test]
    fn test_incomplete_ref_completed_by_verse() {
        // Chapter-only held, then refined by verse continuation
        let mut detector = DirectDetector::new();
        // First: chapter-only — held as incomplete, not emitted
        let results = detector.detect("Genesis 3");
        assert!(results.is_empty());
        assert!(detector.incomplete.is_some());

        // Second: verse continuation — refines the detection
        let results = detector.detect("verse 15");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.book_name, "Genesis");
        assert_eq!(results[0].verse_ref.chapter, 3);
        assert_eq!(results[0].verse_ref.verse_start, 15);
        assert!(!results[0].is_chapter_only);
        assert!(detector.incomplete.is_none());
    }

    #[test]
    fn test_new_book_supersedes_incomplete() {
        // EDGE-01: a new book/chapter replaces the pending incomplete cleanly
        let mut detector = DirectDetector::new();
        let results = detector.detect("Genesis 3");
        assert!(results.is_empty()); // chapter-only, not emitted
        assert!(detector.incomplete.is_some());

        // Different book — supersedes Genesis 3
        let results = detector.detect("let's look at John 1");
        assert!(results.is_empty()); // also chapter-only, not emitted
                                     // Incomplete now tracks John 1, not Genesis 3
        let inc = detector.incomplete.as_ref().unwrap();
        assert_eq!(inc.verse_ref.book_name, "John");
    }

    #[test]
    fn test_abandoned_partial_no_stale_state() {
        // EDGE-02: after timeout, incomplete is cleaned up without re-emission
        let mut detector = DirectDetector::new();
        let results = detector.detect("Genesis 3");
        assert!(results.is_empty()); // chapter-only, not emitted
        assert!(detector.incomplete.is_some());

        // Simulate timeout by replacing with an expired timestamp (exceeds 15s)
        detector.incomplete = Some(IncompleteRef {
            verse_ref: detector.incomplete.as_ref().unwrap().verse_ref.clone(),
            timestamp: Instant::now() - std::time::Duration::from_secs(20),
            chapter_is_default: detector.incomplete.as_ref().unwrap().chapter_is_default,
        });

        // Next detect call should clean up without emitting
        let results = detector.detect("something unrelated");
        assert!(results.is_empty());
        assert!(detector.incomplete.is_none());
    }

    #[test]
    fn test_previous_verse_command() {
        let mut detector = DirectDetector::new();
        // First detect a verse
        let results = detector.detect("John 3:16");
        assert!(!results.is_empty());

        // Then ask for "previous verse"
        let results = detector.detect("can you show me the last verse");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "John");
        assert_eq!(results[0].verse_ref.chapter, 3);
        assert_eq!(results[0].verse_ref.verse_start, 16);
    }

    #[test]
    fn test_previous_verse_no_history() {
        let mut detector = DirectDetector::new();
        // No previous detection — should return empty
        let results = detector.detect("go back to that verse");
        assert!(results.is_empty());
    }

    #[test]
    fn test_no_reference() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("The weather is nice today");
        assert!(results.is_empty());
    }

    #[test]
    fn test_spoken_chapter_verse_keywords() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("Isaiah chapter fifty three verse five");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Isaiah");
        assert_eq!(results[0].verse_ref.chapter, 53);
        assert_eq!(results[0].verse_ref.verse_start, 5);
    }

    #[test]
    fn test_multiple_references() {
        let mut detector = DirectDetector::new();
        let results =
            detector.detect("Compare John 3:16 with Romans 5:8 for understanding God's love");
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].verse_ref.book_name, "John");
        assert_eq!(results[1].verse_ref.book_name, "Romans");
    }

    #[test]
    fn test_confidence_range() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("John 3:16");
        assert!(!results.is_empty());
        assert!(results[0].confidence >= 0.90);
        assert!(results[0].confidence <= 1.0);
    }

    #[test]
    fn test_detection_source() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("John 3:16");
        assert!(!results.is_empty());
        assert!(matches!(
            results[0].source,
            DetectionSource::DirectReference
        ));
    }

    #[test]
    fn test_clean_transcript() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("Please open your bibles to Ephesians chapter 6 verse 10");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Ephesians");
    }

    #[test]
    fn test_clean_transcript_lets_turn_to() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("Let's turn to Romans 8:28 and read together");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Romans");
        assert_eq!(results[0].verse_ref.chapter, 8);
        assert_eq!(results[0].verse_ref.verse_start, 28);
    }

    #[test]
    fn test_clean_transcript_the_bible_says_in() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("The bible says in John 3:16 that God loved the world");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "John");
    }

    #[test]
    fn test_clean_transcript_look_at() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("Now look at Genesis 1:1 for the beginning");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Genesis");
    }

    #[test]
    fn test_fuzzy_fallback_filipians() {
        let mut detector = DirectDetector::new();
        let results = detector.detect("Filipians chapter 4 verse 13");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Philippians");
        assert_eq!(results[0].verse_ref.chapter, 4);
        assert_eq!(results[0].verse_ref.verse_start, 13);
    }

    // ========== Translation Command Detection Tests ==========

    #[test]
    fn test_translation_command_basic_niv() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("give me niv"),
            Some("NIV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("read in niv"),
            Some("NIV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("switch to niv"),
            Some("NIV".to_string())
        );
    }

    #[test]
    fn test_translation_command_natural_language() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("can i have it in amplified"),
            Some("AMP".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("can i have that in amplified version"),
            Some("AMP".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("can i have it in esv"),
            Some("ESV".to_string())
        );
    }

    #[test]
    fn test_translation_command_full_names() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("new international version"),
            Some("NIV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("king james version"),
            Some("KJV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("english standard version"),
            Some("ESV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("amplified bible"),
            Some("AMP".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("new living translation"),
            Some("NLT".to_string())
        );
    }

    #[test]
    fn test_translation_command_bare_abbreviations() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("niv"),
            Some("NIV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("esv"),
            Some("ESV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("kjv"),
            Some("KJV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("amp"),
            Some("AMP".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("nasb"),
            Some("NASB".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("nkjv"),
            Some("NKJV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("nlt"),
            Some("NLT".to_string())
        );
    }

    #[test]
    fn test_translation_command_in_sentence() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("show me genesis 3:16 in the amplified"),
            Some("AMP".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("read john 3:16 in niv"),
            Some("NIV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("i want to read that in the message"),
            Some("MSG".to_string())
        );
    }

    #[test]
    fn test_translation_command_message_bible() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("give me the message"),
            Some("MSG".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("read in the message"),
            Some("MSG".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("switch to message"),
            Some("MSG".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("message version"),
            Some("MSG".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("message bible"),
            Some("MSG".to_string())
        );
    }

    #[test]
    fn test_translation_command_csb_hcsb() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("give me csb"),
            Some("CSB".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("christian standard bible"),
            Some("CSB".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("give me hcsb"),
            Some("HCSB".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("holman christian standard"),
            Some("HCSB".to_string())
        );
    }

    #[test]
    fn test_translation_command_revised_standard() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("give me rsv"),
            Some("RSV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("revised standard version"),
            Some("RSV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("give me nrsv"),
            Some("NRSV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("new revised standard"),
            Some("NRSV".to_string())
        );
    }

    #[test]
    fn test_translation_command_good_news() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("give me gnt"),
            Some("GNT".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("give me gnb"),
            Some("GNT".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("good news translation"),
            Some("GNT".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("good news bible"),
            Some("GNT".to_string())
        );
    }

    #[test]
    fn test_translation_command_net_cev() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("give me net"),
            Some("NET".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("new english translation"),
            Some("NET".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("give me cev"),
            Some("CEV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("contemporary english version"),
            Some("CEV".to_string())
        );
    }

    #[test]
    fn test_translation_command_non_english() {
        let detector = DirectDetector::new();
        // Spanish
        assert_eq!(
            detector.detect_translation_command("give me spanish"),
            Some("SpaRV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("read in reina valera"),
            Some("SpaRV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("in spanish"),
            Some("SpaRV".to_string())
        );

        // French
        assert_eq!(
            detector.detect_translation_command("give me french"),
            Some("FreJND".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("read in french"),
            Some("FreJND".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("darby french"),
            Some("FreJND".to_string())
        );

        // Portuguese
        assert_eq!(
            detector.detect_translation_command("give me portuguese"),
            Some("PorBLivre".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("biblia livre"),
            Some("PorBLivre".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("in portuguese"),
            Some("PorBLivre".to_string())
        );
    }

    #[test]
    fn test_translation_command_case_insensitive() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("GIVE ME NIV"),
            Some("NIV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("Give Me Amplified"),
            Some("AMP".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("CAN I HAVE IT IN ESV"),
            Some("ESV".to_string())
        );
    }

    #[test]
    fn test_translation_command_show_me_variations() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("show me niv"),
            Some("NIV".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("show me amplified"),
            Some("AMP".to_string())
        );
        assert_eq!(
            detector.detect_translation_command("show me the message"),
            Some("MSG".to_string())
        );
    }

    #[test]
    fn test_translation_command_no_match() {
        let detector = DirectDetector::new();
        assert_eq!(
            detector.detect_translation_command("genesis 3 verse 16"),
            None
        );
        assert_eq!(
            detector.detect_translation_command("the weather is nice"),
            None
        );
        assert_eq!(
            detector.detect_translation_command("tell me about the bible"),
            None
        );
    }

    #[test]
    fn test_translation_command_not_in_ordinary_talk() {
        let detector = DirectDetector::new();
        for said in [
            "I met a Spanish man",
            "the French army came",
            "he preached in Spanish.",
            "the message of the cross",
            "there is hope in the message of the cross",
            "show me the message of the cross",
            "cast the net on the other side",
            "I read it in the network news",
            "he spoke with an amplified voice",
        ] {
            assert_eq!(detector.detect_translation_command(said), None, "{said}");
        }
        assert_eq!(
            detector.detect_translation_command("Can you read that in Spanish, please?"),
            Some("SpaRV".to_string())
        );
    }

    #[test]
    fn test_book_names_next_to_other_scripts_do_not_crash() {
        // Lowercasing "\u{130}" makes it a byte longer, and Malayalam letters
        // take three bytes: both once cut a letter in half and crashed.
        let mut detector = DirectDetector::new();
        for said in [
            "\u{130}\u{130}\u{130} Psalm\u{d30}\u{d3e}\u{d1c}\u{d3e}\u{d35}\u{d4d}",
            "\u{130} look at \u{130}\u{130} Romans 8:28 \u{d05}\u{d35}\u{d7b}",
            "\u{d38}\u{d02}\u{d16}\u{d4d}\u{d2f}\u{d3e}\u{d2a}\u{d41}\u{d38}\u{d4d}\u{d24}\u{d15}\u{d02} Genesis 1:1 \u{d38}\u{d02}\u{d16}\u{d4d}\u{d2f}\u{d3e}\u{d2a}\u{d41}\u{d38}\u{d4d}\u{d24}\u{d15}\u{d02}",
        ] {
            for cut in (0..said.len()).filter(|&i| said.is_char_boundary(i)) {
                detector.detect(&said[cut..]);
            }
        }
    }

    #[test]
    fn test_translation_command_partial_match() {
        let detector = DirectDetector::new();
        // Should match even with extra words
        assert_eq!(
            detector.detect_translation_command(
                "i would like to read that in amplified version please"
            ),
            Some("AMP".to_string())
        );
        assert_eq!(
            detector
                .detect_translation_command("could you show me that verse in the niv translation"),
            Some("NIV".to_string())
        );
    }

    // ========== Cross-Segment Detection Tests ==========

    #[test]
    fn test_cross_segment_acts_3_22() {
        // The exact bug scenario from logs:
        // "...Acts" → "chapter three..." → "22..."
        let mut detector = DirectDetector::new();

        // Segment 1: Book-only "Acts"
        let results = detector.detect("God had put in his mouth. Acts");
        assert!(results.is_empty());
        assert!(detector.incomplete.is_some());
        let inc = detector.incomplete.as_ref().unwrap();
        assert_eq!(inc.verse_ref.book_name, "Acts");
        assert!(inc.chapter_is_default);

        // Segment 2: Chapter continuation
        let results = detector.detect("chapter three, and I'm reading from verse");
        assert!(results.is_empty()); // ChapterOnly — still waiting for verse
        assert!(detector.incomplete.is_some());
        let inc = detector.incomplete.as_ref().unwrap();
        assert_eq!(inc.verse_ref.chapter, 3);
        assert!(!inc.chapter_is_default);

        // Segment 3: Verse completion via bare number
        let results = detector.detect("22. Acts three, for Moses truly");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Acts");
        assert_eq!(results[0].verse_ref.chapter, 3);
        assert_eq!(results[0].verse_ref.verse_start, 22);
    }

    #[test]
    fn test_cross_segment_chapter_and_verse_combined() {
        // Book-only → "chapter 3 verse 22" in one segment
        let mut detector = DirectDetector::new();

        let results = detector.detect("let's read Acts");
        assert!(results.is_empty());

        let results = detector.detect("chapter 3 verse 22");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.book_name, "Acts");
        assert_eq!(results[0].verse_ref.chapter, 3);
        assert_eq!(results[0].verse_ref.verse_start, 22);
    }

    #[test]
    fn test_bare_number_as_chapter_after_book_only() {
        // "Acts" → "3" → "22"
        let mut detector = DirectDetector::new();

        let results = detector.detect("turn to Acts");
        assert!(results.is_empty());
        assert!(detector.incomplete.as_ref().unwrap().chapter_is_default);

        // Bare "3" = chapter (because book-only)
        let results = detector.detect("3");
        assert!(results.is_empty());
        let inc = detector.incomplete.as_ref().unwrap();
        assert_eq!(inc.verse_ref.chapter, 3);

        // Bare "22" = verse (chapter already set)
        let results = detector.detect("22");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.chapter, 3);
        assert_eq!(results[0].verse_ref.verse_start, 22);
    }

    #[test]
    fn test_verse_keyword_anywhere_in_text() {
        // "Genesis 3" → "and I'm reading from verse 15"
        let mut detector = DirectDetector::new();

        let results = detector.detect("Genesis 3");
        assert!(results.is_empty());

        let results = detector.detect("and I'm reading from verse 15");
        assert!(!results.is_empty());
        assert_eq!(results[0].verse_ref.chapter, 3);
        assert_eq!(results[0].verse_ref.verse_start, 15);
    }

    // --- Issue #141: verse-existence validation + contextual resolution ---

    #[test]
    fn test_nonexistent_verse_not_emitted() {
        // Revelation 20 ends at verse 15 — 20:22 must never be emitted.
        let mut detector = DirectDetector::new();
        let results = detector.detect("Revelation 20:22");
        assert!(results.is_empty());
    }

    #[test]
    fn test_repunctuated_partials_are_one_utterance() {
        assert!(is_same_utterance(
            "Now look at the very next verse.",
            "Now, look at the very next verse. Paul says the same thing in Romans chapter."
        ));
        assert!(!is_same_utterance("Now look at the very next verse.", "And we know that all things"));
    }

    #[test]
    fn test_next_verse_advances_once_across_partials() {
        let mut detector = DirectDetector::new();
        assert_eq!(detector.detect("Please open your Bibles with me to John chapter three, verse sixteen.").len(), 1);
        detector.detect("For God so loved the world, that he gave his only Son.");
        let mut shown = Vec::new();
        for partial in [
            "Now look at the very next verse.",
            "Now, look at the very next verse. Paul says the same.",
            "Now look at the very next verse. Paul says the same thing in Romans chapter.",
            "Now, look at the very next verse. Paul says the same thing in Romans chapter 8.",
        ] {
            for d in detector.detect(partial) {
                shown.push((d.verse_ref.chapter, d.verse_ref.verse_start));
            }
        }
        assert!(shown.iter().all(|&(c, v)| c == 3 && v == 17), "{shown:?}");
    }

    #[test]
    fn test_rewritten_partials_advance_once_and_repeats_advance_again() {
        // Live test 2026-11-07: one "next verse" came through as
        // "Then next source." -> "Till next shows." -> "Tell next."
        let mut d = DirectDetector::new();
        assert_eq!(d.detect_utterance("Romans chapter three verse six.", true).len(), 1);
        let mut shown = Vec::new();
        for (text, fin) in [("Then next source.", false), ("Till next shows.", false), ("Tell next.", true)] {
            for r in d.detect_utterance(text, fin) {
                shown.push(r.verse_ref.verse_start);
            }
        }
        assert!(!shown.is_empty() && shown.iter().all(|&v| v == 7), "{shown:?}");
        // Saying it again, word for word, is a new command.
        let again: Vec<_> = d.detect_utterance("Next verse.", true).iter().map(|r| r.verse_ref.verse_start).collect();
        assert_eq!(again, vec![8]);
        let again: Vec<_> = d.detect_utterance("Next verse.", true).iter().map(|r| r.verse_ref.verse_start).collect();
        assert_eq!(again, vec![9]);
    }

    #[test]
    fn test_settled_only_when_speaker_moved_on() {
        let mut d = DirectDetector::new();
        d.detect_utterance("John chapter 3 verse 1", false);
        assert!(d.settled().is_empty(), "number may still grow: 1 -> 16");
        d.detect_utterance("John chapter 3 verse 16 for God so", false);
        assert_eq!(d.settled(), &[(43, 3, 16)]);
        d.detect_utterance("Joshua 1 9, be strong and", false);
        assert_eq!(d.settled(), &[(6, 1, 9)]);
    }

    #[test]
    fn test_loose_number_pair_needs_confirmation() {
        // Live test: "Luke chapter 5 verse 2" then a mumble heard as
        // "4.5, Taiwan." must not go straight to the screen.
        let mut detector = DirectDetector::new();
        assert_eq!(detector.detect("Luke chapter 5 verse 2.").len(), 1);
        let results = detector.detect("4.5, Taiwan.");
        if let Some(r) = results.first() {
            assert!(r.confidence < 0.80, "auto-shown at {}", r.confidence);
        }
    }

    #[test]
    fn test_correction_pair_is_still_trusted() {
        let mut detector = DirectDetector::new();
        assert!(detector.detect("Revelation 20 22.").is_empty());
        let results = detector.detect("22 20.");
        assert_eq!(results.len(), 1);
        assert!(results[0].confidence >= 0.90);
    }

    #[test]
    fn test_invalid_verse_then_bare_colon_correction() {
        // The incident from issue #141: preacher says "Revelation 20:22"
        // (doesn't exist), then corrects to "22:20" without the book name.
        let mut detector = DirectDetector::new();

        let results = detector.detect("Revelation 20:22");
        assert!(results.is_empty());

        let results = detector.detect("22:20");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.book_number, 66);
        assert_eq!(results[0].verse_ref.chapter, 22);
        assert_eq!(results[0].verse_ref.verse_start, 20);
        assert!(results[0].confidence >= 0.90);
    }

    #[test]
    fn test_late_verse_after_emitted_reference() {
        // After a complete reference is emitted, a later "verse N" must still
        // resolve against it (the incomplete machine is cleared on emit).
        let mut detector = DirectDetector::new();

        let results = detector.detect("Revelation chapter 20 verse 2");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.verse_start, 2);

        let results = detector.detect("and the dragon was bound as john saw");
        assert!(results.is_empty());

        let results = detector.detect("now verse 5 says");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.book_number, 66);
        assert_eq!(results[0].verse_ref.chapter, 20);
        assert_eq!(results[0].verse_ref.verse_start, 5);
    }

    #[test]
    fn test_late_verse_number_long_gap() {
        // "Revelation chapter 20" parks an incomplete ref; after its 15s
        // timeout expires, "verse 2" must still resolve via context.
        let mut detector = DirectDetector::new();

        let results = detector.detect("Revelation chapter 20");
        assert!(results.is_empty());
        assert!(detector.incomplete.is_some());

        detector.expire_incomplete();

        let results = detector.detect("verse 2");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.book_number, 66);
        assert_eq!(results[0].verse_ref.chapter, 20);
        assert_eq!(results[0].verse_ref.verse_start, 2);
    }

    #[test]
    fn test_contextual_requires_context() {
        // With no book ever heard, book-less patterns must not fire.
        let mut detector = DirectDetector::new();
        assert!(detector.detect("22:20").is_empty());
        assert!(detector.detect("verse 5").is_empty());
    }

    #[test]
    fn test_bare_colon_chapter_exceeds_context_book() {
        // Revelation has 22 chapters — "50:1" can't resolve against it.
        let mut detector = DirectDetector::new();
        detector.detect("Revelation 20:2");
        assert!(detector.detect("50:1").is_empty());
    }

    #[test]
    fn test_contextual_nonexistent_verse_rejected() {
        // Context is Revelation; "20:22" is book-less but still impossible.
        let mut detector = DirectDetector::new();
        detector.detect("Revelation 22:1");
        assert!(detector.detect("20:22").is_empty());
    }

    #[test]
    fn test_contextual_chapter_only_parks_incomplete() {
        // "chapter 22" with Revelation context parks an incomplete ref that
        // the normal continuation machinery then completes.
        let mut detector = DirectDetector::new();
        detector.detect("Revelation 20:2");

        let results = detector.detect("turn to chapter 22");
        assert!(results.is_empty());
        let inc = detector.incomplete.as_ref().unwrap();
        assert_eq!(inc.verse_ref.book_number, 66);
        assert_eq!(inc.verse_ref.chapter, 22);

        let results = detector.detect("verse 20");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.chapter, 22);
        assert_eq!(results[0].verse_ref.verse_start, 20);
    }

    #[test]
    fn test_invalid_continuation_updates_context() {
        // "Revelation 20" pending, then "22:20" — the continuation colon
        // pattern must yield 22:20, not treat 22 as a bare verse.
        let mut detector = DirectDetector::new();

        let results = detector.detect("Revelation 20");
        assert!(results.is_empty());

        let results = detector.detect("22:20");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.book_number, 66);
        assert_eq!(results[0].verse_ref.chapter, 22);
        assert_eq!(results[0].verse_ref.verse_start, 20);
    }

    #[test]
    fn test_contextual_ignores_time_of_day() {
        let mut detector = DirectDetector::new();
        detector.detect("Revelation 20:2");
        assert!(detector.detect("the service starts at 10:30").is_empty());
        assert!(detector.detect("10:30 am tomorrow").is_empty());
    }

    #[test]
    fn test_correction_pair_after_invalid_citation() {
        // Live-test flow: Deepgram renders "Revelation 20:22" as
        // "Revelation 20 22." and the correction as "22 20." — no colons.
        let mut detector = DirectDetector::new();

        let results = detector.detect("Revelation 20 22.");
        assert!(results.is_empty());

        let results = detector.detect("22 20.");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.book_number, 66);
        assert_eq!(results[0].verse_ref.chapter, 22);
        assert_eq!(results[0].verse_ref.verse_start, 20);
    }

    #[test]
    fn test_correction_pair_with_pending_incomplete() {
        // Partials park "Revelation 20" as incomplete before the correction
        // arrives; the naive completion (20:22) is invalid and must fall
        // through to the pair correction.
        let mut detector = DirectDetector::new();

        detector.detect("Revelation");
        detector.detect("20 22");
        assert!(detector.detect("Revelation 20 22.").is_empty());

        let results = detector.detect("22 20.");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.chapter, 22);
        assert_eq!(results[0].verse_ref.verse_start, 20);
    }

    #[test]
    fn test_single_utterance_pair_correction() {
        // Citation and correction arrive in one final: the invalid pairs
        // (20:22, 22:22) are skipped, the last valid pair (22:20) wins.
        let mut detector = DirectDetector::new();

        let results = detector.detect("Revelation 20 22. 22 20.");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.book_number, 66);
        assert_eq!(results[0].verse_ref.chapter, 22);
        assert_eq!(results[0].verse_ref.verse_start, 20);
    }

    #[test]
    fn test_number_verse_correction() {
        // "22 verse 20" — chapter spoken without the "chapter" keyword.
        let mut detector = DirectDetector::new();

        assert!(detector.detect("Revelation chapter 20 verse 22.").is_empty());

        let results = detector.detect("22 verse 20.");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.book_number, 66);
        assert_eq!(results[0].verse_ref.chapter, 22);
        assert_eq!(results[0].verse_ref.verse_start, 20);
    }

    #[test]
    fn test_pair_requires_context() {
        let mut detector = DirectDetector::new();
        assert!(detector.detect("22 20.").is_empty());
    }

    #[test]
    fn test_mentioned_books() {
        let detector = DirectDetector::new();
        assert_eq!(detector.mentioned_books("Revelation chapter 20 verse 22"), vec![66]);
        assert_eq!(detector.mentioned_books("22 verse 20."), Vec::<i32>::new());
    }

    #[test]
    fn test_sorry_correction_live_sequence() {
        // Exact live-test flow: repeated invalid citation, "oh, sorry", then
        // the bare-pair correction — first within one utterance, then the
        // partial without the correction must not invent a verse.
        let mut detector = DirectDetector::new();

        let results = detector.detect("Revelation chapter 20 22 Revelation 20 22 Oh, sorry.");
        assert!(results.is_empty(), "must not invent Rev 20:1, got {results:?}");

        let results =
            detector.detect("Revelation chapter 20 22 Revelation 20 22 oh, sorry. 22 20.");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.book_number, 66);
        assert_eq!(results[0].verse_ref.chapter, 22);
        assert_eq!(results[0].verse_ref.verse_start, 20);
    }

    #[test]
    fn test_contraction_is_not_a_book() {
        // "we're" must not match the Revelation alias "Re".
        let detector = DirectDetector::new();
        assert!(detector
            .mentioned_books("We're opening our bible to the book of Hebrews chapter 12.")
            .iter()
            .all(|&b| b == 58));
    }

    #[test]
    fn test_verse_range_end_clamped() {
        // John 3 ends at verse 36 — a range end past that is dropped, but
        // the valid start still emits.
        let mut detector = DirectDetector::new();
        let results = detector.detect("John 3:16-99");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].verse_ref.verse_start, 16);
        assert_eq!(results[0].verse_ref.verse_end, None);
    }

    /// Issue #152: the operator manually put Ezekiel 33:15-16 on air; while the
    /// preacher read v16 the app switched itself to Isaiah 1:16.
    ///
    /// Ezekiel 33:14-16 contains "that which is lawful and right", so a partial
    /// ending on "is" matched the Isaiah alias, parked an incomplete Isaiah
    /// reference and rewrote the context book. The next "verse sixteen"
    /// completed it to Isaiah 1:16 at full confidence.
    #[test]
    fn issue_152_reading_a_verse_containing_is_does_not_become_isaiah() {
        let mut detector = DirectDetector::new();
        detector.detect("he hath given again that which is");
        let after = detector.detect("verse sixteen");
        let isaiah: Vec<_> = after
            .iter()
            .filter(|d| d.verse_ref.book_number == 23)
            .collect();
        assert!(
            isaiah.is_empty(),
            "the word \"is\" resolved to Isaiah: {after:?}"
        );
    }

    /// Issue #152: announcing "our text is Ephesians 2:8" jumped to Isaiah 2.
    ///
    /// "is" matched Isaiah, and the parser then scanned the rest of the
    /// utterance for numbers — finding Ephesians' own "2:8" — so Isaiah 2:8 was
    /// emitted at confidence 1.00 *before* Ephesians 2:8. The UI presents the
    /// first detection in the batch.
    #[test]
    fn issue_152_announcing_a_text_does_not_emit_isaiah_first() {
        let mut detector = DirectDetector::new();
        let detections = detector.detect("our text this morning is Ephesians 2:8");
        assert!(
            !detections.is_empty(),
            "Ephesians 2:8 should still be detected"
        );
        assert!(
            detections.iter().all(|d| d.verse_ref.book_number != 23),
            "Isaiah leaked into the batch: {detections:?}"
        );
        let first = &detections[0];
        assert_eq!(first.verse_ref.book_number, 49, "expected Ephesians");
        assert_eq!(first.verse_ref.chapter, 2);
        assert_eq!(first.verse_ref.verse_start, 8);
    }

    /// Deepgram writes a spoken "one thirty-six" as two numbers, so
    /// "Psalm 136 verse 1" arrives as "Psalm 1 36 verse 1" and used to be
    /// detected as Psalms 1:1 at full confidence — the wrong psalm on air.
    #[test]
    fn psalm_chapter_split_into_digit_groups_is_rejoined() {
        let mut detector = DirectDetector::new();
        let out = detector.detect("Psalm 1 36 verse 1.");
        assert_eq!(out.len(), 1, "expected one detection, got {out:?}");
        assert_eq!(out[0].verse_ref.book_number, 19, "Psalms");
        assert_eq!(out[0].verse_ref.chapter, 136);
        assert_eq!(out[0].verse_ref.verse_start, 1);
    }

    #[test]
    fn two_digit_chapter_split_is_rejoined() {
        let mut detector = DirectDetector::new();
        let out = detector.detect("Psalm 2 3 verse 4");
        assert_eq!(out[0].verse_ref.chapter, 23);
        assert_eq!(out[0].verse_ref.verse_start, 4);
    }

    /// The whole announcement from the service that surfaced this, which names
    /// two psalms in one breath.
    #[test]
    fn split_chapter_survives_a_multi_reference_utterance() {
        let mut detector = DirectDetector::new();
        let out = detector.detect(
            "Let's open our Bibles to Psalms chapter 100 and Psalm 1 36 verse 1",
        );
        let refs: Vec<(i32, i32)> = out
            .iter()
            .map(|d| (d.verse_ref.chapter, d.verse_ref.verse_start))
            .collect();
        assert!(refs.contains(&(136, 1)), "expected Psalms 136:1 in {refs:?}");
        assert!(
            !refs.iter().any(|&(c, _)| c == 1),
            "Psalms 1 must not appear: {refs:?}"
        );
    }

    /// A single chapter number before "verse" must keep its old meaning.
    #[test]
    fn single_chapter_numbers_are_untouched() {
        for (text, chapter, verse) in [
            ("Psalm 5 verse 10", 5, 10),
            ("Psalm 1 verse 1", 1, 1),
            ("John 3 verse 16", 3, 16),
            ("Romans 8 verse 28", 8, 28),
            ("Genesis 1 verse 1", 1, 1),
        ] {
            let mut detector = DirectDetector::new();
            let out = detector.detect(text);
            assert_eq!(out[0].verse_ref.chapter, chapter, "{text:?}");
            assert_eq!(out[0].verse_ref.verse_start, verse, "{text:?}");
        }
    }

    /// Joining is only allowed when the result is a real reference, so a pair
    /// that would invent a chapter falls through to the existing rules.
    #[test]
    fn rejoining_requires_the_result_to_exist() {
        // Jude has one chapter; "9 9" cannot become Jude 99.
        let mut detector = DirectDetector::new();
        let out = detector.detect("Jude 9 9 verse 1");
        assert!(
            out.iter().all(|d| d.verse_ref.chapter != 99),
            "invented a chapter: {out:?}"
        );
    }


    /// A bare book name in a partial parks a reference with chapter 1. When the
    /// speaker then states the whole thing, that parked reference used to
    /// swallow the new verse number: "Psalm" then "Psalm 103 verse 5" gave
    /// Psalms 1:5 instead of 103:5.
    #[test]
    fn a_parked_reference_does_not_hijack_a_newly_stated_one() {
        let mut detector = DirectDetector::new();
        detector.detect("Psalm");
        let out = detector.detect("Psalm 103 verse 5.");
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].verse_ref.chapter, 103);
        assert_eq!(out[0].verse_ref.verse_start, 5);
    }

    /// A partial that runs into the next citation parks it; the final then
    /// settles on only the first sentence. "…Psalm 13" followed by
    /// "Psalm 15 verse 4" used to be detected as Psalms 13:4.
    #[test]
    fn a_reference_trailing_from_a_partial_does_not_win_over_the_final() {
        let mut detector = DirectDetector::new();
        detector.detect("Psalm 15 verse 4. Psalm 13");
        let out = detector.detect("Psalm 15 verse 4.");
        assert_eq!(out[0].verse_ref.chapter, 15);
        assert_eq!(out[0].verse_ref.verse_start, 4);
    }

    /// The guard must only fire when the new text is self-sufficient, or the
    /// late-callout and self-correction handling from #142 would break.
    #[test]
    fn book_less_continuations_still_complete_a_parked_reference() {
        let mut detector = DirectDetector::new();
        detector.detect("Let us turn to Romans chapter 8");
        let out = detector.detect("verse 28");
        assert_eq!(out.len(), 1, "the late verse callout was lost: {out:?}");
        assert_eq!(out[0].verse_ref.book_number, 45, "Romans");
        assert_eq!(out[0].verse_ref.chapter, 8);
        assert_eq!(out[0].verse_ref.verse_start, 28);
    }

    /// Run the finals of a live Malayalam test (Jayden's laptop) through
    /// the detector and list what it showed.
    fn ml_session(finals: &[&str]) -> Vec<String> {
        let mut detector = DirectDetector::new();
        let mut shown = Vec::new();
        for f in finals {
            for d in detector.detect_utterance(f, true) {
                let v = &d.verse_ref;
                shown.push(format!("{} {}:{}", v.book_number, v.chapter, v.verse_start));
            }
        }
        shown
    }

    /// Live test 2026-11-07 17:20: pauses split each reference into pieces.
    #[test]
    fn malayalam_reference_split_by_pauses_is_joined() {
        let shown = ml_session(&[
            "സങ്കീർത്തനം അമ്പത്തി മൂന്ന്",
            "കക്ട്",
            "നക്ക",
            "സ കംപ്പ സ",
            "ആ",
            "എട്ട",
            "തസ ഉൽപത്തി",
            "സങ്കീര്ത്തനം",
            "ഇരുപത്തിമൂന്ന്",
            "ഒന്നാം വാക്യം",
        ]);
        assert_eq!(shown, vec!["19 23:1"], "Psalms 23:1 only");
    }

    #[test]
    fn malayalam_lone_verse_after_chatter_does_not_attach_to_old_chapter() {
        let shown = ml_session(&["സങ്കീർത്തനം അമ്പത്തി മൂന്ന്", "കക്ട്", "ശ സംക്ഷ", "ആ എട്ട വി സോസ ര"]);
        assert!(shown.is_empty(), "{shown:?}");
    }

    #[test]
    fn malayalam_book_number_verse_in_three_pieces() {
        let shown = ml_session(&["രണ്ടാം ദിനവൃത്താന്തം", "ഏഴാം അദ്ധ്യായം", "പതിനാലാം വാക്യം"]);
        assert_eq!(shown, vec!["14 7:14"]);
    }

    #[test]
    fn malayalam_full_live_session_two() {
        let shown = ml_session(&[
            "സങ്കീർത്തനം അമ്പത്തി മൂന്ന്", "കക്ട്", "നക്ക", "സ കംപ്പ സ", "ആ", "എട്ട", "തസ ഉൽപത്തി",
            "സങ്കീര്ത്തനം", "ഇരുപത്തിമൂന്ന്", "ശ സംക്ഷ", "ദിനവൃത്താന്തം", "പതിനഞ്ച്", "വാക്യം അഞ്ച്",
            "ആ എട്ട വി സോസ ര",
        ]);
        // Chronicles without ഒന്നാം/രണ്ടാം: 1 Chronicles is a guess, but
        // never the old Psalms 53.
        assert_eq!(shown, vec!["13 15:5"]);
    }

    #[test]
    fn malayalam_live_session_three() {
        let a = ml_session(&["സങ്കീർത്തനം", "അമ്പത്തിയെട്ട്", "വാക്യം ഏഴ്", "ഉ"]);
        let b = ml_session(&[
            "വെളിപ്പാട് ഇരുപത്തഞ്ച്", "ഇ ഇ സി ദ വാഷ എൻ ചാറ്റർ",
            "ഇവിട ചെയ്ത് വഷാണ് ഐറ്റ് ശ വെളിപ്പാട് ഇരുപത്തഞ്ച്", "വാക്യം അഞ്ച്", "അ",
            "ആ", "വെളിപ്പാട് അമ്പത്തി അഞ്ച്ച്", "വാക്യം പതിനഞ്ച്",
        ]);
        assert_eq!(a, vec!["19 58:7".to_string()]);
        // Revelation has 22 chapters: chapters 25 and 55 must show nothing.
        assert!(b.is_empty(), "{b:?}");
    }

    /// Live test 2026-11-07 17:47: "<chapter>-ന്റെ <verse>", garbled
    /// Samuels, and a pause between chapter and verse.
    #[test]
    fn malayalam_live_session_four() {
        let a = ml_session(&["ന്യായാധിപന്മാര് ഇരുപത്", "മൂന്ന്"]);
        assert_eq!(a, vec!["7 20:3".to_string()]);
        let b = ml_session(&["ഒന്നാം ഷാംമ്പുവിൽ", "മുപ്പതിന്റെ", "ഒന്ന്", "ഷമേൽ ഒന്ന്", "ഒന്ന്"]);
        assert_eq!(b, vec!["9 30:1".to_string()]);
        let c = ml_session(&[
            "വൺ സാമുുവൽ ഒന്നിന്റെ മൂന്ന്",
            "വൺ സാമുവൽ ടടു ഇന്റെ",
            "രണ്ട്",
            "വന് സാമുവേൽ രണ്ടിന്റെ മൂന്ന്",
            "വന് സാംഗുവേൽ രണ്ടിന്റെ അഞ്ച്",
        ]);
        assert_eq!(c, vec!["9 1:3", "9 2:3", "9 2:5"]);
    }

    /// Live test 2026-11-08 16:36-16:40 (Indic-Transcribe).
    #[test]
    fn malayalam_live_session_six() {
        let a0 = ml_session(&["ഒന്ന് തെസ്ലോനിക്കർ", "അഞ്ചിൻ്റെ ഒന്ന്"]);
        assert_eq!(a0, vec!["52 5:1".to_string()], "without the line before");
        let a = ml_session(&["യോഹന്നാൻ ഏറെ അഞ്ച്", "ഒന്ന് തെസ്ലോനിക്കർ", "അഞ്ചിൻ്റെ ഒന്ന്"]);
        assert_eq!(a, vec!["52 5:1".to_string()]);
        let b = ml_session(&["ഉത്തമഗീതം രണ്ടാം രണ്ടിൻ്റെ പതിനഞ്ച്"]);
        assert_eq!(b, vec!["22 2:15".to_string()]);
        let c = ml_session(&["മിഖ", "അഞ്ചിൻ്റെ മൂന്ന്"]);
        assert_eq!(c, vec!["33 5:3".to_string()]);
    }

    /// Like the app: partials and finals through the detector and the
    /// partial confirmer. Returns (event index, verse) for each shown.
    fn ml_stream(events: &[(bool, &str)]) -> Vec<(usize, String)> {
        let mut detector = DirectDetector::new();
        let mut confirmer = crate::PartialConfirmer::new();
        let mut shown = Vec::new();
        for (i, (fin, text)) in events.iter().enumerate() {
            let found = detector.detect_utterance(text, *fin);
            for d in confirmer.filter_settled(found, *fin, detector.settled()) {
                let v = &d.verse_ref;
                shown.push((i, format!("{} {}:{}", v.book_number, v.chapter, v.verse_start)));
            }
        }
        shown
    }

    /// Previews hold the words written so far: a reference shows from the
    /// first one in which it is complete, and a half-written one shows
    /// nothing early.
    #[test]
    fn malayalam_previews_show_reference_early() {
        let shown = ml_stream(&[
            (false, "പുറപ്പാട് ഇരുപതിൻ്റെ"),
            (false, "പുറപ്പാട് ഇരുപതിൻ്റെ പന്ത്രണ്ട്"),
            (false, "പുറപ്പാട് ഇരുപതിൻ്റെ പന്ത്രണ്ട് നമുക്ക്"),
            (false, "പുറപ്പാട് ഇരുപതിൻ്റെ പന്ത്രണ്ട് നമുക്ക് ഒന്ന്"),
            (false, "പുറപ്പാട് ഇരുപതിൻ്റെ പന്ത്രണ്ട് നമുക്ക് ഒന്ന് വായിക്കാം"),
            (true, "പുറപ്പാട് ഇരുപതിൻ്റെ പന്ത്രണ്ട് നമുക്ക് ഒന്ന് വായിക്കാം ദൈവവചനം"),
        ]);
        // Repeats are dropped later by the app's DetectionMerger.
        assert!(shown.iter().all(|(_, v)| v == "2 20:12"), "{shown:?}");
        assert_eq!(shown.first().map(|s| s.0), Some(1), "{shown:?}");
        // 20 may be the beginning of 26: the next word tells.
        let open = ml_stream(&[
            (false, "റോമർ എട്ടാം അധ്യായം ഇരുപത്"),
            (false, "റോമർ എട്ടാം അധ്യായം ഇരുപത്തിയാറാം"),
            (false, "റോമർ എട്ടാം അധ്യായം ഇരുപത്തിയാറാം വാക്യം"),
        ]);
        assert!(open.iter().all(|(i, v)| *i > 0 && v == "45 8:26"), "{open:?}");
    }

    /// Malayalam fast + accurate: the fast engine's previews may show a
    /// misheard verse; the accurate engine's final then shows the right one.
    #[test]
    fn malayalam_combo_final_corrects_fast_guess() {
        let shown = ml_stream(&[
            (false, "യോഹന്നാൻ ഇരുപതിന്റെ അഞ്ച്"),
            (false, "യോഹന്നാൻ ഇരുപതിന്റെ അഞ്ച് നമുക്ക്"),
            (true, "യോഹന്നാൻ ഇരുപതിന്റെ ആറ് നമുക്ക് വായിക്കാം"),
        ]);
        assert_eq!(shown.last().map(|s| s.1.as_str()), Some("43 20:6"), "{shown:?}");
        assert_eq!(shown.first().map(|s| s.0), Some(0), "quick guess shown early: {shown:?}");
        // The fast engine garbles the name; the final still finds it.
        let late = ml_stream(&[
            (false, "ഫെബ്രായർ പത്തിന്റെ"),
            (false, "ഫെബ്രായർ പത്തിന്റെ ഇരുപത്"),
            (true, "എബ്രായർ പത്തിന്റെ ഇരുപത്"),
        ]);
        assert_eq!(late.last().map(|s| s.1.as_str()), Some("58 10:20"), "{late:?}");
    }

    /// Live test 2026-11-10 with the official quick engine: a reference
    /// split at a pause, with a cut-off restart in the second piece.
    #[test]
    fn malayalam_live_session_seven() {
        let a = ml_session(&["മൂന്ന് യോഹന്നാൻ", "ഒന്നിൻ ഒന്നിൻ്റെ അഞ്ച്"]);
        assert_eq!(a, vec!["64 1:5".to_string()]);
        let b = ml_session(&["ടീത്തോസ് രണ്ട് ഒന്ന്"]);
        assert_eq!(b, vec!["56 2:1".to_string()]);
        let c = ml_session(&["യാക്കോബ് അഞ്ചിൻ്റെ", "പതിനെട്ട്"]);
        assert_eq!(c, vec!["59 5:18".to_string()]);
    }

    /// A quick guess that lost its book name does not borrow the last
    /// book (the test sermon showed Acts 5:22 for a Galatians 5:22 the
    /// quick engine heard without its name); the final still may.
    #[test]
    fn malayalam_preview_does_not_borrow_last_book() {
        let shown = ml_stream(&[
            (true, "അപ്പൊസ്തലപ്രവൃത്തികൾ നാലാം അധ്യായം പന്ത്രണ്ടാം വാക്യം"),
            (false, "അഞ്ചാം അധ്യായം ഇരുപത്തിരണ്ടാം വാക്യം"),
            (false, "അഞ്ചാം അധ്യായം ഇരുപത്തിരണ്ടാം വാക്യം നമുക്ക്"),
        ]);
        assert_eq!(shown.iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), vec!["44 4:12"], "{shown:?}");
        let fin = ml_stream(&[
            (true, "അപ്പൊസ്തലപ്രവൃത്തികൾ നാലാം അധ്യായം പന്ത്രണ്ടാം വാക്യം"),
            (false, "അഞ്ചാം അധ്യായം ഇരുപത്തിരണ്ടാം വാക്യം"),
            (true, "അഞ്ചാം അധ്യായം ഇരുപത്തിരണ്ടാം വാക്യം"),
        ]);
        assert_eq!(fin.last().map(|s| s.1.as_str()), Some("44 5:22"), "{fin:?}");
    }

    /// Live test 2026-11-08 15:27 with Indic-Transcribe, which writes
    /// "ൻ്റെ" for "ന്റെ" and splits references at pauses.
    #[test]
    fn malayalam_live_session_five() {
        let a = ml_session(&["പുറപ്പാട് ഇരുപതിൻ്റെ പന്ത്രണ്ട്"]);
        assert_eq!(a, vec!["2 20:12".to_string()]);
        let b = ml_session(&["ലേവ്യ പുസ്തകം പതിനഞ്ചിൻ്റെ മൂന്ന്"]);
        assert_eq!(b, vec!["3 15:3".to_string()]);
        let c = ml_session(&["ആവർത്തന പുസ്തകം", "ഒന്നിൻ്റെ", "പതിനാല്"]);
        assert_eq!(c, vec!["5 1:14".to_string()]);
        let d = ml_session(&["പുറപ്പാട് ഇരുപത്", "പന്ത്രണ്ടാം വച വാക്യം"]);
        assert_eq!(d, vec!["2 20:12".to_string()]);
    }

    /// Live test 2026-11-07 17:56: "Second Chronicles fifteen" … "Five"
    /// showed 2 Chronicles 5:5. The partial "Five." moved the waiting
    /// reference to chapter 5 and its final then read verse 5.
    #[test]
    fn chapter_then_paused_verse_is_read_once() {
        let mut d = DirectDetector::new();
        let mut shown = Vec::new();
        for (fin, text) in [
            (true, "Second Chronicles fifteen one."),
            (false, "Second Chronicles fifteen."),
            (true, "Second Chronicles fifteen"),
            (false, "Five."),
            (true, "Five"),
        ] {
            for r in d.detect_utterance(text, fin) {
                let v = &r.verse_ref;
                shown.push(format!("{} {}:{}", v.book_number, v.chapter, v.verse_start));
            }
        }
        assert_eq!(shown.last().map(String::as_str), Some("14 15:5"), "{shown:?}");
        assert!(!shown.iter().any(|s| s == "14 5:5"), "{shown:?}");
    }

    /// Live test 2026-12-23: "Ezekiel" was not understood and its chapter
    /// and verse were shown as Job, the book before it.
    #[test]
    fn malayalam_live_session_eight() {
        // Live test 2026-12-23 at night, as the accurate engine wrote it.
        let shown = ml_session(&[
            "രാമകീർത്തനം", "ഒന്ന് നാല്", "വാക്യങ്ങൾ",
            "ഇഷ്യാവ് പ്രവചനം അഞ്ചിൻ്റെ ഒന്ന്",
            "ഐസായ ഒന്നിന്റെ അഞ്ചാം വാക്യം",
            // Isaiah 4 has six verses: 4:9 must not turn into 1:9.
            "ഇഷായ", "നാലിൻ്റെ ഒൻപത്", "വാക്യം",
            "ഐഷയ", "രണ്ടിന്റെ പതിനൊന്ന് വാക്യം",
            "കൊറിന്ത്യ ലേഖനം ഒന്നിൻ്റെ നാലിൻ്റെ ഒന്ന്",
            "കൊറിന്ത്യ രണ്ട് മൂന്നാം അദ്ധ്യായം ഒന്നാം വാക്യം",
            "ഒറിന്ത്യർ ലേഖനം രണ്ടിൻ്റെ", "മൂന്നാം അദ്ധ്യായം", "ആറാം വാക്യം",
            "ഫോറിന്ത്യ ലേഖനം ഒന്ന്", "അഞ്ചാം അദ്ധ്യായം", "ഒന്ന് വാക്യം",
        ]);
        assert_eq!(
            shown,
            [
                "19 1:4", "23 5:1", "23 1:5", "23 2:11", "46 4:1",
                "47 3:1", "47 3:6", "46 5:1",
            ]
        );
    }

    #[test]
    fn malayalam_old_chapter_is_not_used_for_a_new_one() {
        let mut d = DirectDetector::new();
        assert_eq!(d.detect_utterance("യെശയ്യാവ് ഒന്നാം അദ്ധ്യായം അഞ്ചാം വാക്യം", true).len(), 1);
        // A chapter that does not have this verse, with or without the book.
        assert!(d.detect_utterance("യെശയ്യാവ് നാലിന്റെ ഒൻപത് വാക്യം", true).is_empty());
        assert!(d.detect_utterance("നാലിന്റെ ഒൻപത് വാക്യം", true).is_empty());
        // The chapter on its own, then its verse after a long pause.
        assert!(d.detect_utterance("ആറാം അദ്ധ്യായം", true).is_empty());
        d.ml_carry = None;
        let found = d.detect_utterance("മൂന്നാം വാക്യം", true);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].verse_ref.chapter, found[0].verse_ref.verse_start), (6, 3));
    }

    #[test]
    fn malayalam_its_verse_after_a_long_pause() {
        // Live sermon 2026-12-28: 11 s between the chapter and its verse.
        let mut d = DirectDetector::new();
        d.detect_utterance("ആവർത്തന പുസ്തകം പതിനേഴാം അദ്ധ്യായം നൽകി", true);
        let (_, at) = d.ml_carry.as_mut().expect("carried on");
        *at = at.checked_sub(std::time::Duration::from_secs(11)).unwrap();
        let found = d.detect_utterance("അതിൻ്റെ പതിനഞ്ച് മുതലുള്ള വാക്യം ഒന്ന് വായിച്ചെടുക്കണം", true);
        assert_eq!(found.len(), 1);
        let v = &found[0].verse_ref;
        assert_eq!((v.book_number, v.chapter, v.verse_start), (5, 17, 15));
    }

    #[test]
    fn malayalam_chapter_said_twice_is_not_a_verse() {
        let shown = ml_session(&["ഉൽപ്പത്തി പുസ്തകം ട്വന്റി വൺ ഇരുപത്തി ഒന്നിന്റെ തുടക്കത്തിൽ ഒരു വർഷം കഴിഞ്ഞപ്പോൾ എങ്ങനെയാണ് ട്വന്റി വൺ ഒന്നാമത്തെ വാക്യം"]);
        assert_eq!(shown, ["1 21:1"]);
    }

    #[test]
    fn malayalam_leftover_verse_word_adds_nothing() {
        // "വാക്യം" left over from one reference, then a new book: only the
        // new one, not also "verse 1" of the old chapter.
        let shown = ml_session(&["റോമർ എട്ടിന്റെ മൂന്ന്", "വാക്യം", "ഒന്ന് കൊരിന്ത്യർ നാലിൻ്റെ ഒന്നാം വാക്യം"]);
        assert_eq!(shown, ["45 8:3", "46 4:1"]);
    }

    #[test]
    fn malayalam_preview_waits_for_the_number_after_the_name() {
        let mut d = DirectDetector::new();
        assert!(d.detect_utterance("കൊരിന്ത്യർ രണ്ടിന്റെ മൂന്ന്", false).is_empty());
        let found = d.detect_utterance("കൊരിന്ത്യർ രണ്ടിന്റെ മൂന്നാം അദ്ധ്യായം ആറാം വാക്യം", true);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].verse_ref.book_number, found[0].verse_ref.chapter), (47, 3));
    }

    #[test]
    fn malayalam_unheard_book_never_borrows_the_last_one() {
        let job = "ഇയ്യോബ് അഞ്ചാം അധ്യായം ഒന്നാം വാക്യം";
        let verse = "പതിനാറാം അധ്യായം മൂന്നാം വാക്യം";
        assert_eq!(ml_session(&[job, "ബബബബ പ്രവചനം", verse]), ["18 5:1"]);
        assert_eq!(ml_session(&[job, "എസ് എ കെ എൽ പ്രവചനം", verse]), ["18 5:1", "26 16:3"]);
        // With no new book named, the last one still counts.
        assert_eq!(ml_session(&[job, verse]), ["18 5:1", "18 16:3"]);
    }

    /// The number of a letter or book may come after its name, and the
    /// chapter after a pause.
    #[test]
    fn malayalam_numbered_book_then_pause() {
        let verse = "രണ്ടാം അധ്യായം മൂന്നാം വാക്യം";
        for (name, shown) in [
            ("കൊരിന്ത്യർക്ക് എഴുതിയ ഒന്നാം ലേഖനം", "46 2:3"),
            ("തിമൊഥെയൊസിന് എഴുതിയ രണ്ടാം ലേഖനം", "55 2:3"),
            ("രാജാക്കന്മാരുടെ ഒന്നാം പുസ്തകം", "11 2:3"),
        ] {
            assert_eq!(ml_session(&["ആമോസ് നാലാം അധ്യായം അഞ്ചാം വാക്യം", name, verse]), ["30 4:5", shown]);
        }
        assert_eq!(
            ml_session(&["യോഹന്നാൻ എഴുതിയ മൂന്നാം ലേഖനം", "ഒന്നാം വാക്യം"]),
            ["64 1:1"]
        );
    }

    /// Mentioning another book must not make "next verse" forget its place.
    // A preview has shown "the next verse" already: the finished text of the
    // same phrase must not go on once more.
    #[test]
    fn malayalam_next_verse_goes_on_from_where_it_is_told() {
        let mut d = DirectDetector::new();
        d.note_read_out(4, 13, 30, "", 0.88);
        d.go_on_from(4, 13, 29);
        let found = d.detect_utterance("അടുത്ത വാക്യം ഒന്ന് വായിച്ചാട്ടെ", true);
        assert_eq!(found.last().map(|f| (f.verse_ref.book_number, f.verse_ref.chapter, f.verse_ref.verse_start)), Some((4, 13, 30)));
    }

    #[test]
    fn malayalam_next_verse_after_a_book_is_mentioned() {
        assert_eq!(
            ml_session(&[
                "ഒന്ന് കൊരിന്ത്യർ രണ്ടാം അധ്യായം മൂന്നാം വാക്യം",
                "ദിന ദിനവൃത്താന്തങ്ങളുടെ പുസ്തകം",
                "അടുത്ത വാക്യം",
            ]),
            ["46 2:3", "46 2:4"]
        );
    }

    /// The first and the last verse of a chapter, the speaker's own
    /// corrections, and English mixed in.
    #[test]
    fn malayalam_everyday_ways_to_say_a_reference() {
        for (said, shown) in [
            ("യോഹന്നാൻ മൂന്നാം അധ്യായത്തിന്റെ അവസാന വാക്യം", "43 3:36"),
            ("ഇരുപത്തിമൂന്നാം സങ്കീർത്തനം അവസാനത്തെ വാക്യം", "19 23:6"),
            ("റോമർ എട്ടാം അധ്യായം ആദ്യത്തെ വാക്യം", "45 8:1"),
            ("ഉല്പത്തി നാലാം അധ്യായം സോറി മൂന്നാം അധ്യായം അഞ്ചാം വാക്യം", "1 3:5"),
            ("പുറപ്പാട് തുറക്കാം പത്താം അധ്യായം ഒന്നാം വാക്യം", "2 10:1"),
            ("ജോൺ ചാപ്റ്റർ ത്രീ വേഴ്സ് സിക്സ്റ്റീൻ", "43 3:16"),
            ("ചാപ്റ്റർ ട്വെന്റിസെവൻ ഓഫ് ജെനസിസ് വേഴ്സ് വൺ", "1 27:1"),
            ("മത്തായി 5-ാം അധ്യായം 3-ാം വാക്യം", "40 5:3"),
        ] {
            assert_eq!(ml_session(&[said]), [shown], "{said}");
        }
    }

    /// An English chapter after a name nobody can make out is not a chapter
    /// of the book on screen (it was: Romans 3:5).
    #[test]
    fn malayalam_unknown_book_with_an_english_chapter() {
        let romans = "റോമർ എട്ടാം അധ്യായം ഒന്നാം വാക്യം";
        assert_eq!(ml_session(&[romans, "ബബബബ ചാപ്റ്റർ ത്രീ വേഴ്സ് ഫൈവ്"]), ["45 8:1"]);
        assert_eq!(ml_session(&[romans, "ചാപ്റ്റർ ത്രീ വേഴ്സ് ഫൈവ്"]), ["45 8:1", "45 3:5"]);
    }

    /// Live test 2026-12-25: a date is no book, and a misheard Joshua is.
    #[test]
    fn malayalam_live_test_1225() {
        assert_eq!(ml_session(&["ഫെബ്രുവരി അഞ്ച്", "ഒന്ന്"]), Vec::<String>::new());
        assert_eq!(ml_session(&["ഓശോയുടെ പുസ്തകം പതിനഞ്ചിൻ്റെ", "അഞ്ച്"]), ["6 15:5"]);
        assert_eq!(
            ml_session(&["എറേമിയാ എന്ന പുസ്തകം", "പതിമൂന്നാം അദ്ധ്യായം പന്ത്രണ്ടാം വാക്യം"]),
            ["24 13:12"]
        );
        assert_eq!(
            ml_session(&["കൊറിന്ത്യർക്ക് രണ്ടാമെഴുതിയ ലേഖനത്തിൽ അഞ്ചാം അധ്യായം", "പതിനഞ്ചാം വാക്യം"]),
            ["47 5:15"]
        );
    }

    /// In a sermon, numbers and names in the chatter before a reference must
    /// not get mixed into it, and must not be read as one.
    #[test]
    fn malayalam_references_inside_a_sermon() {
        assert_eq!(
            ml_session(&[
                "യാക്കോബിനോടും യോഹന്നാനോടും നീരസപ്പെട്ടുതുടങ്ങി",
                "ഒന്ന് രണ്ട് മൂന്ന് എന്ന് എണ്ണി പറയാൻ കഴിയില്ല",
                "രണ്ടാം യോഹന്നാൻ ഒന്നാം അദ്ധ്യായം ഏഴാം വാക്യം വായിക്കാം",
            ]),
            ["63 1:7"]
        );
        assert_eq!(
            ml_session(&["സ്നേഹം ആറ് പന്ത്രണ്ട് പാട്ടുകൾ മൂന്നാം യോഹന്നാൻ ഒന്നിന്റെ രണ്ടാം വാക്യം"]),
            ["64 1:2"]
        );
        assert_eq!(ml_session(&["യാക്കോബ് രണ്ടിന്റെ പതിമൂന്ന്", "നാലു ഭാര്യ", "നാലു ഭാഗത്തും"]), ["59 2:13"]);
        // The book number just before a pause still counts.
        assert_eq!(ml_session(&["ഒന്നാം", "യോഹന്നാൻ മൂന്നാം അദ്ധ്യായം പതിനാറാം വാക്യം"]), ["62 3:16"]);
    }
}
