//! Malayalam support: rewrites a Malayalam transcript into the English
//! word order the reference grammar already understands.
//!
//! "യോഹന്നാൻ മൂന്നാം അദ്ധ്യായം പതിനാറാം വാക്യം" (John, third chapter,
//! sixteenth verse) becomes "john chapter 3 verse 16". Malayalam puts the
//! chapter/verse word after its number, so those words are moved in front.
//!
//! Handled:
//! - book names as in the 1910 Sathyavedapusthakam, common modern spellings,
//!   and case endings ("റോമരിൽ", "യോഹന്നാന്റെ", "സങ്കീർത്തനത്തിൽ")
//! - number words 1-176, cardinal and ordinal ("പതിനാറ്", "പതിനാറാം",
//!   "പതിനാറാമത്തെ", "ഇരുപത്തിമൂന്ന്", "നൂറ്റിപ്പത്തൊമ്പത്"), digits,
//!   Malayalam digits, and "16-ാം"
//! - അദ്ധ്യായം / അധ്യായം (chapter), വാക്യം / വചനം (verse)
//! - ranges: "നാലു മുതൽ ഏഴു വരെ" (4 to 7), "എട്ടും ഒമ്പതും" (8 and 9)
//! - numbered books: "ഒന്നാം കൊരിന്ത്യർ", "1 യോഹന്നാൻ",
//!   "കൊരിന്ത്യർക്ക് എഴുതിയ ഒന്നാം ലേഖനം"
//! - English words pass through untouched, so mixed speech still works.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use crate::ml_sound;

/// True when the text contains Malayalam script.
pub fn has_malayalam(text: &str) -> bool {
    text.chars().any(is_ml)
}

fn is_ml(c: char) -> bool {
    ('\u{0D00}'..='\u{0D7F}').contains(&c)
}

// ---------------------------------------------------------------------------
// Spelling normalization
// ---------------------------------------------------------------------------

const VIRAMA: char = '\u{0D4D}';

/// One canonical spelling: composed vowel signs, atomic chillu letters
/// written as consonant + virama, no joiners, ASCII digits.
pub fn norm(word: &str) -> String {
    let mut s = word
        .replace("\u{0D46}\u{0D3E}", "\u{0D4A}") // െ + ാ -> ൊ
        .replace("\u{0D47}\u{0D3E}", "\u{0D4B}") // േ + ാ -> ോ
        .replace("\u{0D46}\u{0D57}", "\u{0D57}") // െ + ൗ -> ൗ
        .replace('\u{0D4C}', "\u{0D57}"); // ൌ -> ൗ
    s = s.replace(['\u{200C}', '\u{200D}'], "");
    // Speech engines sometimes double a vowel sign ("നാാല").
    for sign in ['\u{0D3E}', '\u{0D3F}', '\u{0D40}', '\u{0D41}', '\u{0D46}', '\u{0D47}'] {
        let two: String = [sign, sign].iter().collect();
        while s.contains(&two) {
            s = s.replace(&two, &sign.to_string());
        }
    }
    let mut out = String::with_capacity(s.len() + 8);
    let is_sign = |c: char| matches!(c, '\u{0D3E}'..='\u{0D4C}' | '\u{0D57}');
    let mut prev = ' ';
    for c in s.chars() {
        // Two different vowel signs in a row ("അമ്പത്തിുമൂന്നാം"): keep the
        // first.
        if is_sign(c) && is_sign(prev) {
            continue;
        }
        prev = c;
        match c {
            '\u{0D7A}' => out.push_str("ണ്"),
            '\u{0D7B}' => out.push_str("ന്"),
            '\u{0D7C}' | '\u{0D4E}' => out.push_str("ര്"),
            '\u{0D7D}' => out.push_str("ല്"),
            '\u{0D7E}' => out.push_str("ള്"),
            '\u{0D7F}' => out.push_str("ക്"),
            '\u{0D66}'..='\u{0D6F}' => {
                out.push(char::from(b'0' + (c as u32 - 0x0D66) as u8));
            }
            _ => out.push(c),
        }
    }
    // A chillu followed by a virama ("ൻ്റെ", newer spelling of "ന്റെ")
    // gives a doubled virama above.
    while out.contains("\u{0D4D}\u{0D4D}") {
        out = out.replace("\u{0D4D}\u{0D4D}", "\u{0D4D}");
    }
    out
}

/// Remembers what was worked out for each word. Every live preview repeats
/// the words of the one before, and comparing a word with every book name
/// is the slow part of reading a transcript.
struct Memo<T>(OnceLock<Mutex<HashMap<String, T>>>);

impl<T: Clone> Memo<T> {
    /// Emptied when full, so a long service does not fill the memory.
    const MAX: usize = 20_000;

    const fn new() -> Self {
        Self(OnceLock::new())
    }

    fn get(&self, word: &str, kind: &str, work_out: impl FnOnce() -> T) -> T {
        let seen = self.0.get_or_init(Default::default);
        let key = format!("{kind}\0{word}");
        // Not held while working it out: that may ask for other words.
        if let Some(t) = seen.lock().ok().and_then(|m| m.get(&key).cloned()) {
            return t;
        }
        let t = work_out();
        if let Ok(mut m) = seen.lock() {
            if m.len() >= Self::MAX {
                m.clear();
            }
            m.insert(key, t.clone());
        }
        t
    }
}

/// The part of a word that stays the same when endings are added: drop a
/// final virama, "ു" (half-u) or "ം".
fn stem(word: &str) -> String {
    let w = norm(word);
    w.strip_suffix(VIRAMA)
        .or_else(|| w.strip_suffix('\u{0D41}'))
        .or_else(|| w.strip_suffix('\u{0D02}'))
        .unwrap_or(&w)
        .to_string()
}

// ---------------------------------------------------------------------------
// Books
// ---------------------------------------------------------------------------

/// Malayalam book names -> an English alias the grammar knows. Numbered
/// books map to the family name; "ഒന്നാം"/"1" before them picks the book.
const BOOKS: &[(&str, &[&str])] = &[
    ("genesis", &["ഉല്പത്തി", "ഉൽപ്പത്തി", "ഉത്പത്തി"]),
    ("exodus", &["പുറപ്പാട്"]),
    ("leviticus", &["ലേവ്യപുസ്തകം", "ലേവ്യർ", "ലേവ്യ"]),
    ("numbers", &["സംഖ്യാപുസ്തകം", "സംഖ്യ"]),
    ("deuteronomy", &["ആവർത്തനപുസ്തകം", "ആവർത്തനം"]),
    ("joshua", &["യോശുവ", "യോശുവാ"]),
    ("judges", &["ന്യായാധിപന്മാർ"]),
    ("ruth", &["രൂത്ത്"]),
    ("samuel", &["ശമൂവേൽ", "ശമുവേൽ", "സാമുവേൽ"]),
    ("kings", &["രാജാക്കന്മാർ"]),
    ("chronicles", &["ദിനവൃത്താന്തം"]),
    ("ezra", &["എസ്രാ", "എസ്ര"]),
    ("nehemiah", &["നെഹെമ്യാവ്", "നെഹമ്യാവ്", "നെഹെമ്യാ"]),
    ("esther", &["എസ്ഥേർ", "എസ്തേർ", "എസ്ഥേറ്"]),
    ("job", &["ഇയ്യോബ്"]),
    ("psalms", &["സങ്കീർത്തനം", "സങ്കീർത്തനങ്ങൾ"]),
    ("proverbs", &["സദൃശവാക്യങ്ങൾ", "സദൃശവാക്യം"]),
    ("ecclesiastes", &["സഭാപ്രസംഗി"]),
    ("song of solomon", &["ഉത്തമഗീതം", "ഉത്തമഗീതങ്ങൾ"]),
    ("isaiah", &["യെശയ്യാവ്", "യെശയ്യാ", "ഏശയ്യാ", "യെശായാ"]),
    ("jeremiah", &["യിരെമ്യാവ്", "യിരമ്യാവ്", "യിരെമ്യാ", "ജെറമിയ", "ജെറെമിയാ"]),
    ("lamentations", &["വിലാപങ്ങൾ", "വിലാപം"]),
    ("ezekiel", &["യെഹെസ്കേൽ", "യെഹസ്കേൽ", "എസെക്കിയേൽ", "എസക്കിയേൽ"]),
    ("daniel", &["ദാനീയേൽ", "ദാനിയേൽ"]),
    ("hosea", &["ഹോശേയ", "ഹോശേയാ"]),
    ("joel", &["യോവേൽ"]),
    ("amos", &["ആമോസ്"]),
    ("obadiah", &["ഓബദ്യാവ്", "ഓബദ്യാ", "ഒബദ്യാവ്"]),
    ("jonah", &["യോനാ", "യോന"]),
    ("micah", &["മീഖാ", "മിഖാ"]),
    ("nahum", &["നഹൂം"]),
    ("habakkuk", &["ഹബക്കൂക്ക്", "ഹബക്കൂക്"]),
    ("zephaniah", &["സെഫന്യാവ്", "സെഫന്യാ"]),
    ("haggai", &["ഹഗ്ഗായി", "ഹഗ്ഗായ്"]),
    ("zechariah", &["സെഖര്യാവ്", "സെഖര്യാ", "സഖറിയാ"]),
    ("malachi", &["മലാഖി"]),
    ("matthew", &["മത്തായി"]),
    ("mark", &["മർക്കൊസ്", "മർക്കോസ്"]),
    ("luke", &["ലൂക്കൊസ്", "ലൂക്കോസ്"]),
    ("john", &["യോഹന്നാൻ"]),
    ("acts", &["പ്രവൃത്തികൾ", "അപ്പൊസ്തലപ്രവൃത്തികൾ", "അപ്പോസ്തലപ്രവൃത്തികൾ", "പ്രവർത്തികൾ"]),
    ("romans", &["റോമർ", "റോമാ"]),
    ("corinthians", &["കൊരിന്ത്യർ", "കൊരിന്ത്യ"]),
    ("galatians", &["ഗലാത്യർ", "ഗലാത്യ"]),
    ("ephesians", &["എഫെസ്യർ", "എഫേസ്യർ", "എഫെസ്യ"]),
    ("philippians", &["ഫിലിപ്പിയർ", "ഫിലിപ്പ്യർ", "ഫിലിപ്പിയ"]),
    ("colossians", &["കൊലൊസ്സ്യർ", "കൊലോസ്യർ", "കൊലോസ്സ്യർ"]),
    ("thessalonians", &["തെസ്സലൊനീക്യർ", "തെസ്സലോനിക്യർ", "തെസലോനിക്യർ"]),
    ("timothy", &["തിമൊഥെയൊസ്", "തിമൊഥെയോസ്", "തിമോത്തിയോസ്"]),
    ("titus", &["തീത്തൊസ്", "തീത്തോസ്"]),
    ("philemon", &["ഫിലേമോൻ"]),
    ("hebrews", &["എബ്രായർ", "എബ്രായ"]),
    ("james", &["യാക്കോബ്"]),
    ("peter", &["പത്രൊസ്", "പത്രോസ്"]),
    ("jude", &["യൂദാ"]),
    ("revelation", &["വെളിപ്പാട്", "വെളിപാട്"]),
];

/// English book names as a Malayalam speech engine writes them when a
/// preacher says them in English ("ജോൺ ത്രീ സിക്സ്റ്റീൻ").
const ENGLISH_BOOKS: &[(&str, &[&str])] = &[
    ("genesis", &["ജെനസിസ്", "ജനസിസ്", "ജെനിസിസ്"]),
    ("exodus", &["എക്സോഡസ്", "എക്സൊഡസ്", "എക്സഡസ്"]),
    ("leviticus", &["ലെവിറ്റിക്കസ്", "ലേവിറ്റിക്കസ്"]),
    ("numbers", &["നമ്പേഴ്സ്", "നമ്പർസ്"]),
    ("deuteronomy", &["ഡ്യൂട്ടറോണമി", "ഡ്യൂറ്ററോണമി", "ഡിയൂട്ടറോണമി", "ഡ്യൂട്ടോണമി", "ഡ്യൂട്രോണമി", "ന്യൂട്രോണമി", "ന്യൂട്ടറോണമി", "ന്യൂട്ടോണമി"]),
    ("joshua", &["ജോഷ്വ", "ജോഷ്വാ", "ജോഷുവ"]),
    ("judges", &["ജഡ്ജസ്"]),
    ("ruth", &["റൂത്ത്"]),
    ("samuel", &["സാമുവൽ", "സാമുവേൽ", "സാമുവെൽ"]),
    ("kings", &["കിങ്സ്", "കിംഗ്സ്"]),
    ("chronicles", &["ക്രോണിക്കിൾസ്", "ക്രോണിക്കിൾ"]),
    ("nehemiah", &["നെഹമിയ", "നെഹെമിയ"]),
    ("esther", &["എസ്തർ", "എസ്ഥർ"]),
    ("psalms", &["സാംസ്", "സാം", "സാംസ്‌", "സോം"]),
    ("proverbs", &["പ്രോവെർബ്സ്", "പ്രോവർബ്സ്", "പ്രൊവെർബ്സ്"]),
    ("ecclesiastes", &["എക്ലീസിയാസ്റ്റസ്", "എക്ലീസിയസ്റ്റസ്"]),
    ("isaiah", &["ഐസയ", "ഐസയ്യ", "ഐസൈയ", "ഐസായ", "ഇസയ്യ", "ഐസിയ", "ഐസയാ", "ഐസെയ"]),
    ("jeremiah", &["ജെറമിയ", "ജെറമിയാ", "ജെറെമിയ"]),
    ("lamentations", &["ലാമെന്റേഷൻസ്"]),
    ("ezekiel", &["എസീക്കിയൽ", "എസെക്കിയൽ", "ഇസീക്കിയൽ"]),
    ("daniel", &["ഡാനിയേൽ", "ഡാനിയൽ"]),
    ("hosea", &["ഹോസിയ", "ഹോസിയാ"]),
    ("joel", &["ജോയൽ", "ജോവൽ"]),
    ("obadiah", &["ഒബദിയ", "ഒബദിയാ"]),
    ("jonah", &["ജോണ", "ജോനാ"]),
    ("micah", &["മൈക്ക", "മൈക്കാ"]),
    ("habakkuk", &["ഹബക്കുക്ക്", "ഹബക്കുക്"]),
    ("zephaniah", &["സെഫനിയ", "സെഫനിയാ"]),
    ("haggai", &["ഹഗായ്", "ഹഗായി"]),
    ("zechariah", &["സെക്കറിയ", "സക്കറിയ"]),
    ("malachi", &["മലാക്കി", "മലാഖൈ"]),
    ("matthew", &["മാത്യു", "മാത്യൂ", "മാത്ത്യു", "മാത്യുസ്"]),
    ("mark", &["മാർക്ക്", "മാർക്"]),
    ("luke", &["ലൂക്ക്", "ലൂക്", "ലൂക്കെ"]),
    ("john", &["ജോൺ", "ജോണ്"]),
    ("acts", &["ആക്ട്സ്", "ആക്ട്സ്‌"]),
    ("romans", &["റോമൻസ്", "റോമൻസ്‌"]),
    ("corinthians", &["കൊരിന്ത്യൻസ്", "കൊറിന്ത്യൻസ്", "കൊരിന്തിയൻസ്", "കൊറിന്തിയൻസ്"]),
    ("galatians", &["ഗലേഷ്യൻസ്", "ഗലാത്യൻസ്", "ഗലേഷ്യൻസ്"]),
    ("ephesians", &["എഫേഷ്യൻസ്", "എഫീഷ്യൻസ്", "എഫെഷ്യൻസ്", "എഫേസിയൻസ്"]),
    ("philippians", &["ഫിലിപ്പിയൻസ്", "ഫിലിപ്പിയൻസ്‌", "ഫിലിപ്പിൻസ്"]),
    ("colossians", &["കൊളോസിയൻസ്", "കൊലോസിയൻസ്", "കൊളൊസ്സിയൻസ്"]),
    ("thessalonians", &["തെസലോനിയൻസ്", "തെസ്സലോനിയൻസ്", "തെസ്സലൊനിയൻസ്", "തെസലോണിയൻസ്"]),
    ("timothy", &["തിമോത്തി", "ടിമോത്തി", "തിമൊത്തി"]),
    ("titus", &["ടൈറ്റസ്"]),
    ("philemon", &["ഫിലെമോൻ", "ഫിലേമൻ"]),
    ("hebrews", &["ഹീബ്രൂസ്", "ഹീബ്രൂ"]),
    ("james", &["ജെയിംസ്", "ജെയിംസ്‌", "ജേംസ്", "തേംസ്", "ജയിംസ്", "ജെയ്ംസ്", "ജെയിംസിൻ്റെ"]),
    ("peter", &["പീറ്റർ"]),
    ("jude", &["ജൂഡ്"]),
    ("revelation", &["റെവലേഷൻ", "റവലേഷൻ", "റെവലേഷൻസ്", "റിവലേഷൻ", "റെവെലേഷൻ"]),
];

/// More ways those names are written. Only as written: a word that merely
/// sounds like one of them is not taken for it, so that a cut-off name such as
/// "കൊലോസ്" still means one book only.
const ENGLISH_SPELLINGS: &[(&str, &[&str])] = &[
    ("genesis", &["ജെനെസിസ്"]),
    ("leviticus", &["ലെവിറ്റികസ്", "ലെവിറ്റിക്കസ്സ്", "ലെവിറ്റക്കസ്"]),
    ("numbers", &["നംബേഴ്സ്", "നമ്പേർസ്"]),
    ("deuteronomy", &["ഡ്യൂട്ടെറോണമി", "ഡ്യൂറ്റെറോണമി", "ഡ്യൂട്ടറോനമി"]),
    ("judges", &["ജഡ്ജെസ്", "ജഡ്ജസ്സ്"]),
    ("ruth", &["റൂത്"]),
    ("samuel", &["സാമ്യുവൽ", "സാമ്യുവേൽ"]),
    ("kings", &["കിങ്ങ്സ്"]),
    ("nehemiah", &["നെഹെമിയാ", "നെഹമിയാ", "നിഹമയ"]),
    ("chronicles", &["ക്രോണിക്കൾസ്", "ക്രോനിക്കിൾസ്", "ക്രോണിക്കൽസ്", "ക്രോണിക്ക്ൾസ്", "ക്രോണിയൽസ്", "കൊളോണിയൽസ്", "കോളോണിയൽസ്", "കൊളോണിക്കൽസ്", "കൊറോണിക്കൽസ്"]),
    ("proverbs", &["പ്രോവേർബ്സ്", "പ്രോവെർബ്‌സ്"]),
    ("ecclesiastes", &["എക്ലീസിയാസ്റ്റീസ്", "എക്ലിസിയാസ്റ്റസ്", "എക്ലീസിയാസ്റ്റ്സ്"]),
    ("jeremiah", &["ജെറിമിയ", "ജെറമയ"]),
    ("lamentations", &["ലമെന്റേഷൻസ്", "ലാമന്റേഷൻസ്"]),
    ("job", &["ജോബ്"]),
    ("nahum", &["നഹും", "നാഹും", "നേഹും"]),
    ("amos", &["എയ്മോസ്", "ഏമോസ്"]),
    ("ezekiel", &["ഇസക്കിയേൽ", "എസക്കിയൽ", "ഇസക്കിയൽ"]),
    ("hosea", &["ഹോസെയ"]),
    ("joel", &["ജോയേൽ"]),
    ("obadiah", &["ഒബാദിയ", "ഒബഡയ", "ഒബാഡിയ"]),
    ("jonah", &["ജോനാഹ്"]),
    ("micah", &["മൈക്കാഹ്"]),
    ("zephaniah", &["സെഫാനിയ", "സെഫനയ"]),
    ("haggai", &["ഹാഗായ്"]),
    ("zechariah", &["സെഖറിയ", "സക്കറയ"]),
    ("malachi", &["മലക്കായ്"]),
    ("acts", &["ആക്റ്റ്സ്", "ആക്ട്‌സ്"]),
    ("galatians", &["ഗലാഷ്യൻസ്", "ഗലേഷൻസ്", "ഗലാത്തിയൻസ്"]),
    ("ephesians", &["എഫിഷ്യൻസ്", "എഫേഷൻസ്", "എഫീഷൻസ്"]),
    ("philippians", &["ഫിലിപ്യൻസ്", "ഫിലിപ്പ്യൻസ്"]),
    ("colossians", &["കൊളോഷ്യൻസ്", "കൊലോഷ്യൻസ്", "കൊളോഷൻസ്"]),
    ("thessalonians", &["തെസ്സലോണിയൻസ്", "തെസലോനിക്കൻസ്"]),
    ("timothy", &["റ്റിമോത്തി", "ടിമത്തി", "തിമത്തി"]),
    ("titus", &["റ്റൈറ്റസ്", "ടൈറ്റസ്സ്"]),
    ("philemon", &["ഫിലമോൻ", "ഫൈലീമൻ", "ഫിലീമോൻ"]),
    ("revelation", &["റെവലേഷന്"]),
];

/// English number and reference words in Malayalam letters.
const ENGLISH_WORDS: &[(&str, &[&str])] = &[
    ("one", &["വൺ", "വൻ"]), ("two", &["ടു", "ടൂ"]), ("three", &["ത്രീ", "ത്രി"]), ("four", &["ഫോർ", "ഫൊർ", "ഫോറ്"]),
    ("five", &["ഫൈവ്", "ഫൈവ", "ഫയിവ്", "ഫയ്വ്"]), ("six", &["സിക്സ്", "സിക്സ", "സിക്സ്സ്"]), ("seven", &["സെവൻ", "സെവെൻ", "സെവ്വൻ"]),
    ("eight", &["എയ്റ്റ്", "എയ്ട്ട്", "എയിറ്റ്", "എട്ട്‌", "എയ്റ്", "ഏയ്റ്റ്", "എയ്ട്", "ഏയ്ട്ട്", "എയ്റ്റ"]), ("nine", &["നൈൻ", "നയൻ", "നയിൻ"]),
    ("ten", &["ടെൻ"]), ("eleven", &["ഇലവൻ", "ഇലെവൻ", "ഇലവെൻ", "ലെവൻ"]), ("twelve", &["ട്വൽവ്", "ട്വെൽവ്", "ട്വൽ", "ട്വെൽ", "ട്വൽവ"]),
    ("thirteen", &["തെർട്ടീൻ", "തേർട്ടീൻ", "തർട്ടീൻ", "തേർറ്റീൻ", "തേട്ടീൻ", "തേർടീൻ"]), ("fourteen", &["ഫോർട്ടീൻ", "ഫോർറ്റീൻ", "ഫോർടീൻ"]),
    ("fifteen", &["ഫിഫ്റ്റീൻ", "ഫിഫ്ടീൻ", "ഫിഫ്ട്ടീൻ"]), ("sixteen", &["സിക്സ്റ്റീൻ", "സിക്സ്ടീൻ", "സിക്സ്ട്ടീൻ"]), ("seventeen", &["സെവന്റീൻ", "സെവൻടീൻ", "സെവൻഡീൻ"]),
    ("eighteen", &["എയ്റ്റീൻ", "എയിറ്റീൻ", "എയ്ടീൻ", "എയ്ട്ടീൻ", "ഏയ്റ്റീൻ"]), ("nineteen", &["നൈന്റീൻ", "നയന്റീൻ", "നയൻടീൻ", "നൈൻടീൻ"]),
    ("twenty", &["ട്വന്റി", "ട്വെന്റി", "ട്വൻഡി", "ട്വെൻഡി", "ട്വൻടി", "ട്വെൻടി", "ട്വന്റീ", "റ്റ്വന്റി"]), ("thirty", &["തെർട്ടി", "തേർട്ടി", "തർട്ടി", "തേർഡി", "തേർറ്റി", "തേട്ടി", "തേർടി"]),
    ("forty", &["ഫോർട്ടി", "ഫോർഡി", "ഫോർറ്റി", "ഫോർടി"]), ("fifty", &["ഫിഫ്റ്റി", "ഫിഫ്ടി", "ഫിഫ്ട്ടി"]), ("sixty", &["സിക്സ്റ്റി", "സിക്സ്ടി", "സിക്സ്ട്ടി"]),
    ("seventy", &["സെവന്റി", "സെവൻഡി", "സെവൻടി"]), ("eighty", &["എയ്റ്റി", "എയിറ്റി", "എയ്ടി", "എയ്ട്ടി", "ഏയ്റ്റി"]), ("ninety", &["നൈന്റി", "നയന്റി", "നയൻഡി", "നൈൻഡി", "നയൻടി", "നൈൻടി"]),
    ("hundred", &["ഹൺഡ്രഡ്", "ഹണ്ട്രഡ്", "ഹൻഡ്രഡ്", "ഹണ്ഡ്രഡ്", "ഹൺഡ്രെഡ്"]),
    ("first", &["ഫസ്റ്റ്"]), ("second", &["സെക്കൻഡ്", "സെക്കന്റ്"]), ("third", &["തേർഡ്", "തേഡ്"]),
    ("verse", &["വേഴ്സ്", "വെർസ്", "വേർസ്", "വേഴ്‌സ്", "വാസ്", "വെഴ്സ്", "വേഴ്സ", "വേർസ"]), ("verses", &["വേഴ്സസ്", "വെർസസ്", "വേർസസ്"]),
    ("to", &["ടു"]), ("and", &["ആൻഡ്", "ആന്റ്"]), ("of", &["ഓഫ്"]), ("the", &["ദ"]),
    ("song", &["സോങ്", "സോംഗ്"]), ("songs", &["സോങ്സ്", "സോംഗ്സ്", "സോങ്ങ്സ്"]), ("solomon", &["സോളമൻ", "സോളമന്റെ"]),
];

fn english_word(word: &str) -> Option<&'static str> {
    static M: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    let m = M.get_or_init(|| {
        let mut m = HashMap::new();
        for (en, forms) in ENGLISH_WORDS {
            for f in *forms {
                // "ടു" is "two" unless it sits between numbers; see to_english.
                m.entry(norm(f)).or_insert(*en);
            }
        }
        m
    });
    // The engines also write "nt" as "ൻറ്റ" ("ട്വൻറ്റി", "നയൻറ്റീൻ").
    m.get(word).or_else(|| m.get(&word.replace("ന്റ്റ", "ന്റ"))).copied()
}

/// An English number in one word ("ട്വന്റിസെവൻ", 27) or with a Malayalam
/// ending ("ഫൈവിൽ", in five; "ത്രീയുടെ", of three).
fn english_number(w: &str) -> Option<Vec<(String, Tok)>> {
    const TENS: &[&str] = &["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    const ONES: &[&str] = &["one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];
    const CASES: &[&str] =
        &["ില്", "ിലെ", "ിന്റെ", "ന്റെ", "യില്", "യിലെ", "യുടെ", "വില്", "വിലെ", "വിന്റെ", "്ലെ", "ലെ"];
    let word = |en: &str, w: &str| (w.to_string(), Tok::Word(en.to_string()));
    let number = |w: &str| {
        english_word(w).filter(|en| crate::numbers::parse(&[(*en).to_string()], 0).is_some_and(|n| !n.ordinal))
    };
    let joined = |w: &str| {
        w.char_indices().skip(3).find_map(|(at, _)| {
            let tens = english_word(&w[..at]).filter(|en| TENS.contains(en))?;
            let ones = english_word(&w[at..]).filter(|en| ONES.contains(en))?;
            Some(vec![word(tens, &w[..at]), word(ones, &w[at..])])
        })
    };
    joined(w).or_else(|| {
        CASES.iter().filter_map(|c| w.strip_suffix(c)).find_map(|head| {
            // "വൻ" (one) is also "big".
            if head.chars().count() < 3 && head != "ടു" {
                return None;
            }
            [head.to_string(), format!("{head}{VIRAMA}")]
                .iter()
                .find_map(|h| number(h).map(|en| vec![word(en, h)]).or_else(|| joined(h)))
        })
    })
    .or_else(|| {
        // "ഫിഫ്റ്റീൻത്ത്" (fifteenth)
        let head = w.strip_suffix("ത്ത്").or_else(|| w.strip_suffix("ത്"))?;
        [head.to_string(), format!("{head}{VIRAMA}")].iter().find_map(|h| {
            let th = match number(h)? {
                "five" => "fifth".to_string(),
                "eight" => "eighth".to_string(),
                "nine" => "ninth".to_string(),
                "twelve" => "twelfth".to_string(),
                en => en.strip_suffix('y').map_or_else(|| format!("{en}th"), |ten| format!("{ten}ieth")),
            };
            crate::numbers::parse(&[th.clone()], 0).filter(|n| n.ordinal).map(|_| vec![word(&th, w)])
        })
    })
}

/// The words of `text` and what each is, chapter and verse words also as the
/// quick engine garbles them.
fn plain_words(text: &str) -> (Vec<String>, Vec<Tok>) {
    let (mut words, mut toks): (Vec<String>, Vec<Tok>) = split(text).iter().flat_map(|w| classify(w)).unzip();
    misheard_markers(&mut words, &mut toks);
    // "രണ്ടായിരത്തി ഇരുപത്തി ഏഴിൽ" (in 2027): a year, no chapter or verse.
    let mut year = false;
    for (w, t) in words.iter().zip(&mut toks) {
        if w.ends_with("ായിരത്തി") {
            year = true;
        } else if year && (matches!(t, Tok::Num(_)) || compound_prefix(w, t).is_some()) {
            *t = Tok::Other;
        } else {
            // "… ഏഴിൽ വചനത്തിൽ" (in 2027, in the word).
            if year && matches!(t, Tok::Marker(_)) {
                *t = Tok::Other;
            }
            year = false;
        }
    }
    range_end_alone(&words, &mut toks);
    verses_just(&mut toks);
    (words, toks)
}

/// "ഈ വാക്യങ്ങൾ ഒന്ന് എഴുതി വെച്ചാൽ മതി" (just write these verses down): a bare
/// "ഒന്ന്" after "verses" and before an ordinary word is "just", not verse 1.
/// "വാക്യങ്ങൾ ഒന്ന് മുതൽ ആറ് വരെ" (verses 1 to 6) still counts. Real sermon
/// (2026-12-30): Deuteronomy 28:1 shown after 28:2 had been named.
fn verses_just(toks: &mut [Tok]) {
    for i in 1..toks.len().saturating_sub(1) {
        let one = matches!(&toks[i], Tok::Num(n) if n.value == 1 && !n.ordinal);
        if one && toks[i - 1] == Tok::Marker("verses") && toks[i + 1] == Tok::Other {
            toks[i] = Tok::Other;
        }
    }
}

/// "പത്താമത്തെ വാക്യം വരെയുള്ള വാക്യങ്ങൾ" (the verses up to the tenth) with no
/// "മുതൽ" (from) is where a passage ends, not the verse to show now. Real
/// sermon (Job 1, 2026-12-30): "verses 1 to 5" was said, then "ഈ അഞ്ച്
/// വരെയുള്ള വാക്യങ്ങൾ" (these verses up to 5), and verse 5 was shown while
/// verse 1 was being read.
fn range_end_alone(words: &[String], toks: &mut [Tok]) {
    if toks.iter().any(|t| matches!(t, Tok::Word(w) if w == "to")) {
        return;
    }
    for i in 1..toks.len() {
        if !words[i].starts_with("വരെ") {
            continue;
        }
        let mut j = i;
        if matches!(toks[j - 1], Tok::Marker(m) if m.starts_with("verse")) {
            j -= 1;
        }
        while j > 0 && (matches!(toks[j - 1], Tok::Num(_)) || compound_prefix(&words[j - 1], &toks[j - 1]).is_some()) {
            toks[j - 1] = Tok::Other;
            j -= 1;
        }
    }
}

/// [`plain_words`], with the words that mean something else after a chapter,
/// and English numbers.
fn read_words(text: &str) -> (Vec<String>, Vec<Tok>) {
    let (mut words, mut toks) = plain_words(text);
    // "അഞ്ചാം തിരുവചനം" is verse 5 only after a chapter: "രണ്ട് തിരുവചനം" is
    // two passages of scripture.
    for i in 0..toks.len() {
        let after_chapter = i >= 2
            && matches!(&toks[i - 1], Tok::Num(n) if n.ordinal)
            && matches!(toks[i - 2], Tok::Num(_) | Tok::Marker("chapter"));
        if words[i].starts_with("തിരുവചന") && !after_chapter {
            toks[i] = Tok::Other;
        }
    }
    english_numbers(&mut words, &mut toks);
    (words, toks)
}

/// "Read" as it is asked of someone: "വായിച്ചാട്ടെ", "വായിക്കാം".
fn asks_to_read(word: Option<&String>) -> bool {
    word.is_some_and(|w| ["വായിച്ച", "വായിക്ക", "വാചാട്ട"].iter().any(|v| w.starts_with(v)))
}

/// "അധ്യായം" and "വാക്യം" as the quick engine writes them after an ordinal
/// or "next" (live sermon 2026-12-30: "പതിനാലാം മധ്യം ഒന്നാമത്തെ വാക്കിന്ന്
/// വായിച്ചാൽ" for Numbers 14:1, which was then shown 41 s late).
fn misheard_markers(words: &mut Vec<String>, toks: &mut Vec<Tok>) {
    /// What may follow "മധ്യ" when "അധ്യായം" was said: not "മധ്യസ്ഥൻ" (mediator).
    const CHAPTER_ENDS: &[&str] = &["", "ം", "േ", "േം", "മ"];
    const CHAPTER_STARTS: &[&str] = &["മധ്യായ", "മധ്യാധി", "മധ്യാണ", "മധ്യയാ", "ധ്യായ", "അധ്യായ", "അധ്യയ", "അധ്യാപക", "അത്യായു"];
    /// The verse word run into "ഒന്ന്" (please); nothing else sounds like it.
    const VERSE_PLEASE: &[&str] = &["വാക്കിയ", "വാക്കിന്ന", "വാക്കൊന്ന", "വാക്കിക്ക", "വാക്കിങ്ങ", "വാക്യൊ", "ബാക്കിയൊ"];
    /// Also words of their own ("word", "the rest"): only where a verse is
    /// asked for.
    const VERSE_MAYBE: &[&str] = &["വാക്ക്", "വാക്കു", "വാക്കി", "ബാക്കി", "വാക്", "വാക്കുന്ന", "വാക്കുന്നു", "ബാക്കിയുണ്ട്"];
    let is_next = |t: &Tok| *t == Tok::Word("next".into());
    let mut i = 1;
    while i < toks.len() {
        // "അടുത്ത ഒരു വാക്യം" (the next verse).
        let one = i >= 2 && is_next(&toks[i - 2]) && words[i - 1] == "ഒരു";
        let ordinal = matches!(&toks[i - 1], Tok::Num(n) if n.ordinal);
        if !(one || ordinal || is_next(&toks[i - 1])) {
            i += 1;
            continue;
        }
        let w = words[i].as_str();
        let after_chapter = toks[i.saturating_sub(3)..i].contains(&Tok::Marker("chapter"));
        let middle = w.replace("ദ്ധ്യ", "ധ്യ");
        let chapter = ordinal
            && !after_chapter
            && toks[i] == Tok::Other
            && (middle.strip_prefix("മധ്യ").is_some_and(|rest| CHAPTER_ENDS.contains(&rest))
                || CHAPTER_STARTS.iter().any(|c| middle.starts_with(c)));
        let asked = asks_to_read(words.get(i + 1)) || asks_to_read(words.get(i + 2));
        let verse = VERSE_PLEASE.iter().any(|v| w.starts_with(v)) || (VERSE_MAYBE.contains(&w) && (after_chapter || asked));
        if chapter {
            words[i] = "അധ്യായം".into();
            toks[i] = Tok::Marker("chapter");
        } else if verse && matches!(toks[i], Tok::Other | Tok::Marker("verse")) {
            words[i] = "വാക്യം".into();
            toks[i] = Tok::Marker("verse");
        } else if ordinal && asks_to_read(words.get(i)) && words[i - 1].ends_with("മത്തെ") {
            // "പതിനേഴാമത്തെ വായിച്ചാട്ടെ": the verse word not heard at all.
            words.insert(i, "വാക്യം".into());
            toks.insert(i, Tok::Marker("verse"));
        }
        if one && matches!(&toks[i], Tok::Marker(m) if m.starts_with("verse")) {
            toks.remove(i - 1);
            words.remove(i - 1);
            continue;
        }
        i += 1;
    }
}

/// English numbers right after a book name that only one reading fits:
/// "സാംസ് വൺ തേർട്ടി സെവൻ" is Psalm 137 (Psalm 1 has six verses), "വൺ നോട്ട്
/// ത്രീ" 103, and "എക്സോഡസ് ട്വന്റി ടു ഫോർ" is Exodus 22:4, not "20 to 4".
fn numbers_after_book(words: &mut Vec<String>, toks: &mut Vec<Tok>) {
    const ZERO: &[&str] = &["ഓ", "ഒ", "നോട്ട്", "സീറോ", "സിറോ"];
    const TENS: &[&str] = &["twenty", "thirty", "forty", "fifty", "sixty"];
    let word = |t: Option<&Tok>, w: &str| matches!(t, Some(Tok::Word(x)) if x == w);
    let run = |toks: &[Tok], at: usize| -> Vec<String> {
        toks.iter()
            .skip(at)
            .take(3)
            .map_while(|t| match t {
                Tok::Word(w) if !w.is_empty() && !w.starts_with(|c: char| c.is_ascii_digit()) => Some(w.clone()),
                _ => None,
            })
            .collect()
    };
    // "one nineteen", "one oh five": its value and length.
    let over_100 = |words: &[String], toks: &[Tok], at: usize| {
        if !word(toks.get(at), "one") {
            return None;
        }
        let zero = words.get(at + 1).is_some_and(|w| ZERO.iter().any(|z| norm(z) == *w));
        let n = crate::numbers::parse(&run(toks, at + 1 + usize::from(zero)), 0).filter(|n| !n.ordinal)?;
        (if zero { n.value < 10 } else { (10..=76).contains(&n.value) })
            .then_some((100 + n.value, 1 + usize::from(zero) + n.len))
    };
    let set = |words: &mut Vec<String>, toks: &mut Vec<Tok>, at: usize, value: u32, len: usize| {
        toks[at] = Tok::Num(MlNum { value, ordinal: false, and: false, of: false, english: true });
        toks.drain(at + 1..at + len);
        words.drain(at + 1..at + len);
    };
    let mut i = 0;
    while i < toks.len() {
        if !is_book_name(&toks[i]) {
            i += 1;
            continue;
        }
        let psalms = word(toks.get(i), "psalms");
        i += 1;
        let mut at = i;
        while matches!(toks.get(at), Some(Tok::Marker("chapter"))) {
            at += 1;
        }
        if psalms {
            let Some((chapter, len)) = over_100(words, toks, at).filter(|(c, _)| *c <= 150) else { continue };
            set(words, toks, at, chapter, len);
            at += 1;
            while matches!(toks.get(at), Some(Tok::Marker(_))) {
                at += 1;
            }
            // Only Psalm 119 has more than a hundred verses.
            if let Some((verse, len)) = over_100(words, toks, at).filter(|_| chapter == 119) {
                set(words, toks, at, verse, len);
            }
        } else if matches!(toks.get(at), Some(Tok::Word(w)) if TENS.contains(&w.as_str())) && word(toks.get(at + 1), "two") {
            let verse = matches!(toks.get(at + 2), Some(Tok::Num(_))) || crate::numbers::parse(&run(toks, at + 2), 0).is_some();
            if let Some(n) = crate::numbers::parse(&run(toks, at), 0).filter(|_| verse) {
                set(words, toks, at, n.value, n.len);
            }
        }
    }
}

/// English numbers beside a chapter or verse word are numbers like any
/// other: "ചാപ്റ്റർ ത്രീ വേഴ്സ് സിക്സ്റ്റീൻ". Elsewhere they stay words.
fn english_numbers(words: &mut Vec<String>, toks: &mut Vec<Tok>) {
    numbers_after_book(words, toks);
    let marker = |t: Option<&Tok>| matches!(t, Some(Tok::Marker(_)));
    // The number that begins at a place: its value, length and kind.
    let number = |toks: &[Tok], at: usize| {
        let run: Vec<String> = toks[at..]
            .iter()
            .take(5)
            .map_while(|t| match t {
                Tok::Word(w) if !w.is_empty() && !w.starts_with(|c: char| c.is_ascii_digit()) => Some(w.clone()),
                _ => None,
            })
            .collect();
        crate::numbers::parse(&run, 0)
    };
    // "ട്വന്റി വസ് ഫോർട്ടീൻ" (twenty verse fourteen). "Verses" is also heard
    // as "words": "ജെറമിയ ചാപ്റ്റർ സെവൻറ്റീൻ വേർഡ്സ് സെവൻ ആൻഡ് എയ്റ്റ്" (real
    // sermon 2026-12-30, Jeremiah 17:7-8 missed).
    const VERSE: &[&str] = &[
        "വസ്", "ബസ്", "വേസ്", "വെസ്", "വേസ്റ്റ്", "വേഷ്", "വേർഡ്സ്", "വേഡ്സ്", "വെർഡ്സ്", "വേർഡ്", "വേഡ്",
    ];
    for i in 1..toks.len() {
        if toks[i] != Tok::Other || !VERSE.iter().any(|v| norm(v) == words[i]) || number(toks, i + 1).is_none() {
            continue;
        }
        let start = (i.saturating_sub(3)..i).find(|&k| number(toks, k).is_some_and(|n| k + n.len == i && !n.ordinal));
        if start.is_some() || toks[i - 1] == Tok::Marker("chapter") || matches!(&toks[i - 1], Tok::Num(_)) {
            toks[i] = Tok::Word("verse".into());
        }
    }
    // Without a book and the word "chapter", the number before "verse" is the
    // chapter all the same.
    let mut i = 1;
    while i < toks.len() {
        let start = (i.saturating_sub(3)..i).find(|&k| number(toks, k).is_some_and(|n| k + n.len == i && !n.ordinal));
        if let Some(start) = start.filter(|&k| {
            toks[i] == Tok::Word("verse".into())
                && number(toks, i + 1).is_some()
                && !toks[..k].iter().any(|t| is_book_name(t) || matches!(t, Tok::Marker(_) | Tok::Num(_)))
                && toks[..k].last().is_none_or(|t| *t == Tok::Other || matches!(t, Tok::Word(w) if w.is_empty()))
        }) {
            toks.insert(start, Tok::Marker("chapter"));
            words.insert(start, "ചാപ്റ്റർ".into());
            i += 1;
        }
        i += 1;
    }
    for i in 1..toks.len() {
        // "വേർസ്"; "വാസ്" is "verse" after a chapter and "was" elsewhere.
        if toks[i] == Tok::Word("verse".into())
            && number(toks, i + 1).is_some()
            && (words[i] != "വാസ്" || toks[i.saturating_sub(4)..i].contains(&Tok::Marker("chapter")))
        {
            toks[i] = Tok::Marker("verse");
        }
    }
    let mut i = 0;
    while i < toks.len() {
        let after_number = i > 0 && matches!(&toks[i - 1], Tok::Num(_));
        let Some(n) = number(toks, i) else {
            i += 1;
            continue;
        };
        let next = i + n.len;
        // "ഫോർ ടു സെവൻ" (4 to 7).
        let to = toks[i] == Tok::Word("two".into()) && after_number && number(toks, next).is_some();
        let after_english = i > 0 && matches!(&toks[i - 1], Tok::Num(p) if p.english);
        if !to && (marker(i.checked_sub(1).and_then(|p| toks.get(p))) || marker(toks.get(next)) || after_english) {
            toks[i] = Tok::Num(MlNum { value: n.value, ordinal: n.ordinal, and: false, of: false, english: true });
            toks.drain(i + 1..next);
            words.drain(i + 1..next);
        }
        i += 1;
    }
}

/// Case endings and particles that can follow a name or number stem
/// (written in normalized spelling: chillu = consonant + virama).
const ENDINGS: &[&str] = &[
    "", "്", "ു", "ം", "ും", "ില്", "ിലെ", "ിന്", "ിന്റെ", "്റെ", "ുടെ", "ക്ക്", "്ക്ക്", "ക്കു",
    "്ക്കു", "ക്കുള്ള", "്ക്കുള്ള", "ത്തില്", "ത്തിലെ", "ത്തിന്റെ", "ത്തിലും", "യില്", "യിലെ",
    "യുടെ", "യും", "ങ്ങള്", "ങ്ങളില്", "ങ്ങളിലെ", "ങ്ങളുടെ", "ങ്ങളും", "ില്നിന്ന്",
    "ത്തില്നിന്ന്", "യില്നിന്ന്",
    // "വചനത്തിന്നു" (to the word) is not "വചനം" and "ഒന്ന്" (verse 1).
    "ത്തിന്നു", "ത്തിന്ന്",
    // The same for a name: "യാക്കോബിന്നും" (and to Jacob) is not "James 1".
    "ിന്നു", "ിന്നും",
    // "മൂന്നാം അദ്ധ്യായത്തിലേക്ക് വരാം" (let us come to chapter 3)
    "ത്തിലേക്ക്", "ത്തിലേക്കു", "ത്തിലേയ്ക്ക്", "ങ്ങളിലേക്ക്", "ങ്ങളിലേക്കു", "ത്തില്നിന്നും", "ത്തില്നിന്നു",
];

/// Every Malayalam spelling of every book name, as written in the Bible.
pub fn book_spellings() -> impl Iterator<Item = &'static str> {
    BOOKS.iter().flat_map(|(_, forms)| forms.iter().copied())
}

fn book_table() -> &'static Vec<(String, &'static str)> {
    static T: OnceLock<Vec<(String, &'static str)>> = OnceLock::new();
    T.get_or_init(|| {
        let mut v: Vec<(String, &'static str)> = BOOKS
            .iter()
            .chain(ENGLISH_BOOKS)
            .flat_map(|(en, forms)| forms.iter().map(move |f| (stem(f), *en)))
            // Very short stems ("സാ" from "സാം") would match too much.
            .filter(|(st, _)| st.chars().count() >= 3)
            .collect();
        // Longest stem first, so "ലേവ്യപുസ്തക" wins over "ലേവ്യ".
        v.sort_by(|a, b| b.0.chars().count().cmp(&a.0.chars().count()));
        v
    })
}

/// How the Indic-Transcribe engine often writes some names. Matched
/// only exactly as written, never used for guessing.
const HEARD_AS: &[(&str, &[&str])] = &[
    ("micah", &["മിഹാ", "മിഹ", "മീഹാ", "മിഖ", "മീഖ", "മിക", "മീക", "മീക്ക", "മിഥ", "മീഥാ"]),
    ("romans", &["റോമ", "റോവർ", "റോബർ"]),
    ("galatians", &["ദലാത്യർ", "ദെലാത്യർ", "ദലാതിർ", "ദെലാത്തിർ", "ദലാത്തിർ", "ഡെലാത്യർ", "ലലാത്യ"]),
    // The IndicConformer engines.
    ("john", &["ജോഹന്നാൻ", "ജോഹന്നൻ", "ജോഹനാൻ", "യോഹനാൻ"]),
    ("philippians", &["ഫിലിപ്പീവ്", "ഫിലിപ്പീയർ"]),
    ("hebrews", &["എവിടായാൽ", "എവിടായ"]),
    ("jeremiah", &["ഇരങ്ങിയാവ്", "ഇരഞ്ഞാവ്", "ഇരമിയാവ്", "എരമിയാവ്", "എരമ്യാവ്", "ഇരമിയാറ്", "ഇരഞ്ഞാർ"]),
    ("isaiah", &["ഏഷ്യ", "ഏഷ്യാ", "ഏഷ്യാവ്"]),
    ("proverbs", &["സന്ദർശവാക്യങ്ങൾ", "സന്ദർശവാക്യങ്ങള്"]),
    // The quick engine in the live tests.
    ("isaiah", &["യഷായ", "ഇഷായ"]),
    ("job", &["ഇയോവ്"]),
    // Live test 2026-12-23.
    ("isaiah", &["ഹെസ്സിയാവ്", "ഹെസിയാവ്", "എസ്സിയാവ്", "എസിയാവ്"]),
    ("hosea", &["ഹോഷയ", "ഹോഷേയ", "ഹോഷിയ", "ഹോശയ", "ഹോശിയ", "ഹോസേയ", "ഹോസയ"]),
    ("revelation", &["പിളിപ്പാട്", "ഫിളിപ്പാട്", "ഫളിപ്പാട്"]),
    // Live test 2026-12-23 at night.
    ("isaiah", &["ഐസിയായ", "വൈസ്യായ", "ഇഷപ", "ഇഷ്യാവ്", "ഇഷ്യാവ", "ഇഷ്യ"]),
    ("psalms", &["രാമകീർത്തനം"]),
    // Live test 2026-12-29.
    ("joel", &["യോവൽ"]),
    // Live test 2026-11-10.
    ("titus", &["ടീത്തോസ്", "ടീത്തൊസ്"]),
];

/// Names the engines write as separate letters or pieces (live test
/// 2026-12-23): "എസ് എ കെ എൽ പ്രവചനം" (S-A-K-L) for Ezekiel. Read as a book
/// only before a number or a word like "prophecy" (see [`join_spelled`]).
const SPELLED: &[(&str, &[&str])] = &[
    ("യെഹെസ്കേൽ", &["എസ് എ കെ എൽ", "എസ് കെ എൽ", "എസ് കെ ഏൽ", "എസ് എ കെയിൽ", "എസ് എ കെൽ", "എസ് കെൽ"]),
    ("യെശയ്യാവ്", &["എസ് സി ആ", "എസ് സി യാ", "എസ് സിയാ", "എസ് സിയാവ്", "എസ് യാവ്"]),
];
/// The same, only right before "പ്രവചനം" (prophecy): too close to everyday
/// words otherwise.
const SPELLED_PROPHECY: &[(&str, &[&str])] = &[("യെശയ്യാവ്", &["യെസ് യാ", "ഏശ", "ഏശാ"])];
/// The same, only before "പുസ്തകം" (book) and a number, or a number and
/// "അധ്യായം": "അവർ തന്നെ" is also "they themselves" and "ഒരു പത്ത്" "about
/// ten" (live sermons 2026-12-29).
const SPELLED_BOOK: &[(&str, &[&str])] = &[("ആവർത്തനം", &["അവർ തന്നെ"]), ("ഉല്പത്തി", &["ഒരു പത്ത്"])];
/// "Day": how the quick engine often hears "പുസ്തകം" after a book's name.
const DAY: &str = "ദിവസം";

/// "പ്രവചനം" (prophecy), said after a prophet's name: "യെശയ്യാ പ്രവചനം".
fn is_prophecy(word: &str) -> bool {
    norm(word).strip_prefix("പ്രവചന").is_some_and(|rest| ENDINGS.contains(&rest))
}

/// A word like "book", "letter" or "gospel" that follows a book's name.
fn is_title(word: &str) -> bool {
    matches!(match_word(&norm(word)), Some(Tok::Word(w)) if matches!(w.as_str(), "book" | "letter" | "gospel"))
}

/// Puts the words around a title in the plain order: "എറേമിയാ എന്ന പുസ്തകം"
/// (the book called Jeremiah) loses "എന്ന", and "കൊരിന്ത്യർക്ക്
/// രണ്ടാമെഴുതിയ ലേഖനം" (the second written letter) loses "എഴുതിയ".
fn plain_titles(words: Vec<String>) -> Vec<String> {
    let book_number = |w: &str| match_number(&norm(w)).is_some_and(|n| n.ordinal && (1..=3).contains(&n.value));
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    for w in words {
        if is_title(&w) {
            // "തെസ്സലോനിക്യർക്കെഴുതിയ ഒന്നാം ലേഖനം" heard as "തെസലോനിക്കർ കഴിഞ്ഞ
            // ഒന്നാം ലേഖനം" (real sermon 2026-12-30: 1 Thessalonians 5:23 missed).
            let n = out.len();
            if n >= 3 && book_number(&out[n - 1]) && norm(&out[n - 2]) == norm("കഴിഞ്ഞ") {
                out.remove(n - 2);
            }
            if out.len() >= 2 && matches!(norm(&out[out.len() - 1]).as_str(), "എന്ന" | "എന്നു" | "എന്ന്" | "എന്നുള്ള") {
                out.pop();
            } else if out.len() >= 2
                && matches!(norm(&out[out.len() - 1]).as_str(), "എഴുതിയ" | "എഴുതിയിരിക്കുന്ന" | "എഴുതപ്പെട്ട")
                && book_number(&out[out.len() - 2])
            {
                out.pop();
            } else if let Some(head) = out.last().and_then(|l| norm(l).strip_suffix("െഴുതിയ").map(String::from)) {
                // "രണ്ടാമെഴുതിയ", "രണ്ടാമതെഴുതിയ"
                let number = match head.strip_suffix('മ') {
                    Some(h) => format!("{h}ം"),
                    None => format!("{head}{VIRAMA}"),
                };
                if book_number(&number) {
                    out.pop();
                    out.push(number);
                }
            }
        }
        out.push(w);
    }
    out
}

/// Puts a book name written in pieces back together, and parts a name from
/// the "പ്രവചനം" run into it ("സിയാപ്രവചനം").
fn join_spelled(words: Vec<String>) -> Vec<String> {
    let mut parted: Vec<String> = Vec::with_capacity(words.len());
    for w in words {
        match w.find("പ്രവചന") {
            Some(at) if at > 0 && is_prophecy(&w[at..]) => {
                parted.push(w[..at].to_string());
                parted.push(w[at..].to_string());
            }
            _ => parted.push(w),
        }
    }
    let spelled = |at: usize, table: &[(&'static str, &[&str])]| {
        table.iter().find_map(|(name, forms)| {
            forms.iter().find_map(|f| {
                let pieces: Vec<&str> = f.split(' ').collect();
                let end = at + pieces.len();
                let same = end <= parted.len() && pieces.iter().zip(&parted[at..end]).all(|(a, b)| norm(a) == norm(b));
                same.then_some((*name, end))
            })
        })
    };
    let mut out = Vec::with_capacity(parted.len());
    let mut i = 0;
    while i < parted.len() {
        let hit = spelled(i, SPELLED)
            .filter(|(_, end)| {
                parted.get(*end).is_some_and(|w| {
                    is_prophecy(w)
                        || classify(w).iter().any(|(_, t)| match t {
                            Tok::Num(_) => true,
                            Tok::Word(w) => w == "book",
                            _ => false,
                        })
                        || compound_prefix(w, &Tok::Other).is_some()
                })
            })
            .or_else(|| {
                spelled(i, SPELLED_PROPHECY).filter(|(_, end)| parted.get(*end).is_some_and(|w| is_prophecy(w)))
            })
            .or_else(|| {
                spelled(i, SPELLED_BOOK).filter(|(_, end)| {
                    let titled = parted.get(*end).is_some_and(|w| is_title(w));
                    let at = end + usize::from(titled || parted.get(*end).is_some_and(|w| norm(w) == DAY));
                    let number = parted.get(at).is_some_and(|w| {
                        match_number(&norm(w)).is_some() || compound_prefix(w, &Tok::Other).is_some()
                    });
                    let chapter = || {
                        parted.iter().skip(at + 1).take(2).any(|w| match_word(&norm(w)) == Some(Tok::Marker("chapter")))
                    };
                    number && (titled || chapter())
                })
            });
        if let Some((name, end)) = hit {
            out.push(name.to_string());
            i = end;
        } else {
            out.push(parted[i].clone());
            i += 1;
        }
    }
    out
}

fn match_book(word: &str) -> Option<&'static str> {
    // Short English names match only as written: "സാം" (Psalm).
    static AS_WRITTEN: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    let as_written = AS_WRITTEN.get_or_init(|| {
        let mut m = HashMap::new();
        for (en, forms) in ENGLISH_BOOKS.iter().chain(ENGLISH_SPELLINGS).chain(HEARD_AS) {
            for f in *forms {
                m.entry(norm(f)).or_insert(*en);
            }
        }
        m
    });
    if let Some(en) = as_written.get(word) {
        return Some(en);
    }
    book_table().iter().find_map(|(s, en)| {
        let rest = word.strip_prefix(s.as_str())?;
        ENDINGS.contains(&rest).then_some(*en)
    })
}

// ---------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------

/// Stems of 1-19 (normalized, without the final virama / "ു").
const SMALL: &[(u32, &[&str])] = &[
    (1, &["ഒന്ന"]), (2, &["രണ്ട"]), (3, &["മൂന്ന"]), (4, &["നാല"]), (5, &["അഞ്ച"]),
    (6, &["ആറ"]), (7, &["ഏഴ"]), (8, &["എട്ട"]), (9, &["ഒമ്പത", "ഒന്പത"]),
    (10, &["പത്ത"]), (11, &["പതിനൊന്ന"]), (12, &["പന്ത്രണ്ട"]), (13, &["പതിമൂന്ന"]),
    (14, &["പതിനാല"]), (15, &["പതിനഞ്ച"]), (16, &["പതിനാറ"]), (17, &["പതിനേഴ"]),
    (18, &["പതിനെട്ട"]), (19, &["പത്തൊമ്പത", "പത്തൊന്പത"]),
];

/// Tens: (value, stem of the round number, prefixes used in compounds).
const TENS: &[(u32, &[&str], &[&str])] = &[
    (20, &["ഇരുപത"], &["ഇരുപത്ത"]),
    (30, &["മുപ്പത"], &["മുപ്പത്ത"]),
    (40, &["നാല്പത", "നാല്പ്പത"], &["നാല്പത്ത", "നാല്പ്പത്ത"]),
    (50, &["അമ്പത", "അന്പത"], &["അമ്പത്ത", "അന്പത്ത"]),
    (60, &["അറുപത"], &["അറുപത്ത"]),
    (70, &["എഴുപത"], &["എഴുപത്ത"]),
    (80, &["എണ്പത"], &["എണ്പത്ത"]),
    (90, &["തൊണ്ണൂറ"], &["തൊണ്ണൂറ്റ"]),
];

/// Vowel letter -> the sign it becomes after a consonant.
fn vowel_sign(c: char) -> Option<&'static str> {
    Some(match c {
        'അ' => "",
        'ആ' => "\u{0D3E}",
        'ഇ' => "\u{0D3F}",
        'ഈ' => "\u{0D40}",
        'ഉ' => "\u{0D41}",
        'എ' => "\u{0D46}",
        'ഏ' => "\u{0D47}",
        'ഒ' => "\u{0D4A}",
        'ഓ' => "\u{0D4B}",
        _ => return None,
    })
}

/// Join a compound prefix ("ഇരുപത്ത") and a number stem ("ഒന്ന"), in
/// every way it is written: ഇരുപത്തൊന്ന, ഇരുപത്തിയൊന്ന, ഇരുപത്തിഒന്ന,
/// ഇരുപത്തിമൂന്ന, and with a doubled consonant (നൂറ്റിപ്പത്ത).
fn join(prefix: &str, s: &str) -> Vec<String> {
    let first = s.chars().next().unwrap();
    let rest: String = s.chars().skip(1).collect();
    // "ഇരുപത്തിമൂന്ന്", and with "ു": "അമ്പത്തുമൂന്ന്".
    let mut v = vec![format!("{prefix}\u{0D3F}{s}"), format!("{prefix}\u{0D41}{s}")];
    if let Some(sign) = vowel_sign(first) {
        v.push(format!("{prefix}{sign}{rest}"));
        v.push(format!("{prefix}\u{0D3F}യ{sign}{rest}"));
        // The vowel swallowed by a speech engine: "ഇരുപത്തിട്ട്" (28).
        if !rest.is_empty() {
            v.push(format!("{prefix}\u{0D3F}{rest}"));
        }
    } else if matches!(first, 'ക' | 'ച' | 'ട' | 'ത' | 'പ') && !rest.starts_with(VIRAMA) {
        v.push(format!("{prefix}\u{0D3F}{first}{VIRAMA}{s}"));
    }
    v
}

fn number_stems() -> &'static HashMap<String, u32> {
    static M: OnceLock<HashMap<String, u32>> = OnceLock::new();
    M.get_or_init(|| {
        let mut m: HashMap<String, u32> = HashMap::new();
        for (n, stems) in SMALL {
            for s in *stems {
                m.insert(s.to_string(), *n);
            }
        }
        for (t, round, prefixes) in TENS {
            for s in *round {
                m.insert(s.to_string(), *t);
            }
            for p in *prefixes {
                for (u, stems) in SMALL.iter().take(9) {
                    for s in *stems {
                        for j in join(p, s) {
                            m.insert(j, t + u);
                        }
                    }
                }
            }
        }
        m.insert("നൂറ".into(), 100);
        let below_100: Vec<(String, u32)> =
            m.iter().filter(|(_, v)| **v < 100).map(|(k, v)| (k.clone(), *v)).collect();
        for (s, n) in below_100 {
            if n + 100 > 176 {
                continue;
            }
            for j in join("നൂറ്റ", &s) {
                m.insert(j, 100 + n);
            }
        }
        m
    })
}

const CARDINAL_ENDINGS: &[&str] = &[
    "", "്", "ു", "ും", "ില്", "ിലെ", "ിന്റെ", "ന്റെ", "ിലും", "ിലാണ്", "ില്നിന്ന്",
    // "-ിന്റെ" cut off at a pause or a restart: "ഒന്നിൻ ഒന്നിന്റെ അഞ്ച്".
    "ിൻ", "ിന്",
];
const ORDINAL_ENDINGS: &[&str] = &[
    "ാം", "ാമ", "ാ", "ാവ്", "ം", "ാമത്തെ", "ാമത്തേ", "ാമത്", "ാമതു", "ാമത്തില്", "ാമത്തിലെ", "ാമതായി", "ാമത്തേത്",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MlNum {
    value: u32,
    ordinal: bool,
    /// Ends in "-ഉം" ("and"): "എട്ടും ഒമ്പതും" = 8 and 9.
    and: bool,
    /// Ends in "-ിന്റെ" ("of"): "അഞ്ചിന്റെ ഒന്ന്" is 5:1.
    of: bool,
    /// Said in English, so complete: "ട്വന്റി അഞ്ചാം" is 20 and 5, not 25.
    english: bool,
}

fn match_number(word: &str) -> Option<MlNum> {
    // "16", "16-ാം", "16ാം", "3ൽ"
    let digits: String = word.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        let rest = word[digits.len()..].trim_start_matches('-');
        if !rest.is_empty() && !rest.chars().all(is_ml) {
            return None;
        }
        let value = digits.parse().ok()?;
        let ordinal = rest.starts_with('\u{0D3E}') || rest.starts_with('ആ');
        return Some(MlNum { value, ordinal, and: rest.ends_with("ും"), of: rest.ends_with("ന്റെ"), english: false });
    }
    let stems = number_stems();
    for (endings, ordinal) in [(ORDINAL_ENDINGS, true), (CARDINAL_ENDINGS, false)] {
        for e in endings {
            if let Some(s) = word.strip_suffix(e) {
                if let Some(&value) = stems.get(s) {
                    return Some(MlNum { value, ordinal, and: *e == "ും", of: e.ends_with("ന്റെ"), english: false });
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Other words
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(MlNum),
    /// A Malayalam chapter/verse word; it follows its number.
    Marker(&'static str),
    /// Words that become English as they are ("john", "to", "gospel"...).
    Word(String),
    /// A Malayalam word with no meaning for references.
    Other,
}

fn match_word(word: &str) -> Option<Tok> {
    const CHAPTER: &[&str] =
        &["അദ്ധ്യായ", "അധ്യായ", "അദ്ധ്യയ", "അദ്യായ", "അത്യായ", "അദ്ദ്യായ", "അധ്യയ", "ചാപ്റ്റര", "ചാപ്ടര", "ചാപ്റ്റെര", "ചാപ്റ്ററ", "ചാപ്പ്റ്റര", "ചാപ്റ്റ", "ചാപ്ട"];
    const VERSE: &[&str] = &["വാക്യ", "വചന", "വേഴ്സ", "വെഴ്സ", "തിരുവചന"];
    let stem_end = |stems: &[&str]| {
        stems.iter().any(|s| word.strip_prefix(s).is_some_and(|r| ENDINGS.contains(&r)))
    };
    if stem_end(CHAPTER) {
        return Some(Tok::Marker("chapter"));
    }
    if stem_end(VERSE) {
        let plural = word.contains("ങ്ങള്");
        return Some(Tok::Marker(if plural { "verses" } else { "verse" }));
    }
    if is_prophecy(word) {
        return Some(Tok::Word("letter".into()));
    }
    let w = match word {
        "മുതല്" | "തൊട്ട്" => "to",
        "വരെ" | "വരെയുള്ള" | "വരെയും" | "എഴുതിയ" | "എഴുതിയിരിക്കുന്ന" | "എഴുതപ്പെട്ട" => "",
        "അടുത്ത" => "next",
        "അതേ" | "അതെ" | "ഇതേ" | "ഇതെ" => "same",
        "സുവിശേഷം" | "സുവിശേഷത്തില്" | "സുവിശേഷത്തിലെ" => "gospel",
        "ലേഖനം" | "ലേഖനത്തില്" | "ലേഖനത്തിലെ" => "letter",
        "പുസ്തകം" | "പുസ്തകത്തില്" | "പുസ്തകത്തിലെ" => "book",
        "പ്രവാചകന്" | "പ്രവാചകന്റെ" => "",
        // "യാക്കോബ് അപ്പോസ്തലൻ എഴുതിയ ലേഖനം" (the letter the apostle James
        // wrote; real sermon, 2026-12-30: James 1:19-27 lost). Only one
        // apostle: "അപ്പോസ്തല പ്രവൃത്തികൾ" (Acts) keeps its words.
        "അപ്പോസ്തലന്" | "അപ്പോസ്തല്" | "അപ്പൊസ്തലന്" | "അപ്പൊസ്തല്" | "അപ്പോസ്തോലന്" | "അപ്പോസ്തോല്" | "അപ്പസ്തലന്"
        | "അപ്പോസ്തലനായ" | "അപ്പൊസ്തലനായ" | "അപ്പോസ്തലന്റെ" | "അപ്പൊസ്തലന്റെ" | "അപ്പോസ്തലിന്റെ" => "",
        _ => return None,
    };
    Some(Tok::Word(w.to_string()))
}

fn classify(word: &str) -> Vec<(String, Tok)> {
    static SEEN: Memo<Vec<(String, Tok)>> = Memo::new();
    SEEN.get(word, "", || classify_word(word))
}

fn classify_word(word: &str) -> Vec<(String, Tok)> {
    if !word.chars().any(is_ml) {
        return vec![(word.to_string(), Tok::Word(word.to_string()))];
    }
    let w = norm(word);
    if let Some(n) = match_number(&w) {
        return vec![(w, Tok::Num(n))];
    }
    if let Some(t) = match_word(&w) {
        return vec![(w, t)];
    }
    if let Some(en) = match_book(&w) {
        return vec![(w, Tok::Word(en.to_string()))];
    }
    if let Some(en) = english_word(&w) {
        return vec![(w, Tok::Word(en.to_string()))];
    }
    if let Some(parts) = english_number(&w) {
        return parts;
    }
    // "കൊരിന്തർക്കെഴുതിയ" = കൊരിന്തർക്ക് എഴുതിയ (written to).
    if let Some(head) = w.strip_suffix("െഴുതിയ").filter(|h| h.chars().count() >= 4) {
        let mut parts = classify(&format!("{head}{VIRAMA}"));
        parts.push(("എഴുതിയ".into(), Tok::Word(String::new())));
        return parts;
    }
    // "ഗലാത്യലേഖനം" = ഗലാത്യ ലേഖനം (the letter to the Galatians), written as
    // one word (real sermon, 2026-12-30: Galatians 1:16 lost).
    for end in ["ലേഖനം", "ലേഖനത്തില്", "ലേഖനത്തിലെ"] {
        if let Some(head) = w.strip_suffix(end).filter(|h| h.chars().count() >= 3) {
            if let Some(en) = match_book(head) {
                return vec![(head.to_string(), Tok::Word(en.to_string())), (end.to_string(), Tok::Word("letter".into()))];
            }
        }
    }
    // A book name or chapter word run into its number: "റോമരെട്ടാം" =
    // റോമർ എട്ടാം, "അദ്ധ്യായമെട്ടാം" = അദ്ധ്യായം എട്ടാം.
    if let Some(parts) = split_merged(&w, false) {
        return parts;
    }
    // "പതിമൂന്നാമധ്യായ" = പതിമൂന്നാം അധ്യായം (chapter 13).
    if let Some(at) = ["മധ്യ", "മദ്ധ്യ"].iter().find_map(|m| w.find(m)).filter(|&at| at > 0) {
        if let Some(n) = match_number(&format!("{}ം", &w[..at])).filter(|n| n.ordinal) {
            return vec![(format!("{}ം", &w[..at]), Tok::Num(n)), ("അധ്യായം".into(), Tok::Marker("chapter"))];
        }
    }
    // Two numbers run together: "രണ്ടൊന്ന്" = രണ്ട് ഒന്ന് (2 1).
    if let Some(parts) = split_numbers(&w) {
        return parts;
    }
    // Misheard vowels in a number: "വന്നാം" (ഒന്നാം), "നൂറ്റിയേഞ്ചാം"
    // (നൂറ്റിയഞ്ചാം). Only when the word is no number as heard.
    for alt in [w.replacen("വന്നാ", "ഒന്നാ", 1), w.replace("യേ", "യ")] {
        if alt != w {
            // "വന്നു" (came) stays a word: only the ordinal "വന്നാം".
            if let Some(n) = match_number(&alt).filter(|n| n.ordinal || !w.starts_with("വന്ന")) {
                return vec![(alt, Tok::Num(n))];
            }
        }
    }
    vec![(w, Tok::Other)]
}

fn split_numbers(w: &str) -> Option<Vec<(String, Tok)>> {
    let chars: Vec<char> = w.chars().collect();
    for k in 2..chars.len() {
        let Some(iv) = independent_vowel(chars[k]) else { continue };
        let head: String = chars[..k].iter().collect();
        let rest: String = std::iter::once(iv).chain(chars[k + 1..].iter().copied()).collect();
        let (Some(&a), Some(b)) = (number_stems().get(head.as_str()), match_number(&rest)) else { continue };
        // "ഇരുപത്തൊന്ന്" is 21, already a single number; only plain pairs.
        if a % 10 == 0 && a >= 10 {
            continue;
        }
        let first = MlNum { value: a, ordinal: false, and: false, of: false, english: false };
        return Some(vec![(head, Tok::Num(first)), (rest, Tok::Num(b))]);
    }
    None
}

/// The ways a number can be written when it is run into the word before
/// it: its first vowel turned into a sign ("റോമരെട്ടാം"), swallowed by the
/// vowel before it ("യശ്യാമ്പത്തി" = യെശയ്യാ അമ്പത്തി), or after a glide
/// ("അദ്ധ്യായമെട്ടാം", "അധ്യായവട്ടാം").
fn number_spellings(rest: &str, lost_vowel: bool) -> Vec<String> {
    let mut chars = rest.chars();
    let Some(first) = chars.next() else { return vec![] };
    let after = chars.as_str();
    let mut v = vec![rest.to_string()];
    if let Some(iv) = independent_vowel(first) {
        v.push(format!("{iv}{after}"));
        return v;
    }
    if !is_ml(first) || ('അ'..='ഔ').contains(&first) {
        return v;
    }
    v.push(format!("അ{rest}"));
    // The number's first vowel lost: "റോമട്ടാം" = റോമ(ർ) എട്ടാം.
    if lost_vowel {
        for iv in ['എ', 'ഇ', 'ഒ'] {
            v.push(format!("{iv}{rest}"));
        }
    }
    if matches!(first, 'വ' | 'യ' | 'മ') {
        let mut c2 = after.chars();
        match c2.next().and_then(independent_vowel) {
            Some(iv) => v.push(format!("{iv}{}", c2.as_str())),
            None if !after.starts_with(VIRAMA) => {
                for iv in ['എ', 'ഇ', 'ഒ', 'ആ', 'ഏ'] {
                    v.push(format!("{iv}{after}"));
                }
            }
            None => {}
        }
    }
    v
}

/// A number, or a tens word that joins the next number ("അമ്പത്തി").
fn number_part(rest: &str, lost_vowel: bool) -> Option<(String, Tok)> {
    for s in number_spellings(rest, lost_vowel) {
        if let Some(n) = match_number(&s) {
            return Some((s, Tok::Num(n)));
        }
        if compound_prefix(&s, &Tok::Other).is_some() {
            return Some((s, Tok::Other));
        }
    }
    None
}

/// Split a word that is a book name (or chapter/verse word) run into the
/// number after it. With `fuzzy`, the name may be misheard.
fn split_merged(w: &str, fuzzy: bool) -> Option<Vec<(String, Tok)>> {
    static SEEN: Memo<Option<Vec<(String, Tok)>>> = Memo::new();
    SEEN.get(w, if fuzzy { "f" } else { "" }, || split_merged_word(w, fuzzy))
}

fn split_merged_word(w: &str, fuzzy: bool) -> Option<Vec<(String, Tok)>> {
    let chars: Vec<char> = w.chars().collect();
    // Longest name first.
    for k in (2..chars.len()).rev() {
        let head: String = chars[..k].iter().collect();
        let rest: String = chars[k..].iter().collect();
        // Never cut between a letter and its vowel sign or virama.
        if matches!(chars[k], '\u{0D3E}'..='\u{0D4D}' | 'ം' | 'ഃ')
            && !matches!(chars[k], '\u{0D3E}' | '\u{0D3F}' | '\u{0D40}' | '\u{0D41}' | '\u{0D46}' | '\u{0D47}' | '\u{0D4A}' | '\u{0D4B}')
        {
            continue;
        }
        // The name's last letter may be lost in the join: "റോമട്ടാം" is
        // റോമർ (റോമര്) എട്ടാം.
        let exact = [head.clone(), format!("{head}{VIRAMA}"), format!("{head}ം")]
            .into_iter()
            .chain(["ര", "ന", "ല", "ള", "ണ"].iter().map(|c| format!("{head}{c}{VIRAMA}")))
            .find_map(|h| {
                if let Some(t @ Tok::Marker(_)) = match_word(&h) {
                    return Some(t);
                }
                if let Some(en) = match_book(&h) {
                    return Some(Tok::Word(en.to_string()));
                }
                None
            });
        // A lost first vowel ("റോമട്ടാം") only after a name we know.
        if let Some(t) = exact {
            if let Some(num) = number_part(&rest, true) {
                // "വാക്യങ്ങളൊന്ന് പറഞ്ഞോട്ടെ" (let me say a few verses): "ഒന്ന്"
                // run into "verses" is "just", never verse 1 (real sermon,
                // 2026-12-30: Deuteronomy 18:1 and 2 Corinthians 6:1 shown).
                let just = t == Tok::Marker("verses") && matches!(num.1, Tok::Num(n) if n.value == 1 && !n.ordinal);
                if just {
                    return Some(vec![(head, t), (num.0, Tok::Other)]);
                }
                return Some(vec![(head, t), num]);
            }
        } else if fuzzy {
            let guess = |num: &(String, Tok)| {
                let chapter = match num.1 {
                    Tok::Num(n) => Some(n.value),
                    _ => None,
                };
                fuzzy_book(&head).filter(|en| has_chapter(en, chapter))
            };
            if let Some((num, en)) = number_part(&rest, false).and_then(|n| guess(&n).map(|en| (n, en))) {
                return Some(vec![(head, Tok::Word(en.to_string())), num]);
            }
        }
    }
    None
}

fn independent_vowel(sign: char) -> Option<char> {
    Some(match sign {
        '\u{0D3E}' => 'ആ',
        '\u{0D3F}' => 'ഇ',
        '\u{0D40}' => 'ഈ',
        '\u{0D41}' => 'ഉ',
        '\u{0D46}' => 'എ',
        '\u{0D47}' => 'ഏ',
        '\u{0D4A}' => 'ഒ',
        '\u{0D4B}' => 'ഓ',
        _ => return None,
    })
}

/// The sound outline of a word, for matching misheard names: vowels
/// dropped, similar consonants merged (ത/ഥ/ദ/ധ, ശ/ഷ/സ...), doubled
/// consonants written once. "യോഹന്നാൻ" and "യോഹൻാൻ" both give "യഹന".
fn skeleton(word: &str) -> Vec<char> {
    skel(word, false)
}

/// Like [`skeleton`], but keeping പ/ഫ apart from ബ/ഭ/വ: "ഫിലിപ്പ" is
/// then the start of ഫിലിപ്പിയർ, not വിലാപം.
fn fine_skeleton(word: &str) -> Vec<char> {
    skel(word, true)
}

fn skel(word: &str, fine: bool) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for (i, c) in norm(word).chars().enumerate() {
        let k = match c {
            'ബ' | 'ഭ' | 'വ' if fine => 'വ',
            'ക' | 'ഖ' | 'ഗ' | 'ഘ' => 'ക',
            'ച' | 'ഛ' | 'ജ' | 'ഝ' => 'ച',
            'ട' | 'ഠ' | 'ഡ' | 'ഢ' => 'ട',
            'ത' | 'ഥ' | 'ദ' | 'ധ' => 'ത',
            // ബ/വ are often confused ("ബാക്യം" for വാക്യം).
            'പ' | 'ഫ' | 'ബ' | 'ഭ' | 'വ' => 'പ',
            'ം' => 'മ',
            'ശ' | 'ഷ' | 'സ' => 'സ',
            'ള' | 'ഴ' | 'ല' => 'ല',
            'ണ' | 'ന' => 'ന',
            'റ' | 'ര' => 'ര',
            'ങ' | 'ഞ' | 'മ' | 'യ' | 'ഹ' => c,
            // A vowel letter only counts at the start of a word.
            'അ'..='ഔ' if i == 0 => 'അ',
            _ => continue,
        };
        if out.last() != Some(&k) {
            out.push(k);
        }
    }
    out
}

fn char_distance(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + usize::from(ca != cb)));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// The book a misheard word most likely is, when one book is clearly
/// closest by sound. Only called where a chapter/verse pattern follows.
fn fuzzy_book(word: &str) -> Option<&'static str> {
    fuzzy_book_in(word, false)
}

/// Whether a book (by its English alias; a family name means any of its
/// books) has this many chapters. A guessed name is dropped when the
/// chapter after it cannot be in it ("ഇരതിയ ആറ്" is not Obadiah 6).
fn has_chapter(en: &str, chapter: Option<u32>) -> bool {
    let Some(c) = chapter else { return true };
    let mut known = false;
    for b in crate::books::BOOKS.iter() {
        let name = b.name.to_ascii_lowercase();
        if name == en || name.ends_with(&format!(" {en}")) || name.starts_with(&format!("{en} ")) {
            known = true;
            if c <= u32::from(b.chapters) {
                return true;
            }
        }
    }
    !known
}

/// With `numbered`, the word follows "ഒന്നാം/രണ്ടാം/മൂന്നാം", so only the
/// numbered books (1 John, 2 Timothy...) are candidates, and a short name
/// may be one sound off: "ഒന്നാം രോഹനാൻ" = 1 John.
fn fuzzy_book_in(word: &str, numbered: bool) -> Option<&'static str> {
    static SEEN: Memo<Option<&'static str>> = Memo::new();
    SEEN.get(word, if numbered { "n" } else { "" }, || fuzzy_book_word(word, numbered))
}

fn fuzzy_book_word(word: &str, numbered: bool) -> Option<&'static str> {
    // The word as heard, and without any case ending it may carry.
    let w = norm(word);
    // Everyday words that sound like a book: "ലക്ഷം" (a hundred thousand)
    // was read as Luke (live test 2026-12-23, "Luke 8:24" shown).
    if ["ലക്ഷം", "ലക്ഷ്യം", "ലക്ഷണം"].iter().any(|x| norm(x) == w) {
        return None;
    }
    if is_everyday(&w) {
        return None;
    }
    // A number word ("ഇരുപത്തി") is never a book.
    if match_number(&w).is_some() || compound_prefix(&w, &Tok::Other).is_some() {
        return None;
    }
    let mut heard: Vec<Vec<char>> = ENDINGS
        .iter()
        .filter(|e| !e.is_empty())
        .filter_map(|e| w.strip_suffix(e))
        .map(skeleton)
        .collect();
    heard.push(skeleton(&w));
    if heard.iter().all(|h| h.len() < 3) {
        return None;
    }
    let sk = heard.last().unwrap().clone();
    let letters: Vec<char> = w.chars().collect();
    // The start of exactly one book's name, sound for sound: "ഫിലിപ്പ",
    // "കൊലോസ്", "പത്രോ".
    let fine = fine_skeleton(&w);
    if fine.len() >= 3 {
        // English names in Malayalam letters count too: "പ്രോവർ" could be
        // പ്രോവർബ്സ് (Proverbs) as well as പ്രവർത്തികൾ (Acts).
        let mut hits = BOOKS
            .iter()
            .chain(ENGLISH_BOOKS)
            .filter(|(en, _)| !numbered || is_family(en))
            .filter(|(_, forms)| {
                // More than half of the name: "പ്രോവർ" is not enough for
                // അപ്പൊസ്തലപ്രവൃത്തികൾ.
                forms.iter().any(|f| {
                    let full = fine_skeleton(&stem(f));
                    full.starts_with(&fine) && fine.len() * 2 > full.len()
                })
            });
        let first = hits.next();
        if let Some((en, _)) = first {
            if hits.all(|(other, _)| other == en) {
                return Some(en);
            }
        }
    }
    // The end of exactly one book's name, its start cut off by the
    // speech detector: "കീർത്തനങ്ങൾ" (സങ്കീർത്തനങ്ങൾ).
    if fine.len() >= 4 {
        let mut hits = BOOKS
            .iter()
            .filter(|(en, _)| !numbered || is_family(en))
            .filter(|(_, forms)| forms.iter().any(|f| fine_skeleton(&norm(f)).ends_with(&fine)));
        if let (Some((en, _)), None) = (hits.next(), hits.next()) {
            return Some(en);
        }
    }
    // Closest by sound; ties broken by spelling.
    let mut scored: Vec<((usize, usize), &'static str)> = BOOKS
        .iter()
        .filter(|(en, _)| !numbered || is_family(en))
        .map(|(en, forms)| {
            let d = forms
                .iter()
                .map(|f| {
                    let st = stem(f);
                    let fs = skeleton(&st);
                    let sd = heard.iter().map(|h| char_distance(h, &fs)).min().unwrap_or(usize::MAX);
                    let fd = char_distance(&letters, &st.chars().collect::<Vec<_>>());
                    (sd, fd)
                })
                .min()
                .unwrap_or((usize::MAX, usize::MAX));
            (d, *en)
        })
        .collect();
    scored.sort();
    let ((d, _), en) = scored[0];
    let allowed = match sk.len() {
        0..=3 => 0,
        4..=5 => 1,
        _ => 2,
    } + usize::from(numbered);
    // Few consonants in common can still be a very different word: with its
    // vowels, "ഫെബ്രുവരി" is far from "പുറപ്പാട്" (Exodus).
    // After "ഒന്നാം" only eight names are possible, so a rougher match will do.
    let limit = if numbered { 50 } else { 40 };
    let close = || sound_ranking(word, |b| b == en).is_some_and(|((unlike, ..), _)| unlike <= limit);
    (d <= allowed && scored[1].0 > scored[0].0 && close()).then_some(en)
}

/// Words that are a misheard name only in one place (live test 2026-12-25).
/// "ഓശോയുടെ പുസ്തകം പതിനഞ്ച്" is Joshua: Hosea, as close by sound, has 14
/// chapters. "ഫെബ്രുവരി അഞ്ചാം അദ്ധ്യായം" and "ഫെബ്രുവരി അഞ്ചിന്റെ ഒന്ന്"
/// are no dates, so they are Hebrews (എബ്രായർ).
fn book_from_place(words: &[String], toks: &[Tok], i: usize) -> Option<&'static str> {
    let is = |name: &str| words[i].strip_prefix(name).is_some_and(|rest| ENDINGS.contains(&rest));
    let mut at = i + 1;
    let mut book = false;
    while let Some(Tok::Word(w)) = toks.get(at) {
        match w.as_str() {
            "" | "letter" => {}
            "book" => book = true,
            _ => return None,
        }
        at += 1;
    }
    let Some(Tok::Num(n)) = toks.get(at) else { return None };
    let next = toks.get(at + 1);
    if is("ഓശോ") && book && has_chapter("joshua", Some(n.value)) && !has_chapter("hosea", Some(n.value)) {
        return Some("joshua");
    }
    let chapter = next == Some(&Tok::Marker("chapter")) || (n.of && matches!(next, Some(Tok::Num(_))));
    (is("ഫെബ്രുവരി") && chapter && has_chapter("hebrews", Some(n.value))).then_some("hebrews")
}

/// What a title word after a name says about the book: "പ്രവചനം" (prophecy)
/// only follows a prophet, "സുവിശേഷം" a gospel, "ലേഖനം" a letter. "പുസ്തകം"
/// (book) can follow any name, but says that the word is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Title {
    Prophet,
    Gospel,
    Letter,
    Book,
}

impl Title {
    fn of(word: &str, tok: &Tok) -> Option<Self> {
        match tok {
            Tok::Word(w) if w == "gospel" => Some(Self::Gospel),
            Tok::Word(w) if w == "book" => Some(Self::Book),
            Tok::Word(w) if w == "letter" => Some(if is_prophecy(word) { Self::Prophet } else { Self::Letter }),
            _ => None,
        }
    }

    fn allows(self, en: &str) -> bool {
        const PROPHETS: &[&str] = &[
            "isaiah", "jeremiah", "ezekiel", "daniel", "hosea", "joel", "amos", "obadiah", "jonah", "micah",
            "nahum", "habakkuk", "zephaniah", "haggai", "zechariah", "malachi",
        ];
        const GOSPELS: &[&str] = &["matthew", "mark", "luke", "john"];
        const LETTERS: &[&str] = &[
            "romans", "corinthians", "galatians", "ephesians", "philippians", "colossians", "thessalonians",
            "timothy", "titus", "philemon", "hebrews", "james", "peter", "john", "jude",
        ];
        match self {
            Self::Prophet => PROPHETS,
            Self::Gospel => GOSPELS,
            Self::Letter => LETTERS,
            Self::Book => return true,
        }
        .contains(&en)
    }

    const fn key(this: Option<Self>) -> &'static str {
        match this {
            None => "",
            Some(Self::Prophet) => "p",
            Some(Self::Gospel) => "g",
            Some(Self::Letter) => "l",
            Some(Self::Book) => "b",
        }
    }
}

/// Everyday words that sound like a book name, with or without an ending.
/// Never a misheard book.
const EVERYDAY: &[&str] = &[
    "യേശു", "യേശുവേ", "യേശുവും", "എന്ന്", "എന്നു", "എന്ന", "എന്നും", "എന്റെ", "എന്നെ", "എനിക്ക്", "എനിക്കു",
    "യഹോവ", "ഇത്", "ഇതു", "ഇതാ", "അത്", "ഏത്", "ഏതു", "അവൾ", "അവിടെ", "ഇവിടെ", "എവിടെ", "ഇന്ന്", "ഇന്നു",
    "അന്ന്", "അന്നു", "ആരും", "മോശെ", "മോശ", "മാസം", "മാത്രം", "മദ്ധ്യേ", "മധ്യേ", "മുഖം", "മീതെ", "മേഘം",
    "മരിക്കും", "മതി", "മേശ", "കാലത്ത്", "കാലത്തു", "കാലത്തും", "അക്കാലത്ത്", "അരുത്", "അരുതു", "അറുത്തു",
    "യുദ്ധം", "വഴിപാട്", "വഴിപാടു", "ലോകം", "ലോകത്തിൽ", "ലോകത്തിന്റെ", "ലേവി", "വെള്ളം", "വേല", "വീട്ടിൽ",
    "അമ്മയ്ക്ക്", "അമ്മെക്കു", "ശേഖരിച്ചു", "ചട്ടം", "ചട്ടങ്ങളും", "ഏശാവ്", "രോമം", "ചുട്ടു", "കൽദയർ", "കല്ദയരുടെ",
    "പ്രവർത്തിക്കുന്നു", "പ്രവർത്തിക്കും", "പുറപ്പെട്ടു", "പുറപ്പെട്ട", "പുറപ്പെടും", "ശക്തി", "ഓബേദ്", "കഴുത",
    "ഇരുവരും", "ബാധ", "നല്കി", "ആസാ", "വിഷയം", "സഭ", "മിക്ക", "ലക്ഷം", "ലക്ഷ്യം", "ലക്ഷണം", "യോശീയാവ്", "ഹിസ്കീയാവ്",
    "മതിൽ", "ശത്രു", "കഴുത്ത്", "അരാമ്യർ", "അരാമ്യ", "വെളിപ്പെട്ടു", "വെളിപ്പെടും", "മാർഗ്ഗം", "മാർഗം", "തന്നാൽ",
    "തന്നില്ല", "തന്നിൽ", "വരുത്തുന്ന", "വരുത്തുന്നു", "പ്രഭാതം", "ബലിപീഠം", "വിസ്താരം", "സംഘം", "അധിപതി", "കളം",
    "കാലം", "വിളവ്", "മറക്കും", "ശമ്പളം", "ശാഖ", "മദ്യം", "മഴ", "കഴിയാത്ത", "വിളിപ്പിച്ചു", "പ്രവൃത്തിക്കു", "തണൽ",
    "നമ്പർ", "ശേക്കെൽ", "നീക്കം", "നീക്കും", "മുഴക്കം", "ഒഴുക്ക്", "ഒഴുകും", "മാറ്റുകയും", "കുളം", "അമാസാ",
    // Months and days ("ഫെബ്രുവരി അഞ്ച്" was read as Exodus 5).
    "ജനുവരി", "ഫെബ്രുവരി", "മാർച്ച്", "ഏപ്രിൽ", "മെയ്", "മേയ്", "ജൂൺ", "ജൂലൈ", "ജൂലായ്", "ഓഗസ്റ്റ്", "ആഗസ്റ്റ്",
    "സെപ്റ്റംബർ", "സെപ്തംബർ", "ഒക്ടോബർ", "നവംബർ", "ഡിസംബർ", "ചിങ്ങം", "കന്നി", "തുലാം", "വൃശ്ചികം", "ധനു", "മകരം",
    "കുംഭം", "മീനം", "മേടം", "ഇടവം", "മിഥുനം", "കർക്കടകം", "ഞായറാഴ്ച", "തിങ്കളാഴ്ച", "ചൊവ്വാഴ്ച", "ബുധനാഴ്ച",
    "വ്യാഴാഴ്ച", "വെള്ളിയാഴ്ച", "ശനിയാഴ്ച",
    // Words of a sermon.
    "പ്രാർത്ഥന", "പ്രാർത്ഥിക്കണം", "പ്രാർത്ഥിക്കാം", "പ്രാർത്ഥിക്കുക", "പ്രാർത്ഥിക്കുന്നു", "പ്രാർത്ഥിക്കുന്ന", "പ്രാർത്ഥിക്കും",
    "പ്രാർത്ഥിച്ചു", "പ്രാർത്ഥിച്ച", "പ്രാർത്ഥിക്കുമ്പോൾ", "പ്രാർത്ഥിക്കുവാൻ", "പ്രാർത്ഥിക്കാൻ",
    "വേദപുസ്തകം", "പ്രസംഗം", "ക്രിസ്ത്യാനി", "ക്രിസ്ത്യാനികൾ", "സ്തോത്രം", "ആരാധന", "സാക്ഷ്യം", "പുത്രൻ", "അബ്രഹാം", "യോസേഫ്",
    "വായിക്കാം", "വായിക്കുന്നു", "വിളിപ്പിൻ", "ഞങ്ങൾ", "നിങ്ങൾ", "നമ്മൾ", "ആത്മാവ്",
    "ദിവസം", "വർഷം", "രാവിലെ", "കാര്യം", "സത്യം", "സംഭവം", "പറയാം",
    // Between Joshua and Hosea; see `book_from_place`.
    "ഓശോ",
];

fn is_everyday(w: &str) -> bool {
    static STEMS: OnceLock<Vec<String>> = OnceLock::new();
    STEMS
        // "ബ്രദർ മൂന്നാം അധ്യായം" (brother, chapter 3) is not Hebrews 3.
        .get_or_init(|| EVERYDAY.iter().chain(ADDRESSED).map(|x| stem(x)).collect())
        .iter()
        .filter_map(|s| w.strip_prefix(s.as_str()))
        // "യേശുവിന്റെ": a "വ" joins the ending to the word.
        .any(|rest| ENDINGS.contains(&rest) || ENDINGS.contains(&rest.trim_start_matches(['\u{0D41}', 'വ'])))
}

/// How sure a match by sound is: how unlike the two best books are, in
/// percent, and how many sounds the best one's name has.
fn sound_ranking(word: &str, allows: impl Fn(&str) -> bool) -> Option<((u32, u32, &'static str), u32)> {
    static NAMES: OnceLock<Vec<(Vec<char>, &'static str)>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        BOOKS
            .iter()
            .chain(ENGLISH_BOOKS)
            .flat_map(|(en, forms)| forms.iter().map(move |f| (ml_sound::sounds(&stem(f)), *en)))
            // "സാം" (Psalm) and the like are close to too many words.
            .filter(|(s, _)| ml_sound::size(s) >= 170)
            .collect()
    });
    let w = norm(word);
    let mut heard: Vec<Vec<char>> = vec![ml_sound::sounds(&w)];
    heard.extend(ENDINGS.iter().filter(|e| !e.is_empty()).filter_map(|e| w.strip_suffix(e)).map(ml_sound::sounds));
    let mut best: Option<(u32, u32, &'static str)> = None;
    let mut second = 100;
    for (name, en) in names.iter().filter(|(_, en)| allows(en)) {
        let unlike = heard.iter().map(|h| ml_sound::unlike(h, name)).min().unwrap_or(100);
        match best {
            Some((b, _, bid)) if unlike < b => {
                if bid != *en {
                    second = b;
                }
                best = Some((unlike, ml_sound::size(name), en));
            }
            Some((_, _, bid)) if bid != *en => second = second.min(unlike),
            None => best = Some((unlike, ml_sound::size(name), en)),
            Some(_) => {}
        }
    }
    best.map(|b| (b, second))
}

/// The book a word is by its sound, when one is close and no other is.
/// `title` is the word said after the name, if any.
fn sound_book(word: &str, title: Option<Title>, numbered: bool) -> Option<&'static str> {
    static SEEN: Memo<Option<&'static str>> = Memo::new();
    let kind = format!("{}{}", Title::key(title), if numbered { "n" } else { "" });
    SEEN.get(word, &kind, || {
        let w = norm(word);
        if match_number(&w).is_some() || compound_prefix(&w, &Tok::Other).is_some() {
            return None;
        }
        if is_everyday(&w) {
            return None;
        }
        let allows = |en: &str| (!numbered || is_family(en)) && title.is_none_or(|t| t.allows(en));
        // "Nahum" in English sounds more like Nehemiah in Malayalam.
        if w == norm("നേഹം") {
            return allows("nahum").then_some("nahum");
        }
        let ((unlike, size, en), second) = sound_ranking(word, allows)?;
        let limit = match (title, size) {
            (Some(_), _) => 30,
            (None, ..=250) => 12,
            (None, 251..=350) => 16,
            (None, _) => 22,
        };
        (unlike <= limit && second >= unlike + 8).then_some(en)
    })
}

/// A misheard chapter or verse word ("അത്യായം", "ബാക്കിയം"), judged by
/// sound. Only called right after a number.
fn fuzzy_marker(word: &str, verse_only: bool) -> Option<Tok> {
    static SEEN: Memo<Option<Tok>> = Memo::new();
    SEEN.get(word, if verse_only { "v" } else { "" }, || fuzzy_marker_word(word, verse_only))
}

/// Everyday words that sound like "വാക്യം" or "അദ്ധ്യായം" and often follow a
/// number: "നാലാം ഭാഗം" (the fourth part).
const NOT_MARKERS: &[&str] = &[
    "ഭാഗം", "ഭാഗ്യം", "വേഗം", "വാക്ക്", "വാക്കു", "വാക്കും", "വക്കും", "പാകം", "വെക്കയും", "ആദ്യം", "ആദായം", "ആദാം",
    "ഭാര്യ", "ഭാഷ", "പക്ഷം", "പക്ഷി", "അധികം", "അന്യായം", "അത്താഴം",
];

/// Whether a misheard chapter or verse word is close with its vowels too.
/// "പത്താം" (tenth) is how a verse is counted, so more is allowed after it
/// than after a plain "പത്ത്".
fn sounds_like_marker(word: &str, marker: &Tok, ordinal: bool) -> bool {
    // As the engines wrote them in live tests.
    const HEARD: &[&str] = &["ആക്യം", "മാക്കയം", "അഞ്ചയായ"];
    let w = norm(word);
    if HEARD.iter().any(|h| norm(h) == w) {
        return true;
    }
    if NOT_MARKERS.iter().any(|x| w.strip_prefix(&stem(x)).is_some_and(|rest| ENDINGS.contains(&rest))) {
        return false;
    }
    let names: &[&str] = if *marker == Tok::Marker("chapter") { &["അദ്ധ്യായം"] } else { &["വാക്യം", "വാക്യങ്ങൾ"] };
    let sounds = ml_sound::sounds(&w);
    let limit = if ordinal { 35 } else { 25 };
    names.iter().any(|n| ml_sound::unlike(&sounds, &ml_sound::sounds(&norm(n))) <= limit)
}

fn fuzzy_marker_word(word: &str, verse_only: bool) -> Option<Tok> {
    let w = norm(word);
    let mut heard: Vec<Vec<char>> = ENDINGS
        .iter()
        .filter(|e| !e.is_empty())
        .filter_map(|e| w.strip_suffix(e))
        .map(skeleton)
        .collect();
    heard.push(skeleton(&w));
    let near = |target: &str| {
        let t = skeleton(target);
        heard.iter().any(|h| h.len() >= 2 && char_distance(h, &t) <= 1)
    };
    // "അഞ്ചയായ": a chapter word keeps its start and its end.
    let chapterish = heard.iter().any(|h| {
        h.len() >= 3 && h[0] == 'അ' && h.last() == Some(&'യ') && char_distance(h, &skeleton("അദ്ധ്യായ")) <= 2
    });
    if !verse_only && (near("അദ്ധ്യായ") || chapterish) {
        return Some(Tok::Marker("chapter"));
    }
    if near("വാക്യ") {
        let plural = w.contains("ങ്ങള്");
        return Some(Tok::Marker(if plural { "verses" } else { "verse" }));
    }
    None
}

/// Split into words; punctuation other than ":", "-", "." stays with the
/// English normalizer, which treats it as a break.
fn split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        if c.is_whitespace() || matches!(c, ',' | ';' | '!' | '?' | '(' | ')' | '"' | '\u{0964}') {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if c == ':' {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            out.push(":".into());
            continue;
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    // "3:16" stays one token for the English grammar; a trailing "." ends a
    // sentence.
    plain_titles(join_spelled(
        out.into_iter()
            .map(|w| w.trim_end_matches('.').to_string())
            .filter(|w| !w.is_empty())
            .collect(),
    ))
}

/// The title word ("പ്രവചനം", "സുവിശേഷം", "ലേഖനം") at `from`, right after a
/// book name; "എഴുതിയ" (written) may come before it.
fn title_after(words: &[String], toks: &[Tok], mut from: usize) -> Option<Title> {
    while matches!(toks.get(from), Some(Tok::Word(w)) if w.is_empty()) {
        from += 1;
    }
    Title::of(words.get(from)?, toks.get(from)?)
}

/// Rewrite a Malayalam (or mixed) transcript in the English word order the
/// reference grammar reads.
pub fn to_english(text: &str) -> String {
    rewrite(text).0
}

fn is_reference_word(t: &Tok) -> bool {
    match t {
        Tok::Num(_) | Tok::Marker(_) => true,
        Tok::Word(w) => !w.is_empty() && !matches!(w.as_str(), "to" | "and" | "same" | "gospel" | "letter" | "book"),
        Tok::Other => false,
    }
}

/// Whether Malayalam text holds any part of a reference: a book name, a
/// number, or a chapter/verse word.
pub fn has_reference_words(text: &str) -> bool {
    let (words, toks): (Vec<String>, Vec<Tok>) = split(text).iter().flat_map(|w| classify(w)).unzip();
    toks.iter().any(is_reference_word) || last_misheard_book(&words, &toks).is_some()
}

/// The place of a misheard book name that ends the text ("ഇഷായ", "ഇഷ്യാവ്
/// പ്രവചനം"), where a pause may have cut off its chapter.
fn last_misheard_book(words: &[String], toks: &[Tok]) -> Option<usize> {
    let at = toks.iter().rposition(|t| !matches!(t, Tok::Word(w) if matches!(w.as_str(), "" | "gospel" | "letter" | "book")))?;
    (toks[at] == Tok::Other && sound_book(&words[at], title_after(words, toks, at + 1), false).is_some()).then_some(at)
}

/// Whether a word is a book's name, or the shared name of numbered books.
fn is_book_name(t: &Tok) -> bool {
    matches!(t, Tok::Word(w) if !w.is_empty() && (is_family(w) || crate::books::BOOKS.iter().any(|b| {
        let n = b.name.to_ascii_lowercase();
        n == *w || n.ends_with(&format!(" {w}")) || n.starts_with(&format!("{w} "))
    })))
}

/// The part of an utterance worth joining onto the next one when a pause
/// cut a reference short: from the last book name on ("…ഉൽപത്തി
/// സങ്കീർത്തനം" -> "സങ്കീർത്തനം"), or the whole text when it names no
/// book ("ഇരുപത്തിമൂന്ന്"). `None` when it holds no part of a reference.
pub fn carry_tail(text: &str) -> Option<String> {
    let words = split(text);
    let toks: Vec<Vec<Tok>> = words.iter().map(|w| classify(w).into_iter().map(|(_, t)| t).collect()).collect();
    // A leftover "വാക്യം" on its own starts nothing.
    let only_markers = toks.iter().flatten().filter(|t| is_reference_word(t)).all(|t| matches!(t, Tok::Marker(_)));
    let (flat, flat_toks): (Vec<String>, Vec<Tok>) = words.iter().flat_map(|w| classify(w)).unzip();
    if only_markers && last_misheard_book(&flat, &flat_toks).is_none() {
        return None;
    }
    let numbered_at = |i: usize| {
        i > 0
            && toks[i - 1].iter().any(|t| match t {
                Tok::Num(n) => n.value <= 3 && !n.and,
                Tok::Word(w) => matches!(w.as_str(), "one" | "two" | "three"),
                _ => false,
            })
    };
    // "<misheard> എഴുതിയ ഒന്നാം ലേഖനം", as in `rewrite`.
    let letter_at = |i: usize| {
        let mut rest = toks[i + 1..].iter().flatten().skip_while(|t| matches!(t, Tok::Word(w) if w.is_empty()));
        toks[i].contains(&Tok::Other)
            && matches!(rest.next(), Some(Tok::Num(n)) if n.ordinal && (1..=3).contains(&n.value))
            && rest.next() == Some(&Tok::Word("letter".into()))
            && fuzzy_book_in(&words[i], true).is_some_and(is_letter_family)
    };
    // A misheard name with its numbers, or at the end of the text.
    let sounds_at = |i: usize| {
        let mut j = i + 1;
        while toks.get(j).is_some_and(|t| t.iter().all(|t| matches!(t, Tok::Word(w) if matches!(w.as_str(), "" | "gospel" | "letter" | "book")))) {
            j += 1;
        }
        let title = toks.get(i + 1).and_then(|t| t.first()).and_then(|t| Title::of(&words[i + 1], t));
        toks[i].contains(&Tok::Other)
            && toks.get(j).is_none_or(|t| matches!(t.first(), Some(Tok::Num(_))))
            && sound_book(&words[i], title, false).is_some()
    };
    // A book, or a misheard name after "ഒന്ന്"/"രണ്ട്" that can only be a
    // numbered book ("ഒന്ന് തെസ്ലോനിക്കർ").
    let mut start = (0..toks.len())
        .rev()
        .find(|&i| toks[i].iter().any(is_book_name) || letter_at(i) || sounds_at(i) || (numbered_at(i) && toks[i].contains(&Tok::Other) && fuzzy_book_in(&words[i], true).is_some()))
        .unwrap_or(0);
    // "എഴുപത്തി രണ്ടാം സങ്കീർത്തനം": the psalm's number, also in pieces.
    if start > 0
        && toks[start].contains(&Tok::Word("psalms".into()))
        && matches!(toks[start - 1].last(), Some(Tok::Num(n)) if n.ordinal)
    {
        start -= 1;
        while start > 0 && toks[start - 1] == [Tok::Other] && compound_prefix(&words[start - 1], &Tok::Other).is_some() {
            start -= 1;
        }
    } else if numbered_at(start) {
        // Keep "ഒന്നാം" / "ഒന്ന്" / "വൺ" before "യോഹന്നാൻ".
        start -= 1;
    }
    let mut from = words.len().saturating_sub(8).max(start);
    // Not from the middle of a year: "രണ്ടായിരത്തി ഇരുപത്തി | ഏഴിൽ വചനത്തിൽ"
    // would be verse 7.
    if let Some(year) = words[..from].iter().rposition(|w| norm(w).ends_with("ായിരത്തി")) {
        let of_year = |i: usize| toks[i].iter().any(|t| matches!(t, Tok::Num(_) | Tok::Marker(_)) || compound_prefix(&words[i], t).is_some());
        let end = (year + 1..words.len()).find(|&i| !of_year(i)).unwrap_or(words.len());
        from = from.max(end);
    }
    Some(words[from..].join(" ")).filter(|t| !t.is_empty())
}

/// Whether the text only asks for the next verse ("അടുത്ത വാക്യം"): it goes
/// on from the verse on screen, whatever was said just before.
pub fn asks_for_next_verse(text: &str) -> bool {
    let (_, toks) = plain_words(text);
    let verse = |t: &Tok| matches!(t, Tok::Marker(m) if m.starts_with("verse"));
    // "ഒന്ന്" is "please" here.
    let please = |t: &Tok| matches!(t, Tok::Num(n) if n.value == 1 && !n.ordinal && !n.of);
    toks.windows(2).any(|w| w[0] == Tok::Word("next".into()) && verse(&w[1]))
        && !toks.windows(2).any(|w| match w {
            [Tok::Num(_), Tok::Marker(_)] => !please(&w[0]),
            [Tok::Marker(_), Tok::Num(_)] => !please(&w[1]),
            _ => false,
        })
}

/// Whether the text ends by naming a book that could not be made out:
/// "<unknown> പ്രവചനം", "<unknown> ലേഖനം", or "രാജാക്കന്മാരുടെ പുസ്തകം"
/// without saying which. A chapter after the pause belongs to that book, not
/// to the one before (live test 2026-12-23: Job 16:3 shown for Ezekiel).
/// Whether the text stops on a book's name, with no number after it: the
/// chapter comes in the next phrase. Real sermon (Thru the Bible, Genesis 1):
/// "… പുറപ്പാട് 20-ന്റെ ആദ്യത്തെ ആറ് വാക്യങ്ങൾ ആവർത്തന" | "പുസ്തകം നാലാം
/// അധ്യായം 15 മുതൽ 19 വരെ" was shown as Exodus 4:15, not Deuteronomy 4:15.
pub fn ends_with_book(text: &str) -> bool {
    let toks: Vec<Tok> = split(text).iter().flat_map(|w| classify(w)).map(|(_, t)| t).collect();
    let last = toks
        .iter()
        .rev()
        .find(|t| !matches!(t, Tok::Word(w) if matches!(w.as_str(), "" | "book" | "letter" | "gospel")));
    last.is_some_and(is_book_name)
}

pub fn ends_with_unheard_book(text: &str) -> bool {
    const THIS: &[&str] = &["ഈ", "ആ", "അതേ", "അതെ", "ഇതേ", "ഇതെ", "ഇതിന്റെ", "അതിന്റെ"];
    let toks: Vec<(String, Tok)> = split(text).iter().flat_map(|w| classify(w)).collect();
    let Some(((_, Tok::Word(last)), before)) = toks.split_last() else { return false };
    if !matches!(last.as_str(), "book" | "letter" | "gospel") {
        return false;
    }
    let mut which = false;
    for (word, tok) in before.iter().rev() {
        match tok {
            Tok::Num(n) if (1..=3).contains(&n.value) => which = true,
            Tok::Word(w) if w.is_empty() => {}
            Tok::Word(w) => return is_family(w) && w != "john" && !which,
            Tok::Other => return !THIS.contains(&norm(word).as_str()),
            _ => return false,
        }
    }
    false
}

/// Whether a live preview stops where the number after a numbered book may
/// still turn out to be the book's: "കൊരിന്ത്യർ രണ്ടിന്റെ മൂന്ന്" can go on
/// with "ാം അദ്ധ്യായം" and be 2 Corinthians 3, not chapter 2 verse 3.
pub fn number_still_open(text: &str) -> bool {
    let toks: Vec<Tok> = split(text).iter().flat_map(|w| classify(w)).map(|(_, t)| t).filter(|t| !matches!(t, Tok::Word(w) if w.is_empty())).collect();
    let Some(at) = toks.iter().rposition(|t| matches!(t, Tok::Word(w) if is_family(w) && w != "john")) else { return false };
    if at > 0 && matches!(&toks[at - 1], Tok::Num(n) if (1..=3).contains(&n.value)) {
        return false;
    }
    let rest = &toks[at + 1..];
    matches!(rest, [Tok::Num(n), Tok::Num(_)] if (1..=3).contains(&n.value) && !n.ordinal)
}

/// Whether the text begins with "its" ("അതിന്റെ പതിനഞ്ച്"): it goes on about
/// what was named just before.
pub fn begins_with_its(text: &str) -> bool {
    split(text).first().is_some_and(|w| norm(w) == ITS)
}

/// Whether the text says a chapter number with its word ("നാലാം അദ്ധ്യായം").
pub fn names_chapter(text: &str) -> bool {
    let (_, toks) = plain_words(text);
    toks.windows(2).any(|w| matches!(w, [Tok::Num(_), Tok::Marker("chapter")]))
}

/// Whether `text` names book, chapter and verse itself, so that nothing kept
/// from before the pause (`carry`) belongs to it. In a sermon that is often
/// chatter: "… യോഹന്നാനോടും …", "ഒന്ന് രണ്ട് മൂന്ന് എന്ന് …". Only a book
/// number right before the pause still counts: "ഒന്നാം" … "യോഹന്നാൻ 3:16".
pub fn stands_alone(carry: &str, text: &str) -> bool {
    let ends_in_book_number = split(carry).last().map(|w| classify(w)).is_some_and(|t| match t.last() {
        Some((_, Tok::Num(n))) => (1..=3).contains(&n.value),
        Some((_, Tok::Word(w))) => matches!(w.as_str(), "one" | "two" | "three" | "first" | "second" | "third"),
        _ => false,
    });
    !ends_in_book_number
        && crate::detect(text)
            .iter()
            .any(|d| d.source == crate::Source::Explicit && d.reference.verse_start.is_some())
}

/// Join a piece of a reference kept from before a pause (see
/// [`carry_tail`]) with the next piece. A pause between two plain numbers
/// separates chapter and verse: "ന്യായാധിപന്മാർ ഇരുപത്" … "മൂന്ന്" is
/// Judges 20:3, not chapter 23.
pub fn join_pieces(carry: &str, text: &str) -> String {
    let cardinal = |w: Option<&String>| {
        w.map(|w| classify(w)).is_some_and(|t| {
            matches!(t.as_slice(), [(_, Tok::Num(n))] if !n.ordinal && !n.and)
        })
    };
    let carried = split(carry);
    let has_verse_word = carried
        .iter()
        .flat_map(|w| classify(w))
        .any(|(_, t)| matches!(t, Tok::Marker(m) if m.starts_with("verse")));
    // "കൊരിന്ത്യർ രണ്ട്" … "മൂന്നിന്റെ ആറ്": the first number is the book's.
    let numbers = |words: &[String]| {
        words.iter().flat_map(|w| classify(w)).filter(|(_, t)| matches!(t, Tok::Num(_))).count()
    };
    let next = split(text);
    let book_number = numbers(&next) >= 2 && {
        let toks: Vec<Tok> = split(&format!("{carry} {text}")).iter().flat_map(|w| classify(w)).map(|(_, t)| t).collect();
        (0..toks.len()).any(|i| number_after_name(&toks, i).is_some())
    };
    if !has_verse_word && !book_number && cardinal(carried.last()) && cardinal(next.first()) {
        format!("{carry} വാക്യം {text}")
    } else {
        format!("{carry} {text}")
    }
}

/// Join a number written in two or three words: "ഇരുപത്തി മൂന്ന്" (23),
/// "നൂറ്റി മുപ്പത്തി ഒൻപത്" (139; live test 2026-12-25, not shown). Only after a
/// word that must go on: "നൂറ്റി മുപ്പത് ഒൻപത്" stays 130, 9.
fn join_split_numbers(words: &mut Vec<String>, toks: &mut Vec<Tok>) {
    for i in (0..toks.len().saturating_sub(1)).rev() {
        let (Tok::Other, Tok::Num(n)) = (&toks[i], &toks[i + 1]) else { continue };
        match compound_prefix(&words[i], &Tok::Other) {
            Some((base, below)) if (1..below).contains(&n.value) => {
                toks[i] = Tok::Num(MlNum { value: base + n.value, ..*n });
                toks.remove(i + 1);
                // The last word has the ending ("ഒന്നിന്റെ").
                words.remove(i);
            }
            _ => {}
        }
    }
}

/// "മൂന്നാം അദ്ധ്യായം എടുക്കുക, പതിനാറാം വാക്യം" (take chapter 3, verse 16) and
/// "മൂന്നാം അദ്ധ്യായം, അതിന്റെ പതിനാറ്" (chapter 3, its 16): the few words between a
/// chapter and its verse add nothing, unless one could be another book.
fn drop_words_before_verse(words: &[String], toks: &mut [Tok]) {
    for i in 1..toks.len() {
        if toks[i] != Tok::Marker("chapter") || !matches!(toks[i - 1], Tok::Num(_)) {
            continue;
        }
        let between = toks[i + 1..].iter().take_while(|t| matches!(t, Tok::Other) || matches!(t, Tok::Word(w) if w.is_empty())).count();
        let at = i + 1 + between;
        if !(1..=4).contains(&between) || !matches!(toks.get(at), Some(Tok::Num(_))) {
            continue;
        }
        let verse_word = matches!(toks.get(at + 1), Some(Tok::Marker(m)) if m.starts_with("verse"));
        let its = between == 1 && words[i + 1] == ITS;
        let other_book = (i + 1..at).any(|k| toks[k] == Tok::Other && sound_book(&words[k], None, false).is_some());
        if its || (verse_word && !other_book) {
            toks[i + 1..at].fill(Tok::Word(String::new()));
        }
    }
}

/// What is said while looking for the right number.
const HESITATION: &[&str] = &["ആ", "ആആ", "അ", "ഓ", "ഉം", "ഊം", "ഹും", "അല്ലല്ല"];

/// "നാല്പത്തഞ്ചാം അധ്യായം എട്ടാം ഇരുപത്തി എട്ടാമത്തെ വാക്യം" (chapter 45, the
/// eighth, the 28th verse) and "ഇരുപത്തി ഒമ്പതാമത്തെ ആ ഇരുപത്തി എട്ടാമത്തെ
/// വാക്യം" (the 29th, ah, the 28th verse): someone putting it right, so the
/// last number counts (live sermon 2026-12-30: Genesis 45:8 shown for 45:28).
fn last_number_counts(words: &mut Vec<String>, toks: &mut Vec<Tok>) {
    let mut i = 0;
    while i + 2 < toks.len() {
        let first = match &toks[i] {
            Tok::Num(n) if n.ordinal && !n.and => n.value,
            _ => {
                i += 1;
                continue;
            }
        };
        // The verse word may have been said with the wrong number too.
        let said = usize::from(toks[i + 1] == Tok::Marker("verse"));
        let from = i + 1 + said;
        let count = |list: &[&[&str]]| {
            words[from..].iter().zip(&toks[from..]).take(3).take_while(|(w, t)| **t == Tok::Other && list.iter().any(|l| l.contains(&w.as_str()))).count()
        };
        let sorry = count(&[MISTAKEN, HESITATION]);
        let really = words[from..from + sorry].iter().any(|w| MISTAKEN.contains(&w.as_str()));
        let at = from + sorry;
        let right = match (toks.get(at), toks.get(at + 1)) {
            (Some(Tok::Num(n)), Some(Tok::Marker("verse"))) if n.ordinal => n.value,
            _ => {
                i += 1;
                continue;
            }
        };
        let of_chapter = i > 0 && toks[i - 1] == Tok::Marker("chapter");
        // "യോഹന്നാൻ മൂന്നാം പതിനാറാം വാക്യം": the first may be the chapter.
        let no_book = !toks[..i].iter().any(is_book_name);
        let same_end = first < 10 && right > 20 && right % 10 == first;
        let wrong = if said == 1 {
            // "fifth verse, that sixth verse" are two verses.
            really
        } else {
            first != right && (first + 1 != right || sorry > 0) && (of_chapter || (no_book && (sorry > 0 || same_end)))
        };
        if wrong {
            toks.drain(i..at);
            words.drain(i..at);
        } else {
            i += 1;
        }
    }
}

/// "സംഖ്യാപുസ്തകം ഒന്ന് ഒന്ന് പതിനാറാം അധ്യായം ഒന്ന് ഒന്ന് വായിച്ചിട്ട്": here "ഒന്ന്"
/// is "please", not 1 (live sermon 2026-12-30: Numbers 1:1 shown).
fn drop_repeated_please(words: &mut Vec<String>, toks: &mut Vec<Tok>) {
    let one = |t: &Tok| matches!(t, Tok::Num(n) if n.value == 1 && !n.ordinal && !n.and && !n.of && !n.english);
    let mut i = 1;
    while i < toks.len() {
        let ones = toks[i..].iter().take_while(|t| one(t)).count();
        if ones == 0 {
            i += 1;
            continue;
        }
        let mut name = i - 1;
        while name > 0 && matches!(&toks[name], Tok::Word(w) if matches!(w.as_str(), "" | "book" | "letter" | "gospel")) {
            name -= 1;
        }
        let end = i + ones;
        // A preview may stop right before the chapter word.
        let chapter_next = matches!(toks.get(end), Some(Tok::Num(n)) if toks.get(end + 1) == Some(&Tok::Marker("chapter")) || (n.ordinal && end + 1 == toks.len()));
        let has_number = |name: usize| {
            matches!(name.checked_sub(1).map(|k| &toks[k]), Some(Tok::Num(n)) if n.value <= 3)
                || matches!(name.checked_sub(1).map(|k| &toks[k]), Some(Tok::Word(w)) if matches!(w.as_str(), "one" | "two" | "three" | "first" | "second" | "third"))
        };
        let letter = |name: usize| toks[name..i].contains(&Tok::Word("letter".into()));
        let keep = match &toks[name] {
            // "കൊരിന്ത്യർ ഒന്ന് പതിനാറാം അധ്യായം" is 1 Corinthians 16; "രണ്ടാം
            // പത്രോസ് ഒന്ന് …" has its number, the gospel of John needs none.
            Tok::Word(w) if chapter_next && is_family(w) && !has_number(name) && !(w == "john" && ones > 1 && !letter(name)) => 1,
            t if chapter_next && (is_book_name(t) || (ones > 1 && *t == Tok::Other)) => 0,
            Tok::Marker("chapter") if name == i - 1 => 1,
            _ => ones,
        };
        if keep < ones {
            toks.drain(i + keep..end);
            words.drain(i + keep..end);
        }
        i += keep.max(1);
    }
}

/// The verse that "the last verse of chapter 3" is given here: the last of
/// the longest chapter, Psalm 119. The caller, who knows how long each chapter
/// is, puts the right one in its place (see [`names_last_verse`]).
pub const LAST_VERSE: u32 = 176;

const LAST: &[&str] = &["അവസാനത്തെ", "അവസാന", "ഒടുവിലത്തെ", "ലാസ്റ്റ്"];

/// Whether `text` asks for the last verse of a chapter.
pub fn names_last_verse(text: &str) -> bool {
    let words = split(text);
    words.windows(2).any(|w| LAST.contains(&norm(&w[0]).as_str()) && match_word(&norm(&w[1])) == Some(Tok::Marker("verse")))
}

/// How words said between a book's name and its chapter begin: "open", "take",
/// "read", "look", "come", "go", "let us", "please".
const ASKED: &[&str] = &[
    "തുറ", "എടുക്ക", "എടുത്ത", "വായി", "നോക്ക", "നോക്കി", "വന്നാ", "വരാ", "വരുമ്പ", "വരുക", "പോകാ", "പോയാ", "ശ്രദ്ധി", "മറി", "നമുക്ക", "ദയവാ",
];
/// "Sorry", "no", "wrong", between a mistaken chapter and the right one.
const MISTAKEN: &[&str] = &["സോറി", "അല്ല", "തെറ്റി", "തെറ്റിപ്പോയി", "ക്ഷമിക്കണം", "അയ്യോ", "നോ"];

/// Puts a reference said in another way or order into the plain one: name,
/// chapter, verse.
fn plain_order(words: &mut Vec<String>, toks: &mut Vec<Tok>) {
    const NUMBER: &[&str] = &["നമ്പര്", "നമ്പര", "നംബര്", "നമ്പറ്"];
    let is_number = |t: Option<&Tok>| match t {
        Some(Tok::Num(_)) => true,
        Some(Tok::Word(w)) => crate::numbers::parse(&[w.clone()], 0).is_some(),
        _ => false,
    };
    // "അധ്യായം 18 വാക്യം 3" in digits.
    for i in 0..toks.len() {
        let beside = |k: Option<usize>| matches!(k.and_then(|k| toks.get(k)), Some(Tok::Marker(_)));
        if matches!(&toks[i], Tok::Word(_)) && (beside(i.checked_sub(1)) || beside(Some(i + 1))) {
            if let Ok(value) = words[i].parse::<u32>() {
                toks[i] = Tok::Num(MlNum { value, ordinal: false, and: false, of: false, english: false });
            }
        }
    }
    let mut i = 1;
    while i + 1 < toks.len() {
        // "വാക്യം നമ്പർ ഏഴ്" (verse number 7).
        let number_word = NUMBER.contains(&words[i].as_str())
            && matches!(toks[i - 1], Tok::Marker(_))
            && is_number(toks.get(i + 1));
        // "ഉല്പത്തി, അതിന്റെ ഒന്നാം അധ്യായം" (Genesis, its first chapter).
        let its = words[i] == ITS
            && (is_book_name(&toks[i - 1]) || is_title(&words[i - 1]))
            && matches!(toks.get(i + 1), Some(Tok::Num(_)));
        if number_word || its {
            toks.remove(i);
            words.remove(i);
        } else {
            i += 1;
        }
    }
    // "പുറപ്പാട് തുറക്കാം, പത്താം അധ്യായം" (let us open Exodus, chapter 10).
    let mut i = 0;
    while i + 3 < toks.len() {
        if is_book_name(&toks[i]) || (is_title(&words[i]) && i > 0) {
            let asks = (i + 1..toks.len())
                .take(3)
                .take_while(|&k| toks[k] == Tok::Other && ASKED.iter().any(|a| words[k].starts_with(a)))
                .count();
            let at = i + 1 + asks;
            let at = at + usize::from(asks > 0 && words.get(at).is_some_and(|w| w == ITS));
            if asks > 0
                && matches!(toks.get(at), Some(Tok::Num(_)))
                && toks.get(at + 1) == Some(&Tok::Marker("chapter"))
            {
                toks.drain(i + 1..at);
                words.drain(i + 1..at);
            }
        }
        i += 1;
    }
    // "നാലാം അധ്യായം, സോറി, മൂന്നാം അധ്യായം" (chapter 4, sorry, chapter 3).
    let mut i = 0;
    while i + 4 < toks.len() {
        let chapter = |k: usize| matches!(toks.get(k), Some(Tok::Num(_))) && toks.get(k + 1) == Some(&Tok::Marker("chapter"));
        let sorry = (i + 2..toks.len())
            .take(3)
            .take_while(|&k| toks[k] == Tok::Other && MISTAKEN.contains(&words[k].as_str()))
            .count();
        if chapter(i) && sorry > 0 && chapter(i + 2 + sorry) {
            toks.drain(i..i + 2 + sorry);
            words.drain(i..i + 2 + sorry);
        } else {
            i += 1;
        }
    }
    // "ചാപ്റ്റർ ത്രീ ഓഫ് ജോൺ വേഴ്സ് സിക്സ്റ്റീൻ"
    for i in 0..toks.len() {
        if !matches!(toks.get(i..i + 3), Some([Tok::Marker("chapter"), Tok::Num(_), Tok::Word(of)]) if of == "of") {
            continue;
        }
        let which = |t: &Tok| {
            matches!(t, Tok::Num(n) if (1..=3).contains(&n.value))
                || matches!(t, Tok::Word(w) if matches!(w.as_str(), "one" | "two" | "three" | "first" | "second" | "third"))
        };
        let name = i + 3 + usize::from(toks.get(i + 3).is_some_and(which));
        // "Song of Solomon" is three words.
        let end = name + if toks.get(name) == Some(&Tok::Word("song".into())) { 3 } else { 1 };
        if toks.get(name).is_some_and(|t| *t == Tok::Other || matches!(t, Tok::Word(w) if !w.is_empty()))
            && matches!(toks.get(end), Some(Tok::Marker(_) | Tok::Num(_)))
        {
            toks.remove(i + 2);
            words.remove(i + 2);
            toks[i..end - 1].rotate_left(2);
            words[i..end - 1].rotate_left(2);
        }
    }
    // "മൂന്നാം അധ്യായം യോഹന്നാൻ പതിനാറാം വാക്യം" (chapter 3 of John, verse 16).
    let mut i = 1;
    while i + 2 < toks.len() {
        let chapter = toks[i] == Tok::Marker("chapter") && matches!(&toks[i - 1], Tok::Num(n) if n.ordinal);
        let named = toks[..i - 1]
            .iter()
            .rev()
            .find(|t| !matches!(t, Tok::Word(w) if matches!(w.as_str(), "" | "gospel" | "letter" | "book" | "of")))
            .is_some_and(|t| is_book_name(t) || matches!(t, Tok::Num(_)));
        let name = i + 1 + usize::from(starts_numbered_name(toks, i + 1) && toks[i + 2] != Tok::Word("psalms".into()));
        if chapter && !named && toks.get(name).is_some_and(is_book_name) {
            let mut end = name + 1;
            while end < toks.len() && (is_title(&words[end]) || toks[end] == Tok::Word(String::new())) {
                end += 1;
            }
            let verse = |k: usize| matches!(toks.get(k), Some(Tok::Marker(m)) if m.starts_with("verse"));
            let numbered = !matches!(&toks[name], Tok::Word(w) if is_family(w) && w != "john") || name > i + 1;
            if numbered && ((is_number(toks.get(end)) && verse(end + 1)) || (verse(end) && is_number(toks.get(end + 1)))) {
                toks[i - 1..end].rotate_left(2);
                words[i - 1..end].rotate_left(2);
                i = end;
            }
        }
        i += 1;
    }
}

/// "Its": "മൂന്നാം അദ്ധ്യായം, അതിന്റെ പതിനാറ്" (chapter 3, its 16).
const ITS: &str = "അതിന്റെ";

/// Wordings around a verse number that hide what it means (live sermons
/// 2026-12-28 and 2026-12-29).
fn plain_verse_numbers(words: &mut Vec<String>, toks: &mut Vec<Tok>) {
    const MIDDLE: &[&str] = &["മധ്യ", "മധ്യം", "മദ്ധ്യം"];
    const FIRST: &[&str] = &["ആദ്യത്തെ", "ആദ്യ"];
    let is_verse = |t: Option<&Tok>| matches!(t, Some(Tok::Marker(m)) if m.starts_with("verse"));
    let blank = || Tok::Word(String::new());
    let mut i = 1;
    while i < toks.len() {
        // "അറുപത്തിയഞ്ചാം സങ്കീർത്തനം, അതിന്റെ പത്ത് മുതൽ" (the 65th psalm, its 10 to).
        if words[i] == ITS
            && toks[i - 1] == Tok::Word("psalms".into())
            && i >= 2
            && matches!(&toks[i - 2], Tok::Num(n) if n.ordinal)
            && matches!(toks.get(i + 1), Some(Tok::Num(_)))
        {
            toks[i] = blank();
        }
        // "മൂന്നാം അധ്യായം അതിന്റെ വാക്യം പതിനാറ്" (chapter 3, its verse 16).
        if words[i] == ITS && is_verse(toks.get(i + 1)) && matches!(toks.get(i + 2), Some(Tok::Num(_))) {
            toks[i] = blank();
        }
        // "ചാപ്റ്റർ ടു വാസ് വൺ" is "verse one"; elsewhere "വാസ്" is "was".
        if words[i] == "വാസ്" && !toks[i.saturating_sub(4)..i].contains(&Tok::Marker("chapter")) {
            toks[i] = Tok::Other;
        }
        // "ഏഴാം മധ്യ ഒമ്പതാമത്": "അധ്യായം" misheard as "middle".
        if MIDDLE.contains(&words[i].as_str())
            && matches!(&toks[i - 1], Tok::Num(n) if n.ordinal)
            && (is_verse(toks.get(i + 2)) || matches!(toks.get(i + 1), Some(Tok::Num(n)) if n.ordinal))
        {
            toks[i] = Tok::Marker("chapter");
        }
        // "ദിനവൃത്താന്ത ദിവസം പതിനഞ്ചാം അധ്യായം", "ഉൽപ്പത്തി ദിവസം ഏഴാം":
        // "പുസ്തകം" misheard.
        if words[i] == DAY
            && matches!(toks.get(i + 1), Some(Tok::Num(n)) if n.ordinal || toks[i - 1] == Tok::Word("chronicles".into()))
            && is_book_name(&toks[i - 1])
        {
            toks[i] = Tok::Word("book".into());
        }
        // "വചനമൊന്നും പറഞ്ഞില്ല" (said not any word) is not verse 1. "ഒന്നും
        // രണ്ടും വാക്യങ്ങൾ" (verses 1 and 2) goes on with a number.
        if words[i] == "ഒന്നും"
            && matches!(&toks[i], Tok::Num(_))
            && !matches!(toks[i - 1], Tok::Num(_))
            && !matches!(toks.get(i + 1), Some(Tok::Num(_)))
        {
            toks[i] = Tok::Other;
        }
        // "മൂന്നാം അധ്യായം, അതിന്റെ ആദ്യത്തെ വാക്യം" (its first verse, its last
        // verse), "ആദ്യത്തെ മൂന്ന് വാക്യങ്ങൾ" (its first three).
        let (first, last) = (FIRST.contains(&words[i].as_str()), LAST.contains(&words[i].as_str()));
        if (first || last) && toks[i] == Tok::Other {
            let before = i - usize::from(words[i - 1] == ITS);
            // Also "ചാപ്റ്റർ എയ്റ്റ് ലാസ്റ്റ് വേഴ്സ്".
            let of_chapter = before > 0
                && (toks[before - 1] == Tok::Marker("chapter")
                    || toks[before - 1] == Tok::Word("psalms".into())
                    || (before > 1
                        && toks[before - 2] == Tok::Marker("chapter")
                        && matches!(&toks[before - 1], Tok::Num(n) if n.english)));
            let number = |value, ordinal| Tok::Num(MlNum { value, ordinal, and: false, of: false, english: false });
            if of_chapter && toks.get(i + 1) == Some(&Tok::Marker("verse")) {
                toks[i] = number(if first { 1 } else { LAST_VERSE }, true);
                toks[before..i].fill(blank());
            } else if of_chapter
                && first
                && matches!(toks.get(i + 1), Some(Tok::Num(n)) if n.value > 1 && !n.ordinal)
                && is_verse(toks.get(i + 2))
            {
                toks[before..i].fill(blank());
                toks[i] = Tok::Word("to".into());
                words.insert(i, "ഒന്ന്".into());
                toks.insert(i, number(1, false));
                i += 1;
            }
        }
        // "അവസാനത്തെ നാല് വാക്യം" (the last four verses) is a count.
        let count = matches!(&toks[i], Tok::Num(n) if !n.ordinal && !n.and && !n.of) && is_verse(toks.get(i + 1));
        if count && LAST.contains(&words[i - 1].as_str()) {
            toks[i - 1..=i + 1].fill(blank());
        }
        // "പതിനഞ്ച് മുതലുള്ള വാക്യം" (the verses from 15 on) begins at 15.
        if words[i] == "മുതലുള്ള" && is_verse(toks.get(i + 1)) {
            if let Tok::Num(n) = &mut toks[i - 1] {
                n.ordinal = true;
                toks.remove(i);
                words.remove(i);
            }
        }
        i += 1;
    }
}

/// "ഉൽപ്പത്തി ട്വന്റി വൺ, ഇരുപത്തിയൊന്നിന്റെ …" (Genesis 21, of 21 …): the
/// chapter said twice, not chapter 21 verse 21.
fn drop_chapter_said_twice(toks: &mut [Tok]) {
    for i in 0..toks.len() {
        if !is_book_name(&toks[i]) || matches!(&toks[i], Tok::Word(w) if is_family(w) && w != "john") {
            continue;
        }
        let mut at = i + 1;
        while matches!(toks.get(at), Some(Tok::Word(w)) if matches!(w.as_str(), "" | "book" | "gospel" | "letter")) {
            at += 1;
        }
        let first = match toks.get(at) {
            Some(Tok::Num(n)) => Some((n.value, 1)),
            Some(Tok::Word(_)) => {
                let english: Vec<String> =
                    toks[at..].iter().map_while(|t| if let Tok::Word(w) = t { Some(w.clone()) } else { None }).collect();
                crate::numbers::parse(&english, 0).map(|n| (n.value, n.len))
            }
            _ => None,
        };
        let Some((chapter, len)) = first else { continue };
        if matches!(toks.get(at + len), Some(Tok::Num(n)) if n.of && n.value == chapter) {
            toks[at..at + len].fill(Tok::Word(String::new()));
        }
    }
}

/// Drop the "ഒന്ന്" of a polite request ("ഒന്ന് തുറക്കാമോ", please open) after
/// a reference that already has its verse: it is not verse 1.
fn drop_polite_one(words: &[String], toks: &mut [Tok]) {
    const REQUESTS: &[&str] = &["തുറ", "വായി", "നോക്ക", "എടുക്ക", "ശ്രദ്ധി", "കേൾ", "കേട്ട", "കാണ", "പറയ", "ഓർ", "ചിന്തി", "മറി"];
    for i in 2..toks.len().saturating_sub(1) {
        let one = matches!(&toks[i], Tok::Num(n) if n.value == 1 && !n.ordinal && !n.and && !n.of);
        let next = norm(&words[i + 1]);
        if !one || !REQUESTS.iter().any(|r| next.starts_with(&norm(r))) {
            continue;
        }
        let has_verse = match (&toks[i - 2], &toks[i - 1]) {
            (Tok::Num(n), Tok::Marker(m)) if m.starts_with("verse") => {
                // Not "അദ്ധ്യായം മൂന്ന് വാക്യം ഒന്ന്": chapter 3, verse 1.
                let chapter_before = |k: usize| matches!(toks[k], Tok::Num(_)) || (k > 0 && toks[k] == Tok::Marker("chapter") && matches!(toks[k - 1], Tok::Num(_)));
                n.ordinal || (i >= 3 && chapter_before(i - 3))
            }
            // "അഞ്ചാം സങ്കീർത്തനം നാല് ഒന്ന് തുറക്കാമോ"
            // "മൂന്നാം അദ്ധ്യായം പതിനാറ് ഒന്ന് തുറക്കാമോ" has its verse, 16.
            (Tok::Marker("chapter"), Tok::Num(_)) if i >= 3 && matches!(toks[i - 3], Tok::Num(_)) => true,
            // "ആറിന്റെ മുപ്പത് ഒന്ന് തുറക്കാമോ" is 6:30, not 6:31.
            (Tok::Num(_) | Tok::Marker(_), Tok::Num(v)) => {
                v.value >= 20 && v.value % 10 == 0 && !v.ordinal && !(i >= 3 && matches!(&toks[i - 3], Tok::Word(w) if is_family(w)))
            }
            // "അടുത്ത വാക്യം ഒന്ന് വായിച്ചാട്ടെ" (please read the next verse).
            (Tok::Word(w), Tok::Marker(m)) if m.starts_with("verse") => w == "next",
            // "താഴോട്ടുള്ള വാക്യം ഒന്ന് വായിച്ചു തരാം" (please read the verses below).
            (Tok::Other, Tok::Marker(m)) if m.starts_with("verse") => words[i - 2] != ITS,
            (Tok::Word(w), Tok::Num(_)) if w == "psalms" => i >= 3 && matches!(&toks[i - 3], Tok::Num(n) if n.ordinal),
            _ => false,
        };
        if has_verse {
            toks[i] = Tok::Word(String::new());
        }
    }
}

/// [`to_english`], and whether a reference to a book we could not make out
/// was dropped. Follow-ups after it ("അതേ അദ്ധ്യായം", "അടുത്ത വാക്യം")
/// must not attach to an older reference.
pub fn rewrite(text: &str) -> (String, bool) {
    let mut lost_reference = false;
    let (mut words, mut toks) = read_words(text);

    join_split_numbers(&mut words, &mut toks);
    // "3 : 16" in digits is two numbers, so that a misheard name before it counts.
    for i in 1..toks.len().saturating_sub(1) {
        let digits = |k: usize| words[k].parse::<u32>().ok().filter(|v| (1..=176).contains(v) && matches!(toks[k], Tok::Word(_)));
        if let (Tok::Word(colon), Some(chapter), Some(verse)) = (&toks[i], digits(i - 1), digits(i + 1)) {
            let name = toks[..i - 1].iter().rev().find(|t| !matches!(t, Tok::Word(w) if matches!(w.as_str(), "" | "gospel" | "letter" | "book")));
            if colon == ":" && name == Some(&Tok::Other) {
                let num = |value| Tok::Num(MlNum { value, ordinal: false, and: false, of: false, english: false });
                toks[i - 1] = num(chapter);
                toks[i + 1] = num(verse);
                toks.remove(i);
                words.remove(i);
                break;
            }
        }
    }
    last_number_counts(&mut words, &mut toks);
    drop_repeated_please(&mut words, &mut toks);
    plain_order(&mut words, &mut toks);
    plain_verse_numbers(&mut words, &mut toks);
    drop_chapter_said_twice(&mut toks);
    drop_words_before_verse(&words, &mut toks);
    drop_polite_one(&words, &mut toks);
    drop_words_after_book(&words, &mut toks);

    // "അതേ അദ്ധ്യായം" (the same chapter): the verse that follows uses the
    // chapter already on screen.
    for i in 0..toks.len() {
        if toks[i] == Tok::Word("same".into()) {
            toks[i] = Tok::Word(String::new());
            if toks.get(i + 1) == Some(&Tok::Marker("chapter")) {
                toks[i + 1] = Tok::Word(String::new());
            }
        }
    }

    // "ഏഴാം അധ്യായത്തിൽ തന്നെ ഇരുപത്തിനാലാം വാക്യം" (in chapter 7 itself,
    // verse 24): "തന്നെ" right after a chapter word adds nothing.
    for i in 1..toks.len() {
        if toks[i - 1] == Tok::Marker("chapter") && norm(&words[i]) == "തന്നെ" {
            toks[i] = Tok::Word(String::new());
        }
    }

    // A restart: "രണ്ടാം രണ്ടിന്റെ പതിനഞ്ച്" (second … of two, fifteen)
    // is 2:15; the first "രണ്ടാം" was a false start. So is a cut-off
    // "ഒന്നിൻ" before "ഒന്നിന്റെ അഞ്ച്" (live test 2026-11-10).
    for i in 0..toks.len().saturating_sub(1) {
        if let (Tok::Num(a), Tok::Num(b)) = (&toks[i], &toks[i + 1]) {
            let cut = {
                let w = norm(&words[i]);
                w.ends_with("ിൻ") || w.ends_with("ിന്")
            };
            // "കൊരിന്ത്യർ ലേഖനം രണ്ടാം രണ്ടിന്റെ അഞ്ച്" is 2 Corinthians 2:5.
            // Not after a name that already has its number ("മൂന്ന് യോഹന്നാൻ").
            let mut before = toks[..i]
                .iter()
                .rev()
                .skip_while(|t| matches!(t, Tok::Word(w) if matches!(w.as_str(), "" | "letter" | "book")));
            let of_book = a.value <= 3
                && !cut
                && matches!(before.next(), Some(Tok::Word(w)) if is_family(w))
                && !matches!(before.next(), Some(Tok::Num(_)));
            if !of_book && (a.ordinal || cut) && !b.ordinal && a.value == b.value && norm(&words[i + 1]).ends_with("ന്റെ") {
                toks[i] = Tok::Word(String::new());
            }
        }
    }

    // Misheard chapter/verse words right after a number or "next".
    for i in 1..toks.len() {
        let after = matches!(&toks[i - 1], Tok::Num(_)) || toks[i - 1] == Tok::Word("next".into());
        // "അടുത്ത വാക്ക്" is also "the next word": a misheard "next verse"
        // only when little else is said.
        let after = after && (matches!(&toks[i - 1], Tok::Num(_)) || toks.len() <= 4);
        if toks[i] == Tok::Other && after {
            // After "<n> അദ്ധ്യായം <m>" only a verse word can come.
            let verse_only = toks[i.saturating_sub(3)..i].contains(&Tok::Marker("chapter"));
            // Without a book before it, "നാലു ഭാര്യ" (four wives) must not
            // jump to verse 4 of the chapter on screen.
            let after_book = toks[..i].iter().any(is_book_name);
            let ordinal = matches!(&toks[i - 1], Tok::Num(n) if n.ordinal) || toks[i - 1] == Tok::Word("next".into());
            if let Some(m) = fuzzy_marker(&words[i], verse_only).filter(|m| after_book || sounds_like_marker(&words[i], m, ordinal)) {
                toks[i] = m;
            }
        }
    }

    // A chapter word within the next few words: the place for a book name.
    let chapter_soon = |toks: &[Tok], from: usize| {
        toks.iter().skip(from).take(4).any(|t| *t == Tok::Marker("chapter"))
    };
    // A misheard book name run into its number ("യശ്യാമ്പത്തി"), or split
    // across two words ("പത്രോ സഞ്ചാം" = പത്രോസ് അഞ്ചാം).
    let mut i = 0;
    while i < toks.len() {
        if toks[i] == Tok::Other && chapter_soon(&toks, i + 1) {
            let mut parts = split_merged(&words[i], true).map(|p| (p, 1));
            if parts.is_none() && toks.get(i + 1) == Some(&Tok::Other) {
                let joined = format!("{}{}", words[i], words[i + 1]);
                parts = split_merged(&joined, true).map(|p| (p, 2));
            }
            if let Some((p, used)) = parts {
                let (w, t): (Vec<String>, Vec<Tok>) = p.into_iter().unzip();
                let n = w.len();
                words.splice(i..i + used, w);
                toks.splice(i..i + used, t);
                i += n;
                continue;
            }
        }
        i += 1;
    }

    // "<misheard> എഴുതിയ ഒന്നാം ലേഖനം": only the numbered letters are
    // possible, so a rough name is enough ("കൊഴിന്ദിയർക്ക്").
    for i in 0..toks.len() {
        if toks[i] != Tok::Other {
            continue;
        }
        let mut j = i + 1;
        while matches!(toks.get(j), Some(Tok::Word(w)) if w.is_empty()) {
            j += 1;
        }
        let ordinal = matches!(toks.get(j), Some(Tok::Num(n)) if n.ordinal && (1..=3).contains(&n.value));
        if ordinal && toks.get(j + 1) == Some(&Tok::Word("letter".into())) {
            if let Some(en) = fuzzy_book_in(&words[i], true).filter(|en| is_letter_family(en)) {
                toks[i] = Tok::Word(en.to_string());
            }
        } else if ordinal && toks.get(j + 1) == Some(&Tok::Word("book".into())) && matches!(toks.get(j + 2), Some(Tok::Num(_))) {
            // "രാജാക്കന്മോർ ഒന്നാം പുസ്തകം അഞ്ചാം": Samuel, Kings or Chronicles.
            // "എന്റെ ഒന്നാം പുസ്തകം" (my first book) is also said: by sound only.
            if let Some(en) = sound_book(&words[i], None, true).filter(|en| is_family(en) && !is_letter_family(en)) {
                toks[i] = Tok::Word(en.to_string());
            }
        }
    }

    // "അടുത്ത വാക്യം അടുത്ത വാക്യം" (next verse, next verse) in one breath
    // moves on once.
    let mut next_said = false;
    for i in 1..toks.len() {
        if toks[i - 1] == Tok::Word("next".into()) && matches!(toks[i], Tok::Marker(m) if m.starts_with("verse")) {
            if next_said {
                toks[i - 1] = Tok::Word(String::new());
                toks[i] = Tok::Word(String::new());
            }
            next_said = true;
        }
    }

    // A word nobody knows, right before "<number> അദ്ധ്യായം/വാക്യം", is
    // probably a misheard book name: "കുരിന്ന്ത്യ പതിമൂന്നാം അധ്യായം".
    // "Gospel"/"letter"/"book" may come between: "മതായിയുടെ സുവിശേഷം".
    let skip_book_words = |toks: &[Tok], mut j: usize| {
        while matches!(toks.get(j), Some(Tok::Word(w)) if w.is_empty() || w == "gospel" || w == "letter" || w == "book") {
            j += 1;
        }
        // "<name> അദ്ധ്യായം മൂന്ന് വാക്യം പതിനാറ്", the chapter word first.
        let chapter_first = matches!(toks.get(j..j + 4), Some([Tok::Marker("chapter"), Tok::Num(n), Tok::Marker("verse"), Tok::Num(_)]) if !n.ordinal)
            || matches!(toks.get(j..j + 3), Some([Tok::Marker("chapter"), Tok::Num(n), Tok::Num(_)]) if n.of)
            // "<name> ചാപ്റ്റർ ത്രീ", "… പതിനാറാം വാക്യം": in English it always is.
            || matches!(toks.get(j..j + 2), Some([Tok::Marker("chapter"), Tok::Num(n)]) if n.english && !n.ordinal);
        j + usize::from(chapter_first)
    };
    for i in 0..toks.len() {
        if toks[i] != Tok::Other {
            continue;
        }
        if let Some(en) = book_from_place(&words, &toks, i) {
            toks[i] = Tok::Word(en.to_string());
            continue;
        }
        // A number at k, also a split one ("ഇരുപത്തി രണ്ട്"): its value
        // and where the next word starts.
        let number_at = |k: usize| -> Option<(u32, usize)> {
            match toks.get(k)? {
                Tok::Num(n) => Some((n.value, k + 1)),
                Tok::Other => match (compound_prefix(&words[k], &Tok::Other), toks.get(k + 1)) {
                    (Some((tens, below)), Some(Tok::Num(n))) if n.value < below => Some((tens + n.value, k + 2)),
                    _ => None,
                },
                _ => None,
            }
        };
        // "<name> 5 അദ്ധ്യായം" or the short way, "<name> 11 12".
        let pattern = |j: usize| {
            let j = skip_book_words(&toks, j);
            number_at(j).is_some_and(|(_, e)| {
                matches!(toks.get(e), Some(Tok::Marker(_)) | Some(Tok::Num(_))) || number_at(e).is_some()
            })
        };
        // Without a chapter/verse word there is less to go on: only long
        // names may be guessed ("സദര്ശവാക്കങ്ങള്", not "പ്രോവർ").
        let short_way = |j: usize| {
            let j = skip_book_words(&toks, j);
            !number_at(j).is_some_and(|(_, e)| matches!(toks.get(e), Some(Tok::Marker(_))))
        };
        let long_enough = |w: &str| fine_skeleton(w).len() >= 6;
        // "ഒന്നാം", "ഒന്ന്", "വൺ" before the name: only 1/2/3 books are
        // possible, so a short garbled name is enough ("ഒന്നാം ശമവിൽ").
        let numbered = i > 0
            && match &toks[i - 1] {
                Tok::Num(n) => (1..=3).contains(&n.value) && !n.and,
                Tok::Word(w) => matches!(w.as_str(), "one" | "two" | "three"),
                _ => false,
            };
        // "ആന്റി, പതിനേഴാമത്തെ വാക്യം" (aunty, the 17th verse): with a verse and
        // no chapter, only a book of one chapter can be meant.
        let verse_only = |j: usize| {
            number_at(skip_book_words(&toks, j)).is_some_and(|(_, e)| {
                matches!(&toks[e - 1], Tok::Num(n) if n.ordinal)
                    && matches!(toks.get(e), Some(Tok::Marker(m)) if m.starts_with("verse"))
                    && !matches!(toks.get(e + 1), Some(Tok::Num(_)))
            })
        };
        let fits = |en: &str| !verse_only(i + 1) || matches!(en, "obadiah" | "philemon" | "jude" | "john");
        // By sound first: it hears vowels too, and may be used without a
        // chapter or verse word, since it only takes a close match.
        let title = title_after(&words, &toks, i + 1);
        let by_sound = pattern(i + 1)
            .then(|| sound_book(&words[i], title, numbered))
            .flatten()
            .filter(|en| fits(en) && has_chapter(en, number_at(skip_book_words(&toks, i + 1)).map(|(v, _)| v)))
            // A guessed "Samuel" also needs its 1 or 2.
            .filter(|en| !is_family(en) || *en == "john" || numbered || {
                let mut with_name = toks.clone();
                with_name[i] = Tok::Word((*en).to_string());
                has_number_after(&words, &with_name, i)
            });
        if let Some(en) = by_sound {
            toks[i] = Tok::Word(en.to_string());
        } else if pattern(i + 1) && (!short_way(i + 1) || long_enough(&words[i]) || numbered) {
            let chapter = number_at(skip_book_words(&toks, i + 1)).map(|(v, _)| v);
            let short_guess = short_way(i + 1) && !long_enough(&words[i]);
            // "ഒന്ന് ശകുമാരിയുടെ പുസ്തകം" is 1 Samuel, never Zechariah.
            let guess = numbered.then(|| fuzzy_book_in(&words[i], true)).flatten()
                .or_else(|| (!short_guess && !(numbered && title == Some(Title::Book))).then(|| fuzzy_book(&words[i])).flatten())
                .filter(|en| fits(en) && has_chapter(en, chapter) && title.is_none_or(|t| t.allows(en)));
            if let Some(en) = guess {
                toks[i] = Tok::Word(en.to_string());
            }
        } else if matches!(toks.get(i + 1), Some(Tok::Marker(_)) | Some(Tok::Other))
            && pattern(i + 2)
            && (!short_way(i + 2) || long_enough(&format!("{}{}", words[i], words[i + 1])))
            && !is_everyday(&words[i])
            && !is_everyday(&words[i + 1])
        {
            // A name split in two: "സദരിച്ച വാക്യങ്ങൾ" for സദൃശവാക്യങ്ങൾ,
            // "അപസ്ഥതല പ്രവർത്തികൾ".
            let joined = format!("{}{}", words[i], words[i + 1]);
            let chapter = number_at(skip_book_words(&toks, i + 2)).map(|(v, _)| v);
            if let Some(en) = fuzzy_book(&joined).filter(|en| !verse_only(i + 2) && has_chapter(en, chapter)) {
                toks[i] = Tok::Word(en.to_string());
                toks[i + 1] = Tok::Word(String::new());
                words[i + 1].clear();
            }
        }
    }

    // A chapter number must follow a book name. When the word before it is
    // one we could not make out, the numbers belong to that unknown book
    // and must not complete the previous reference ("2 Chronicles 5:3" for
    // a misheard Matthew 5:3). Drop them. The same when the chapter word
    // is garbled too: "X 1 Y 9 വാക്യം".
    for i in 0..toks.len() {
        if toks[i] != Tok::Other || compound_prefix(&words[i], &Tok::Other).is_some() {
            continue;
        }
        let j0 = skip_book_words(&toks, i + 1);
        // "എന്നുവെച്ചാൽ ഏഴ് ഏഴ് വർഷങ്ങൾ" (that is, seven times seven years), "ഏഴ്
        // ഏഴ് നാല്പത്തി ഒൻപത്": only numbers, no chapter and verse.
        let just_numbers = || {
            let numbers = toks[j0..].iter().take_while(|t| matches!(t, Tok::Num(_))).count();
            !matches!(toks.get(j0 + numbers), Some(Tok::Marker(_)))
                && (numbers > 2 || is_linking(&words[i]) || !sounds_like_book(&words[i]))
        };
        // "X 12 1 and 2 verses": a chapter without its word, then verses.
        let unknown_book = matches!(toks.get(j0), Some(Tok::Num(_)))
            && (matches!(toks.get(j0 + 1), Some(Tok::Marker("chapter")))
                || (matches!(toks.get(j0 + 1), Some(Tok::Num(_))) && (j0 > i + 1 || !just_numbers()))
                // "X 1 വാക്യം 1": chapter 1, verse 1 of the unknown book.
                || (matches!(toks.get(j0 + 1), Some(Tok::Marker("verse")))
                    && matches!(toks.get(j0 + 2), Some(Tok::Num(n)) if !n.ordinal))
                || (matches!(toks.get(j0 + 1), Some(Tok::Other))
                    && matches!(toks.get(j0 + 2), Some(Tok::Num(_)))
                    && matches!(toks.get(j0 + 3), Some(Tok::Marker(m)) if m.starts_with("verse"))));
        if unknown_book {
            lost_reference = true;
            let mut j = j0;
            while j < toks.len()
                && !starts_numbered_name(&toks, j)
                && (matches!(toks[j], Tok::Num(_) | Tok::Marker(_) | Tok::Other)
                    || matches!(&toks[j], Tok::Word(w) if w == "to" || w == "and" || w.is_empty()))
            {
                toks[j] = Tok::Other;
                j += 1;
            }
        }
    }

    // "അദ്ധ്യായം" with no number before it (the number was lost, or run
    // into a name we could not split), and "<garbled> ദിനവൃത്താന്തം"
    // (1 or 2 Chronicles? we cannot tell): the reference is lost.
    for i in 0..toks.len() {
        let bare_chapter = toks[i] == Tok::Marker("chapter")
            && !words[i].starts_with("ചാപ്")
            && !(i > 0 && matches!(toks[i - 1], Tok::Num(_)))
            && !chapter_word_first(&toks, i);
        // Its number may come after it: "നമുക്ക് കൊരിന്ത്യർക്ക് എഴുതിയ
        // ഒന്നാം ലേഖനം".
        let number_after = has_number_after(&words, &toks, i);
        let unnumbered = matches!(&toks[i], Tok::Word(w) if is_family(w) && w != "john")
            && i > 0
            && !number_after
            && toks[i - 1] == Tok::Other
            && compound_prefix(&words[i - 1], &Tok::Other).is_none();
        if bare_chapter || unnumbered {
            // Only mentioning a book ("the Chronicles are ...") loses
            // nothing: "next verse" still goes on from the verse on screen.
            lost_reference |= bare_chapter
                || toks[i + 1..]
                    .iter()
                    .take_while(|t| !matches!(t, Tok::Word(w) if !w.is_empty() && w != "book" && w != "letter"))
                    .any(|t| matches!(t, Tok::Num(_) | Tok::Marker(_)));
            let mut j = i;
            while j < toks.len()
                && (j == i || !starts_numbered_name(&toks, j))
                && (matches!(toks[j], Tok::Num(_) | Tok::Marker(_) | Tok::Other)
                    || matches!(&toks[j], Tok::Word(w) if w == "to" || w == "and" || w.is_empty())
                    || j == i)
            {
                toks[j] = Tok::Other;
                j += 1;
            }
        }
    }
    // Join split compounds: "ഇരുപത്തി മൂന്നാം", "ഇരുപത് മൂന്ന്",
    // "നൂറ്റി പത്തൊമ്പത്".
    let mut merged: Vec<Tok> = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        if let (Some(prefix), Some(Tok::Num(b))) = (compound_prefix(&words[i], &toks[i]), toks.get(i + 1)) {
            let (base, limit) = prefix;
            if b.value < limit && !(base == 100 && b.value == 0) && !chapter_and_verse(&toks, i) {
                merged.push(Tok::Num(MlNum { value: base + b.value, ..*b }));
                i += 2;
                continue;
            }
        }
        merged.push(toks[i].clone());
        i += 1;
    }

    // "ഇരുപത്തിമൂന്നാം സങ്കീർത്തനം ഒന്നാം വാക്യം" (the 23rd psalm, verse 1):
    // a psalm's number is mostly said before its name.
    for i in 1..merged.len() {
        let ordinal = matches!(&merged[i - 1], Tok::Num(n) if n.ordinal && !n.and && (1..=150).contains(&n.value));
        if merged[i] != Tok::Word("psalms".into()) || !ordinal {
            continue;
        }
        // "… മൂന്നാം അദ്ധ്യായം പതിനാറാം" before it is another reference.
        let taken = i >= 2 && matches!(merged[i - 2], Tok::Marker("chapter"));
        // "സങ്കീർത്തനം 23 1" and "സങ്കീർത്തനം 23-ാം അദ്ധ്യായം" have their own.
        let own_chapter = matches!(merged.get(i + 1), Some(Tok::Num(_)))
            && match merged.get(i + 2) {
                Some(Tok::Marker(m)) => *m == "chapter",
                // "എഴുപത്തെട്ടാം സങ്കീർത്തനം പതിനാറ് ഒന്ന്" (the 78th psalm, 16,
                // please …) is not Psalm 16:1.
                Some(Tok::Num(n)) if n.value == 1 && !n.ordinal => false,
                Some(Tok::Num(_)) => !matches!(merged.get(i + 3), Some(Tok::Marker(m)) if m.starts_with("verse")),
                _ => false,
            };
        if !taken && !own_chapter {
            merged.swap(i - 1, i);
        }
    }

    // "കൊരിന്ത്യർക്ക് എഴുതിയ ഒന്നാം ലേഖനം" -> "1 corinthians",
    // "രാജാക്കന്മാരുടെ ഒന്നാം പുസ്തകം" -> "1 kings",
    // "കൊരിന്ത്യർ രണ്ട് മൂന്നാം അദ്ധ്യായം" -> "2 corinthians chapter 3"
    let mut toks: Vec<Tok> = Vec::with_capacity(merged.len());
    let mut i = 0;
    while i < merged.len() {
        if let Some((n, next)) = number_after_name(&merged, i) {
            toks.push(Tok::Word(n.to_string()));
            toks.push(merged[i].clone());
            i = next;
            continue;
        }
        // "യോഹന്നാൻ ലേഖനം" (a letter of John) without a usable number is not
        // the gospel, and which letter it is we cannot tell.
        let johns_letter = merged[i] == Tok::Word("john".into())
            && merged[i + 1..].iter().find(|t| !matches!(t, Tok::Word(w) if w.is_empty())) == Some(&Tok::Word("letter".into()))
            && !matches!(i.checked_sub(1).map(|p| &merged[p]), Some(Tok::Num(_)))
            && !matches!(i.checked_sub(1).map(|p| &merged[p]), Some(Tok::Word(w)) if matches!(w.as_str(), "one" | "two" | "three" | "first" | "second" | "third"));
        if johns_letter && merged[i + 1..].iter().any(|t| matches!(t, Tok::Num(_))) {
            lost_reference = true;
            while i < merged.len()
                && (matches!(merged[i], Tok::Num(_) | Tok::Marker(_) | Tok::Other)
                    || matches!(&merged[i], Tok::Word(w) if matches!(w.as_str(), "" | "john" | "letter" | "to" | "and")))
            {
                toks.push(Tok::Other);
                i += 1;
            }
            continue;
        }
        toks.push(merged[i].clone());
        i += 1;
    }

    // "നാലിന്റെ ഒമ്പത് വാക്യം" (of 4, verse 9) names its chapter. Without a
    // book that chapter is new, so this is not verse 9 of the chapter on
    // screen (live test 2026-12-23: Isaiah 1:9 shown for 4:9). "അഞ്ച്
    // മൂന്നാം വാക്യം" (5, third verse) is less plain and is left alone.
    let mut k = 0;
    while k + 2 < toks.len() {
        if let (Tok::Num(a), Tok::Num(b), Tok::Marker(m)) = (&toks[k], &toks[k + 1], &toks[k + 2]) {
            let alone = k == 0 || toks[k - 1] == Tok::Other;
            let range = b.value == a.value + 1 && *m == "verses";
            if alone && !a.ordinal && !a.and && m.starts_with("verse") {
                if a.of {
                    toks.insert(k + 1, Tok::Marker("chapter"));
                } else if !range {
                    toks[k..k + 3].fill(Tok::Other);
                }
            }
        }
        k += 1;
    }

    // Insert "and" between "എട്ടും ഒമ്പതും", then move each Malayalam
    // chapter/verse word in front of its number group.
    toks.retain(|t| !matches!(t, Tok::Word(w) if w.is_empty()));
    // "mark" is also an everyday English word, so the grammar only takes it
    // for the book right before a chapter: "മർക്കോസ് എഴുതിയ സുവിശേഷം രണ്ടാം
    // അധ്യായം" must not leave "gospel" in between.
    let mut k = 1;
    while k < toks.len() {
        if toks[k] == Tok::Word("gospel".into()) && toks[k - 1] == Tok::Word("mark".into()) {
            toks.remove(k);
        } else {
            k += 1;
        }
    }
    // "ടു" is both "two" and "to": between two numbers it is "to"
    // ("ഫോർ ടു സെവൻ" = 4 to 7).
    for k in 1..toks.len().saturating_sub(1) {
        let numberish = |t: &Tok| match t {
            Tok::Num(_) => true,
            Tok::Word(w) => crate::numbers::parse(&[w.clone()], 0).is_some(),
            _ => false,
        };
        if toks[k] == Tok::Word("two".into()) && numberish(&toks[k - 1]) && numberish(&toks[k + 1]) {
            toks[k] = Tok::Word("to".into());
        }
    }
    // "ഒന്നാം വാക്യം മുതൽ മൂന്നാം വാക്യം വരെ" (from the first verse to the third
    // verse) is one range, so its first "verse" goes.
    let mut k = 0;
    while k + 4 < toks.len() {
        if let [Tok::Num(from), Tok::Marker(first), Tok::Word(to), Tok::Num(end), Tok::Marker(last)] = &toks[k..k + 5] {
            if to == "to" && first.starts_with("verse") && last.starts_with("verse") && end.value > from.value {
                toks.remove(k + 1);
            }
        }
        k += 1;
    }
    // "മൂന്നാം അധ്യായം ഒന്ന് രണ്ട് മൂന്ന് വാക്യങ്ങൾ" (chapter 3, verses 1 2 3).
    for k in 0..toks.len() {
        let numbers: Vec<u32> =
            toks[k + 1..].iter().map_while(|t| if let Tok::Num(n) = t { Some(n.value) } else { None }).collect();
        if toks[k] == Tok::Marker("chapter")
            && numbers.len() >= 3
            && numbers.windows(2).all(|w| w[1] == w[0] + 1)
            && matches!(toks.get(k + 1 + numbers.len()), Some(Tok::Marker(m)) if m.starts_with("verse"))
        {
            toks.splice(k + 2..k + numbers.len(), [Tok::Word("to".into())]);
            break;
        }
    }
    let mut out: Vec<Tok> = Vec::with_capacity(toks.len() + 4);
    for (k, t) in toks.iter().enumerate() {
        out.push(t.clone());
        if let Tok::Num(n) = t {
            if n.and && matches!(toks.get(k + 1), Some(Tok::Num(_))) {
                out.push(Tok::Word("and".into()));
            }
        }
    }
    // "ഇരുപത്തിരണ്ട് ഇരുപത്തിമൂന്ന് വാക്യങ്ങൾ" (22 23 verses) is 22-23.
    let mut k = 2;
    while k < out.len() {
        if let (Tok::Num(a), Tok::Num(b), Tok::Marker("verses")) = (&out[k - 2], &out[k - 1], &out[k]) {
            if b.value == a.value + 1 {
                out.insert(k - 1, Tok::Word("and".into()));
                k += 1;
            }
        }
        k += 1;
    }
    // "<n> അദ്ധ്യായം <m>" with the verse word lost or garbled ("ആക്യം",
    // "മാക്കയം"): the number after a chapter is its verse.
    let mut k = 1;
    while k < out.len() {
        if out[k] == Tok::Marker("chapter") && matches!(out[k - 1], Tok::Num(_)) {
            let is_num = |i: usize| matches!(out.get(i), Some(Tok::Num(_)));
            let is_join = |i: usize| matches!(out.get(i), Some(Tok::Word(w)) if w == "to" || w == "and");
            let mut e = k + 1;
            if is_num(e) {
                // "ഏഴാം അധ്യായവും രണ്ട് ശമൂവേൽ": the 2 is the next book's.
                let unclear_book = matches!(&out[e], Tok::Num(n) if (1..=3).contains(&n.value) && !n.ordinal)
                    && matches!(out.get(e + 1..e + 3), Some([Tok::Other, Tok::Word(w)]) if w == "book");
                let numbered_book = starts_numbered_name(&out, e) && out[e + 1] != Tok::Word("psalms".into());
                if numbered_book || unclear_book {
                    out.insert(e, Tok::Other);
                    k += 1;
                    continue;
                }
                let mut joined = false;
                e += 1;
                while is_join(e) && is_num(e + 1) {
                    e += 2;
                    joined = true;
                }
                if !matches!(out.get(e), Some(Tok::Marker(_))) {
                    out.insert(e, Tok::Marker(if joined { "verses" } else { "verse" }));
                }
            }
        }
        k += 1;
    }
    let mut k = 0;
    while k < out.len() {
        if let Tok::Marker(m) = out[k] {
            // "പതിനഞ്ച് വാക്യം അഞ്ച്" is 15, verse 5: a word between a plain
            // number and another number belongs to the one after it, the
            // English way. "പതിനഞ്ചാം വാക്യം" (ordinal) is verse 15.
            let cardinal = |t: Option<&Tok>| matches!(t, Some(Tok::Num(n)) if !n.ordinal && !n.and);
            // Languages mixed: "എട്ട് വേഴ്സ് ടു" (8 verse two).
            let english = |t: Option<&Tok>| matches!(t, Some(Tok::Word(w)) if crate::numbers::parse(&[w.clone()], 0).is_some());
            // "മൂന്നാം അധ്യായം വാക്യം പതിനാറ്" (third chapter, verse 16): the
            // number before is the chapter's.
            // The same after "ഇരുപത്തിമൂന്നാം സങ്കീർത്തനം" (the 23rd psalm).
            let after_chapter = k >= 2
                && (out[k - 2] == Tok::Marker("chapter") || out[k - 2] == Tok::Word("psalms".into()))
                && matches!(out[k - 1], Tok::Num(_))
                && (matches!(out.get(k + 1), Some(Tok::Num(_))) || english(out.get(k + 1)));
            let forward = m.starts_with("verse")
                && (after_chapter
                    || (m == "verse"
                        && (cardinal(out.get(k + 1)) || english(out.get(k + 1)))
                        && cardinal(k.checked_sub(1).and_then(|p| out.get(p)))));
            if !forward {
                if let Some(start) = group_start(&out, k) {
                    let marker = out.remove(k);
                    out.insert(start, marker);
                    let _ = m;
                }
            }
        }
        k += 1;
    }

    let mut s = String::with_capacity(text.len());
    for t in &out {
        let w = match t {
            Tok::Num(n) => n.value.to_string(),
            Tok::Marker(m) => m.to_string(),
            Tok::Word(w) if w.is_empty() => continue,
            Tok::Word(w) => w.clone(),
            Tok::Other => "x".into(),
        };
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(&w);
    }
    (s, lost_reference)
}

/// Whether the 1, 2 or 3 of the numbered book at `family` may be said after
/// its name. Looser than [`number_after_name`]: the chapter may still be in
/// two parts here ("ഇരുപത്തി മൂന്നാം").
fn has_number_after(words: &[String], toks: &[Tok], family: usize) -> bool {
    let title = |k: usize| matches!(toks.get(k), Some(Tok::Word(w)) if w == "letter" || w == "book");
    let mut at = family + 1;
    let mut titled = false;
    while title(at) || matches!(toks.get(at), Some(Tok::Word(w)) if w.is_empty()) {
        titled |= title(at);
        at += 1;
    }
    // "ദിനവൃത്താന്തം ഒന്ന് ഒന്ന്" alone does not say which book.
    let goes_on = titled
        || matches!(toks.get(at + 2), Some(Tok::Num(_) | Tok::Marker("chapter")))
        || (matches!(toks.get(at + 2), Some(Tok::Marker(_))) && matches!(toks.get(at + 3), Some(Tok::Num(_))));
    let number = (goes_on && matches!(toks.get(at + 1), Some(Tok::Num(_))))
        || words.get(at + 1).is_some_and(|w| compound_prefix(w, &Tok::Other).is_some());
    matches!(toks.get(at), Some(Tok::Num(n)) if (1..=3).contains(&n.value)) && (title(at + 1) || number)
}

/// The number of a numbered book said after its name, when it is not the
/// chapter: "കൊരിന്ത്യർ [ലേഖനം] രണ്ട് മൂന്നാം അദ്ധ്യായം" and "… രണ്ടിന്റെ
/// മൂന്നിന്റെ ആറ്" are 2 Corinthians 3. `family` is the place of the name.
/// Gives the number and the place after it (and after a title word).
/// "കൊരിന്ത്യർ ഒന്ന് അഞ്ച്" stays chapter 1, verse 5.
fn number_after_name(toks: &[Tok], family: usize) -> Option<(u32, usize)> {
    let Some(Tok::Word(name)) = toks.get(family) else { return None };
    if !is_family(name) {
        return None;
    }
    // "ഒന്നാം കൊരിന്ത്യർ …": already numbered.
    let numbered = family > 0
        && match &toks[family - 1] {
            Tok::Num(n) => (1..=3).contains(&n.value),
            Tok::Word(w) => matches!(w.as_str(), "one" | "two" | "three" | "first" | "second" | "third"),
            _ => false,
        };
    if numbered {
        return None;
    }
    let mut titled = false;
    let mut at = family + 1;
    while let Some(Tok::Word(w)) = toks.get(at) {
        match w.as_str() {
            "" => {}
            "letter" | "book" => titled = true,
            _ => return None,
        }
        at += 1;
    }
    let num = |k: usize| match toks.get(k) {
        Some(Tok::Num(n)) => Some(*n),
        _ => None,
    };
    let n = num(at).filter(|n| (1..=3).contains(&n.value) && !n.and)?;
    let title_next = matches!(toks.get(at + 1), Some(Tok::Word(w)) if w == "letter" || (w == "book" && !is_letter_family(name)));
    if title_next {
        return (n.ordinal || num(at + 2).is_some()).then_some((n.value, at + 2));
    }
    let chapter = num(at + 1).filter(|c| !c.and)?;
    let is_verse = |k: usize| matches!(toks.get(k), Some(Tok::Marker(m)) if m.starts_with("verse"));
    let is_chapter = |k: usize| toks.get(k) == Some(&Tok::Marker("chapter"));
    let own_number = if is_chapter(at + 1 + 1) {
        true
    } else if let Some(verse) = num(at + 2) {
        // "ഒന്ന് അഞ്ച് ആറ് വാക്യങ്ങൾ" is 1:5-6. "John 3 16 17" is the gospel.
        let range = !chapter.of && verse.value == chapter.value + 1 && toks.get(at + 3) == Some(&Tok::Marker("verses"));
        !range && (titled || name != "john")
    } else if is_verse(at + 2) {
        // "ഒന്ന് അഞ്ച് വാക്യം മൂന്ന്": 5, verse 3.
        !chapter.ordinal && num(at + 3).is_some_and(|v| !v.ordinal) && (titled || name != "john")
    } else {
        // "കൊരിന്ത്യർ ലേഖനം രണ്ടിന്റെ മൂന്ന്" and nothing more yet.
        titled
    };
    let full = format!("{} {name}", n.value);
    let exists = crate::books::BOOKS
        .iter()
        .any(|b| b.name.eq_ignore_ascii_case(&full) && chapter.value <= u32::from(b.chapters));
    (own_number && exists).then_some((n.value, at + 1))
}

/// Whether the number at `i` belongs to the book after it: "ഒന്നാം/രണ്ടാം/മൂന്നാം"
/// of a numbered book, or a psalm's ("നാല്പത്തിയേഴാം സങ്കീർത്തനം").
fn starts_numbered_name(toks: &[Tok], i: usize) -> bool {
    match (&toks[i], toks.get(i + 1)) {
        (Tok::Num(n), Some(Tok::Word(w))) if !n.and => ((1..=3).contains(&n.value) && is_family(w)) || (n.ordinal && w == "psalms"),
        _ => false,
    }
}

fn is_family(w: &str) -> bool {
    matches!(w, "samuel" | "kings" | "chronicles" | "corinthians" | "thessalonians" | "timothy" | "peter" | "john")
}

/// The numbered books that are letters.
fn is_letter_family(w: &str) -> bool {
    is_family(w) && !matches!(w, "samuel" | "kings" | "chronicles")
}

/// A tens word ("ഇരുപത്", "ഇരുപത്തി") or hundred word ("നൂറ്റി") that
/// combines with the next number: (value, the next number must be below).
fn compound_prefix(word: &str, tok: &Tok) -> Option<(u32, u32)> {
    // "ഇരുപതിന്റെ മൂന്ന്" is verse 3 of chapter 20, not 23.
    if word.ends_with("ന്റെ") {
        return None;
    }
    if let Tok::Num(n) = tok {
        if n.english {
            return None;
        }
        if !n.ordinal && !n.and && n.value % 10 == 0 && (20..=90).contains(&n.value) {
            return Some((n.value, 10));
        }
        if !n.ordinal && n.value == 100 {
            return Some((100, 77));
        }
        return None;
    }
    let w = norm(word);
    let w = w
        .strip_suffix('\u{0D3F}')
        .or_else(|| w.strip_suffix("\u{0D3F}യ"))
        .or_else(|| w.strip_suffix('\u{0D41}'))?;
    if w == "നൂറ്റ" {
        return Some((100, 77));
    }
    if let Some((t, _, _)) = TENS.iter().find(|(_, _, p)| p.contains(&w)) {
        return Some((*t, 10));
    }
    // "നൂറ്റിമുപ്പത്തി ഒൻപത്"
    if !w.starts_with("നൂറ്റ") {
        return None;
    }
    TENS.iter()
        .find(|(_, _, p)| p.iter().any(|p| join("നൂറ്റ", p).iter().any(|j| j == w)))
        .map(|(t, _, _)| (100 + *t, 10))
}

/// Whether the chapter word at `i` belongs to the number after it, the English
/// way: "യോഹന്നാൻ അദ്ധ്യായം മൂന്ന് വാക്യം പതിനാറ്". It needs a book right before it.
/// In "യോഹന്നാൻ അദ്ധ്യായം അഞ്ച് വാക്യം" the chapter's number was lost.
fn chapter_word_first(toks: &[Tok], i: usize) -> bool {
    let name_end = |mut k: usize| {
        while k > 0 && matches!(&toks[k - 1], Tok::Word(w) if matches!(w.as_str(), "" | "gospel" | "letter" | "book")) {
            k -= 1;
        }
        k
    };
    let mut k = name_end(i);
    // "കൊരിന്ത്യർ ഒന്നാം ലേഖനം അദ്ധ്യായം മൂന്ന്"
    if k > 0 && matches!(&toks[k - 1], Tok::Num(n) if (1..=3).contains(&n.value)) {
        k = name_end(k - 1);
    }
    let numbered = matches!(toks.get(i + 1), Some(Tok::Num(n)) if !n.ordinal && !n.and);
    let only_verse = matches!(toks.get(i + 2), Some(Tok::Marker(_))) && !matches!(toks.get(i + 3), Some(Tok::Num(_)));
    numbered && !only_verse && k > 0 && is_book_name(&toks[k - 1])
}

/// Whether a round number at `i` and the small one after it are chapter and
/// verse: "യോഹന്നാൻ ഇരുപത് ഒന്ന്" is John 20:1, since 21 is "ഇരുപത്തൊന്ന്". Not when
/// a chapter word or another number shows that they are one number after all.
fn chapter_and_verse(toks: &[Tok], i: usize) -> bool {
    let (Tok::Num(tens), Some(Tok::Num(unit))) = (&toks[i], toks.get(i + 1)) else { return false };
    let after_book = i > 0 && is_book_name(&toks[i - 1]);
    if !after_book || unit.of || unit.value == 0 {
        return false;
    }
    // Psalm 100 has five verses; "നൂറ് ഇരുപത്" is 120.
    if tens.value >= 100 && (toks[i - 1] != Tok::Word("psalms".into()) || unit.value > 5) {
        return false;
    }
    match toks.get(i + 2) {
        Some(Tok::Num(_)) | Some(Tok::Marker("chapter")) => false,
        // "ഇരുപത് എട്ട് മുതൽ ഒൻപത്" is 20:8-9.
        Some(Tok::Word(w)) if w == "to" || w == "and" => {
            matches!(toks.get(i + 3), Some(Tok::Num(end)) if end.value > unit.value)
        }
        _ => true,
    }
}

/// Start of the number group that ends right before `marker`: one number,
/// or numbers joined by "to" / "and" / "-". `None` if no number precedes.
fn group_start(t: &[Tok], marker: usize) -> Option<usize> {
    let is_num = |i: usize| matches!(t.get(i), Some(Tok::Num(_)));
    let is_join = |i: usize| matches!(t.get(i), Some(Tok::Word(w)) if w == "to" || w == "and" || w == "-");
    let mut start = marker.checked_sub(1)?;
    if !is_num(start) {
        return None;
    }
    while start >= 2 && is_join(start - 1) && is_num(start - 2) {
        start -= 2;
    }
    Some(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Live sermon 2026-12-30.
    #[test]
    fn short_requests_as_the_quick_engine_writes_them() {
        for (said, verse) in [
            ("അരി മുപ്പത്തി ഒന്നാമത്തെ വാക്കിന്ന് വായിച്ചോട്ടെ", Some(31)),
            ("ആൻഡി അതിന്റെ മൂന്നാമത്തെ വാക്ക് ഒന്ന് വായിച്ചാട്ടെ", Some(3)),
            ("ഇരുപത്തി ഒമ്പതാമത്തെ ആ ഇരുപത്തി എട്ടാമത്തെ വാക്കിയൊന്ന് വായിച്ചാട്ടെ", Some(28)),
            ("അടുത്ത വാക്യം മൂന്നാമത്തെ വാക്യം ഒന്ന് വായിച്ചാട്ടെ", Some(3)),
            ("അഞ്ച് മൂന്നാം വാക്യം", None),
            ("രണ്ടായിരത്തി ഇരുപത്തി ഏഴിൽ വചനത്തിൽ നമ്മൾ", None),
            ("രണ്ടാമത്തെ വാക്ക് എനിക്കറിയില്ല", None),
        ] {
            assert_eq!(bare_verse_number(said), verse, "{said}");
        }
        for next in ["അടുത്ത അടുത്ത വാക്കിയൊന്ന് വാചാടാണ്ടി", "അടുത്ത ഒരു വാക്യൊന്ന് വായിച്ചാട്ടെ", "അപ്പോൾ അടുത്ത വാക്ക് വായിച്ചേ"] {
            assert!(asks_for_next_verse(next), "{next}");
        }
        assert!(!asks_for_next_verse("അടുത്ത വാക്ക് എനിക്കറിയില്ല"));
        // Only numbers: no reference was lost.
        assert!(!super::rewrite("കാരണം ഏഴ് ഏഴ് നാല്പത്തി ഒൻപത് നാല്പത്തി ഒൻപത്").1);
    }

    #[test]
    fn a_book_named_and_people_who_have_its_name() {
        assert_eq!(named_book("ഇനി ആവർത്തന പുസ്തകത്തിലേക്ക് വരാം"), Some(5));
        assert_eq!(named_book("യോഹന്നാൻ സ്നാപകൻ വന്നു"), None);
        assert_eq!(named_book("ആവർത്തന പുസ്തകം ഒന്നാം അധ്യായം"), None, "with its chapter");
        for (said, turns) in [
            ("നൂന്റെ മകൻ യോശുവയും യെഫുന്നയുടെ മകൻ കാലേബും വസ്ത്രം കീറി", false),
            ("യോശുവയുടെ പുസ്തകം നമ്മൾ വായിക്കുമ്പോൾ", true),
            ("യെശയ്യാവ് പറയുന്നു", true),
            ("നമുക്ക് നോക്കാം യോശുവ", true),
            ("ആവർത്തന പുസ്തകം", true),
        ] {
            assert_eq!(turns_to_other_book(said, "Numbers"), turns, "{said}");
        }
        assert!(!turns_to_other_book("സംഖ്യാപുസ്തകം", "Numbers"));
    }

    #[test]
    fn a_year_is_not_cut_in_two_when_carried_over() {
        let said = "രണ്ടായിരത്തി ഏഴിൽ രണ്ടായിരത്തി ഇരുപത്തി ഏഴിൽ വചനത്തിൽ നമ്മൾ വേരൂന്നണം ഹാലേലൂയ സ്തോത്രം ട്വൻറ്റി എയ്റ്റ്";
        assert!(carry_tail(said).is_none_or(|t| !t.contains("ഏഴിൽ")));
    }

    fn n(w: &str) -> Option<u32> {
        match_number(&norm(w)).map(|n| n.value)
    }

    #[test]
    fn numbers() {
        let cases = [
            ("ഒന്ന്", 1), ("ഒന്നാം", 1), ("രണ്ടാം", 2), ("മൂന്നാം", 3), ("മൂന്ന്", 3), ("നാലു", 4),
            ("നാലാം", 4), ("അഞ്ചാം", 5), ("ആറാം", 6), ("ഏഴു", 7), ("ഏഴാം", 7), ("എട്ടാം", 8),
            ("എട്ടും", 8), ("ഒമ്പതാം", 9), ("ഒൻപതാം", 9), ("പത്താം", 10), ("പത്ത്", 10),
            ("പതിനൊന്നാം", 11), ("പന്ത്രണ്ടാം", 12), ("പതിമൂന്നാം", 13), ("പതിനാലാം", 14),
            ("പതിനഞ്ചാം", 15), ("പതിനാറാം", 16), ("പതിനാറ്", 16), ("പതിനാറാമത്തെ", 16),
            ("പതിനേഴാം", 17), ("പതിനെട്ടാം", 18), ("പത്തൊമ്പതാം", 19), ("ഇരുപതാം", 20),
            ("ഇരുപത്", 20), ("ഇരുപത്തൊന്നാം", 21), ("ഇരുപത്തിയൊന്നാം", 21), ("ഇരുപത്തിരണ്ടാം", 22),
            ("ഇരുപത്തിമൂന്നാം", 23), ("ഇരുപത്തിമൂന്ന്", 23), ("ഇരുപത്തിനാലാം", 24),
            ("ഇരുപത്തഞ്ചാം", 25), ("ഇരുപത്തിയഞ്ചാം", 25), ("ഇരുപത്താറാം", 26), ("ഇരുപത്തിയാറാം", 26),
            ("ഇരുപത്തേഴാം", 27), ("ഇരുപത്തെട്ടാം", 28), ("ഇരുപത്തിയെട്ട്", 28),
            ("ഇരുപത്തൊമ്പതാം", 29), ("മുപ്പതാം", 30), ("മുപ്പത്തൊന്നാം", 31),
            ("മുപ്പത്തിമൂന്നാം", 33), ("നാല്പതാം", 40), ("നാൽപതാം", 40), ("നാല്പത്തൊന്ന്", 41),
            ("അമ്പതാം", 50), ("അൻപത്", 50), ("അറുപത്താറ്", 66), ("എഴുപതാം", 70),
            ("എൺപതാം", 80), ("തൊണ്ണൂറാം", 90), ("തൊണ്ണൂറ്റിയൊന്ന്", 91), ("നൂറാം", 100),
            ("നൂറ്റിയൊന്നാം", 101), ("നൂറ്റിപ്പത്തൊമ്പതാം", 119), ("നൂറ്റിപത്തൊമ്പത്", 119),
            ("നൂറ്റിയഞ്ചാം", 105), ("നൂറ്റമ്പതാം", 150), ("നൂറ്റിയമ്പത്", 150),
            ("16", 16), ("16-ാം", 16), ("൧൬", 16), ("3ൽ", 3), ("പതിനാറിൽ", 16),
        ];
        let mut bad = Vec::new();
        for (w, v) in cases {
            if n(w) != Some(v) {
                bad.push(format!("{w}: {:?} (want {v})", n(w)));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
        assert_eq!(n("സ്നേഹം"), None);
        assert_eq!(n("വാക്യം"), None);
    }

    #[test]
    fn books() {
        let cases = [
            ("യോഹന്നാൻ", "john"), ("യോഹന്നാന്റെ", "john"), ("യോഹന്നാനിൽ", "john"),
            ("റോമർ", "romans"), ("റോമരിൽ", "romans"), ("റോമർക്ക്", "romans"),
            ("സങ്കീർത്തനം", "psalms"), ("സങ്കീർത്തനങ്ങൾ", "psalms"), ("സങ്കീർത്തനത്തിൽ", "psalms"),
            ("മത്തായി", "matthew"), ("മത്തായിയിൽ", "matthew"), ("ലൂക്കോസ്", "luke"),
            ("ലേവ്യപുസ്തകം", "leviticus"), ("സദൃശവാക്യങ്ങൾ", "proverbs"),
            ("യെശയ്യാവ്", "isaiah"), ("യെശയ്യാവു", "isaiah"), ("വെളിപ്പാട്", "revelation"),
            ("കൊരിന്ത്യർ", "corinthians"), ("ഫിലിപ്പിയർക്ക്", "philippians"),
        ];
        for (w, en) in cases {
            assert_eq!(match_book(&norm(w)), Some(en), "{w}");
        }
        assert_eq!(match_book(&norm("സ്നേഹം")), None);
        assert_eq!(match_book(&norm("വാക്യം")), None);
    }

    #[test]
    fn rewrite() {
        let cases = [
            ("യോഹന്നാൻ മൂന്നാം അദ്ധ്യായം പതിനാറാം വാക്യം നമുക്ക് വായിക്കാം.",
             "john chapter 3 verse 16 x x"),
            ("ഒന്നാം കൊരിന്ത്യർ പതിമൂന്നാം അദ്ധ്യായം നാലു മുതൽ ഏഴു വരെയുള്ള വാക്യങ്ങൾ.",
             "1 corinthians chapter 13 verses 4 to 7"),
            ("എഫെസ്യർ രണ്ടാം അദ്ധ്യായം എട്ടും ഒമ്പതും വാക്യങ്ങൾ.",
             "ephesians chapter 2 verses 8 and 9"),
            ("കൊരിന്ത്യർക്ക് എഴുതിയ ഒന്നാം ലേഖനം പതിമൂന്നാം അദ്ധ്യായം",
             "1 corinthians chapter 13"),
            ("സങ്കീർത്തനം ഇരുപത്തി മൂന്നാം അദ്ധ്യായം", "psalms chapter 23"),
            ("യോഹന്നാൻ 3:16", "john 3 : 16"),
            // English said inside Malayalam speech, written in Malayalam letters.
            ("ജോൺ ത്രീ സിക്സ്റ്റീൻ", "john three sixteen"),
            ("നമുക്ക് റോമൻസ് ചാപ്റ്റർ എയ്റ്റ് വേഴ്സ് ട്വന്റി എയ്റ്റ് വായിക്കാം",
             "x romans chapter 8 verse 28 x"),
            ("ഫസ്റ്റ് കൊരിന്ത്യൻസ് തേർട്ടീൻ", "first corinthians thirteen"),
            ("സാം ട്വന്റി ത്രീ", "psalms twenty three"),
            // What IndicConformer actually wrote for the test sermon.
            ("യോഹൻാൻ മൂന്നാം അധ്യായം പതിനാറാം വാക്യം", "john chapter 3 verse 16"),
            ("റോമരെട്ടാം അത്യായം ഇരുപത്തെട്ടാം വാക്യം", "romans chapter 8 verse 28"),
            ("ഒന്നാം കുരിന്ന്ത്യ പതിമൂന്നാം അധ്യായം നാാല മുതൽ ഏഴ് വരെയുള്ള വാക്യങ്ങൾ",
             "1 corinthians chapter 13 verses 4 to 7"),
            ("യഏശിയാവ് നാൽപ്പതാം അദ്ധ്യായ മുപ്പത്തൊന്നാം വാക്യം", "isaiah chapter 40 verse 31"),
            ("രണ്ടാം തിമധേോസ് മൂന്നാം അധ്യായം പതിനാറാം വാക്യം", "2 timothy chapter 3 verse 16"),
        ];
        for (ml, en) in cases {
            assert_eq!(to_english(ml), en, "{ml}");
        }
    }
}

/// A chapter and verse heard without a book ("…സുവിശേഷം ആറാം അധ്യായം
/// നാല്പത്തിയാറാം വാക്യം", the book name lost). `gospel` is set when the
/// speaker said "gospel", so the book is one of the four gospels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bookless {
    pub chapter: u16,
    pub verse: u16,
    pub gospel: bool,
}

/// The chapter and verse of a reference whose book name was lost, if the
/// text has one. Only "<chapter> അധ്യായം … <verse> വാക്യം" counts: both
/// numbers with their words, so ordinary numbers in a sermon never match.
/// The caller must only use this when no complete reference was found.
pub fn bookless_reference(text: &str) -> Option<Bookless> {
    if !has_malayalam(text) {
        return None;
    }
    let (english, lost) = rewrite(text);
    if let Some(b) = bookless_in(&english).or_else(|| bookless_of(text)) {
        return Some(b);
    }
    if !lost {
        return None;
    }
    // A misheard book word ("ബിസിനസ് സുവിശേഷം …") makes the finder drop
    // the whole reference. Without the words it could not read, the
    // chapter and verse remain.
    let (words, toks) = plain_words(text);
    // "ഒന്ന് ഒന്ന് വായിച്ച്" (please read) is no number.
    let please = |i: usize| {
        let next = (i..toks.len()).find(|&k| !matches!(&toks[k], Tok::Num(n) if n.value == 1 && !n.ordinal));
        next.is_some_and(|k| k > i && asks_to_read(words.get(k)))
    };
    let kept: Vec<&str> = (0..words.len())
        // "ഇരുപത്തി രണ്ടാം" keeps its first part.
        .filter(|&i| (toks[i] != Tok::Other || compound_prefix(&words[i], &toks[i]).is_some()) && !please(i))
        .map(|i| words[i].as_str())
        .collect();
    bookless_in(&rewrite(&kept.join(" ")).0)
}

/// The short way, without the book: "ഒന്നിന്റെ എട്ടിൽ" (in 1's 8, = 1:8),
/// also stammered "ഒന്നിന്റെ ഒന്നിന്റെ എട്ടിൽ" (real sermon on Job,
/// 2026-12-30: Job 1:8 missed). Only with "-ൽ" (in) or "വാക്യം" after the
/// verse, so that a count in passing is no reference.
fn bookless_of(text: &str) -> Option<Bookless> {
    let (mut words, mut toks) = plain_words(text);
    join_split_numbers(&mut words, &mut toks);
    for i in 0..toks.len() {
        let Tok::Num(c) = &toks[i] else { continue };
        if !c.of || c.ordinal {
            continue;
        }
        let mut j = i + 1;
        // The same "-ന്റെ" number said twice.
        while matches!(toks.get(j), Some(Tok::Num(n)) if n.of && n.value == c.value) {
            j += 1;
        }
        let Some(Tok::Num(v)) = toks.get(j) else { continue };
        let in_it = words[j].ends_with("ില്") || words[j].ends_with("ത്തില്");
        let verse_word = matches!(toks.get(j + 1), Some(Tok::Marker(m)) if m.starts_with("verse"));
        if v.of || !(in_it || verse_word) || !(1..=150).contains(&c.value) || !(1..=176).contains(&v.value) {
            continue;
        }
        // "… <name> ഒന്നിന്റെ എട്ടിൽ": a book was heard, not bookless.
        if i > 0 && is_book_name(&toks[i - 1]) {
            return None;
        }
        return Some(Bookless { chapter: u16::try_from(c.value).ok()?, verse: u16::try_from(v.value).ok()?, gospel: false });
    }
    None
}

fn bookless_in(english: &str) -> Option<Bookless> {
    let t: Vec<&str> = english.split_whitespace().collect();
    let num = |s: &str| s.parse::<u16>().ok().filter(|n| (1..=176).contains(n));
    for i in 0..t.len() {
        if t[i] != "chapter" {
            continue;
        }
        let Some(chapter) = t.get(i + 1).and_then(|s| num(s)) else {
            continue;
        };
        let Some(verse) = (t.get(i + 2) == Some(&"verse"))
            .then(|| t.get(i + 3).and_then(|s| num(s)))
            .flatten()
        else {
            continue;
        };
        // Words just before "chapter": a book name means the book WAS
        // heard (the reference failed for another reason): not bookless.
        let before: Vec<&str> = t[i.saturating_sub(2)..i].to_vec();
        let gospel = before.last() == Some(&"gospel");
        let named = before
            .iter()
            .any(|w| !matches!(*w, "x" | "gospel" | "book" | "the" | "of" | "and"));
        if named {
            return None;
        }
        return Some(Bookless {
            chapter,
            verse,
            gospel,
        });
    }
    None
}

/// How much of a Bible verse's wording appears in what was said, from 0
/// to 1. Compares sound outlines (see [`skeleton`]) in runs of three, so
/// modern speech still matches the 1910 wording ("എന്ന്" / "എന്നു",
/// "വിളിക്കുകയും" / "വിളിക്കയും") and words run together still count.
pub fn verse_text_score(spoken: &str, verse: &str) -> f64 {
    let a = trigrams(spoken);
    let b = trigrams(verse);
    let total: usize = b.values().sum();
    if total == 0 {
        return 0.0;
    }
    let common: usize = b
        .iter()
        .map(|(g, n)| (*n).min(a.get(g).copied().unwrap_or(0)))
        .sum();
    #[expect(clippy::cast_precision_loss, reason = "small counts")]
    let score = common as f64 / total as f64;
    score
}

/// Number of sound-outline runs a verse has; a short verse matches too
/// easily to be told apart by its words.
pub fn verse_text_size(verse: &str) -> usize {
    trigrams(verse).values().sum()
}

/// The sounds of a text without its spaces and most of its vowels.
pub fn outline(text: &str) -> Vec<char> {
    let words: Vec<&str> = text.split(|c: char| !(is_ml(c) || c.is_alphanumeric())).filter(|w| !w.is_empty()).collect();
    let blessing = trinity_blessing(&words);
    words
        .iter()
        .enumerate()
        .filter(|(i, _)| !blessing.contains(i))
        .flat_map(|(_, w)| skeleton(w))
        .collect()
}

/// The words of "പിതാവിന്റെയും പുത്രന്റെയും പരിശുദ്ധാത്മാവിന്റെയും നാമത്തിൽ"
/// (in the name of the Father, the Son and the Holy Spirit), said to open
/// and close prayers and sermons: it is no reading of Matthew 28:19 unless
/// "സ്നാനം" (baptizing) follows. Real sermons (2026-12-30): Matthew 28:19
/// shown at the opening and the closing prayer of a Bible study.
fn trinity_blessing(words: &[&str]) -> Vec<usize> {
    let stem = |i: usize, s: &str| words.get(i).is_some_and(|w| norm(w).starts_with(s));
    let mut out = Vec::new();
    for i in 0..words.len() {
        if stem(i, "പിതാവി") && stem(i + 1, "പുത്ര") && stem(i + 2, "പരിശുദ്ധാത്മാവി") {
            let name = stem(i + 3, "നാമ");
            let end = i + 3 + usize::from(name);
            if !stem(end, "സ്നാന") {
                out.extend(i..end);
            }
        }
    }
    out
}

fn trigrams(text: &str) -> HashMap<[char; 3], usize> {
    trigrams_of(&outline(text))
}

fn trigrams_of(s: &[char]) -> HashMap<[char; 3], usize> {
    let mut out = HashMap::new();
    for w in s.windows(3) {
        *out.entry([w[0], w[1], w[2]]).or_insert(0) += 1;
    }
    out
}

/// A verse found by [`VerseIndex::find`] from its wording alone.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteMatch {
    pub book: i32,
    pub chapter: i32,
    pub verse: i32,
    /// Share of what was said that is in this verse (0-1).
    pub spoken_share: f64,
    /// Share of the verse that was said (0-1).
    pub verse_share: f64,
}

/// The whole Malayalam Bible by sound outline, to recognise a verse that is
/// read out with no reference ("എന്റെ ഈ വചനങ്ങളെ കേട്ടു ചെയ്യുന്നവൻ…").
///
pub struct VerseIndex {
    refs: Vec<(i32, i32, i32)>,
    /// The last sounds of every verse.
    endings: Vec<Box<[char]>>,
    /// How many sounds every verse has.
    lengths: Vec<u32>,
    sizes: Vec<u32>,
    postings: HashMap<[char; 3], Vec<(u32, u16)>>,
}

/// Fewest sound-outline runs a sentence needs before it is looked up.
const QUOTE_MIN_SPOKEN: usize = 20;
/// The same when the verse number is known.
const NUMBERED_MIN_SPOKEN: usize = 14;
/// How many sounds of a verse's end tell that it was read to the end.
const ENDING: usize = 12;
/// The same in the chapter the sermon is about.
const PASSAGE_MIN_SPOKEN: usize = 12;
/// The same for the verse after the one being read.
const NEXT_MIN_SPOKEN: usize = 12;

impl VerseIndex {
    /// Builds the index from (book, chapter, verse, text) of every verse.
    pub fn new<I, S>(verses: I) -> Self
    where
        I: IntoIterator<Item = (i32, i32, i32, S)>,
        S: AsRef<str>,
    {
        let mut refs = Vec::new();
        let (mut endings, mut lengths) = (Vec::new(), Vec::new());
        let mut sizes = Vec::new();
        let mut postings: HashMap<[char; 3], Vec<(u32, u16)>> = HashMap::new();
        for (book, chapter, verse, text) in verses {
            let grams = trigrams(text.as_ref());
            let Ok(id) = u32::try_from(refs.len()) else { break };
            refs.push((book, chapter, verse));
            let sounds = outline(text.as_ref());
            lengths.push(u32::try_from(sounds.len()).unwrap_or(u32::MAX));
            endings.push(sounds[sounds.len().saturating_sub(ENDING)..].into());
            let size: usize = grams.values().sum();
            sizes.push(u32::try_from(size).unwrap_or(u32::MAX));
            for (g, n) in grams {
                postings
                    .entry(g)
                    .or_default()
                    .push((id, u16::try_from(n).unwrap_or(u16::MAX)));
            }
        }
        Self { refs, endings, lengths, sizes, postings }
    }

    pub fn len(&self) -> usize {
        self.refs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.refs.is_empty()
    }

    /// The two best verses for `spoken` by how much of it they contain, and
    /// how many sound-outline runs `spoken` has.
    /// With `verse`, only verses of that number compete.
    pub fn best_two(&self, spoken: &str, verse: Option<i32>) -> (usize, Option<QuoteMatch>, Option<QuoteMatch>) {
        self.rank(spoken, verse, if verse.is_some() { NUMBERED_MIN_SPOKEN } else { QUOTE_MIN_SPOKEN })
    }

    fn rank(&self, spoken: &str, verse: Option<i32>, min: usize) -> (usize, Option<QuoteMatch>, Option<QuoteMatch>) {
        let a = trigrams(spoken);
        let n: usize = a.values().sum();
        if n < min {
            return (n, None, None);
        }
        let mut shared = vec![0u32; self.refs.len()];
        for (g, &k) in &a {
            for &(id, c) in self.postings.get(g).into_iter().flatten() {
                shared[id as usize] += u32::from(c).min(u32::try_from(k).unwrap_or(u32::MAX));
            }
        }
        // Most shared runs first; on a tie the shorter verse.
        let better = |x: usize, y: usize| (shared[x], self.sizes[y]) > (shared[y], self.sizes[x]);
        let (mut first, mut second): (Option<usize>, Option<usize>) = (None, None);
        for id in 0..shared.len() {
            if shared[id] == 0 || verse.is_some_and(|v| v != self.refs[id].2) {
                continue;
            }
            if first.is_none_or(|f| better(id, f)) {
                second = first;
                first = Some(id);
            } else if second.is_none_or(|x| better(id, x)) {
                second = Some(id);
            }
        }
        #[expect(clippy::cast_precision_loss, reason = "small counts")]
        let make = |id: usize| {
            let (book, chapter, verse) = self.refs[id];
            QuoteMatch {
                book,
                chapter,
                verse,
                spoken_share: f64::from(shared[id]) / n as f64,
                verse_share: f64::from(shared[id]) / f64::from(self.sizes[id].max(1)),
            }
        };
        (n, first.map(make), second.map(make))
    }

    /// The verse after `current`, when `spoken` fits it about as well as
    /// `found`, a verse from elsewhere.
    pub fn next_if_alike(&self, spoken: &str, current: (i32, i32, i32), found: &QuoteMatch) -> Option<QuoteMatch> {
        let at = self.refs.iter().position(|r| *r == current)?;
        let next = *self.refs.get(at + 1).filter(|r| r.0 == current.0)?;
        let other = self.refs.iter().position(|r| *r == (found.book, found.chapter, found.verse))?;
        if other == at + 1 {
            return None;
        }
        let a = trigrams(spoken);
        let n: usize = a.values().sum();
        let in_next = self.shared_with(&a, at + 1);
        #[expect(clippy::cast_precision_loss, reason = "small counts")]
        (in_next as f64 >= 0.7 * self.shared_with(&a, other) as f64 && in_next > 0).then(|| QuoteMatch {
            book: next.0,
            chapter: next.1,
            verse: next.2,
            spoken_share: in_next as f64 / n as f64,
            verse_share: in_next as f64 / f64::from(self.sizes[at + 1].max(1)),
        })
    }

    /// How many sound-outline runs of `a` are in verse number `id`.
    fn shared_with(&self, a: &HashMap<[char; 3], usize>, id: usize) -> usize {
        a.iter()
            .filter_map(|(g, &k)| {
                let list = self.postings.get(g)?;
                let i = list.binary_search_by_key(&id, |p| p.0 as usize).ok()?;
                Some(k.min(usize::from(list[i].1)))
            })
            .sum()
    }

    /// Whether `spoken` is the start of the verse after `current`, which was
    /// just shown. Someone reading on is expected there, so fewer words do
    /// than for a verse out of nowhere; they must still fit that verse best
    /// in the whole Bible and clearly not be more of the current one.
    pub fn find_next(&self, spoken: &str, current: (i32, i32, i32)) -> Option<QuoteMatch> {
        let at = self.refs.iter().position(|r| *r == current)?;
        let next = *self.refs.get(at + 1).filter(|r| r.0 == current.0)?;
        let a = trigrams(spoken);
        let n: usize = a.values().sum();
        if n < NEXT_MIN_SPOKEN {
            return None;
        }
        let (in_next, in_current) = (self.shared_with(&a, at + 1), self.shared_with(&a, at));
        #[expect(clippy::cast_precision_loss, reason = "small counts")]
        let (said, said_current, verse_share) = (
            in_next as f64 / n as f64,
            in_current as f64 / n as f64,
            in_next as f64 / f64::from(self.sizes[at + 1].max(1)),
        );
        if said < 0.7 || said - said_current < 0.3 {
            return None;
        }
        let (_, best, _) = self.rank(spoken, None, NEXT_MIN_SPOKEN);
        if best?.spoken_share > said {
            return None;
        }
        Some(QuoteMatch { book: next.0, chapter: next.1, verse: next.2, spoken_share: said, verse_share })
    }

    /// The verse being read out in `spoken`, only when the match is clear:
    /// most of what was said is in it and it is well ahead of any other
    /// verse. Returns `None` for ordinary talk.
    ///
    /// The limits come from 691 lines of live tests and 5,600 simulated
    /// readings (partly read, with misheard letters): no wrong verse.
    pub fn find(&self, spoken: &str) -> Option<QuoteMatch> {
        let (_, first, second) = self.best_two(spoken, None);
        let m = first?;
        let ahead = m.spoken_share - second.map_or(0.0, |s| s.spoken_share);
        (m.spoken_share >= 0.55 && m.verse_share >= 0.25 && ahead >= 0.2).then_some(m)
    }

    /// Where in `spoken` (an [`outline`]) the reading of `verse` ends, if it
    /// has been read to its last words. Previews mishear, so the ending may
    /// differ a little; most of the verse must have been said before it.
    pub fn read_to_the_end(&self, spoken: &[char], verse: (i32, i32, i32)) -> Option<usize> {
        let id = self.refs.iter().position(|r| *r == verse)?;
        let (ending, length) = (&self.endings[id], self.lengths[id] as usize);
        if ending.len() < 5 {
            return None;
        }
        let allowed = ending.len() * 3 / 10;
        // Edit distance of the ending to every stretch of what was said.
        let mut row: Vec<usize> = (0..=ending.len()).collect();
        let mut best: Option<(usize, usize)> = None;
        for (at, &c) in spoken.iter().enumerate() {
            let mut diagonal = row[0];
            for (j, &e) in ending.iter().enumerate() {
                let up = row[j + 1];
                row[j + 1] = (diagonal + usize::from(c != e)).min(up + 1).min(row[j] + 1);
                diagonal = up;
            }
            let wrong = row[ending.len()];
            let end = at + 1;
            if wrong > allowed || end * 10 < length * 6 || best.is_some_and(|(w, _)| wrong >= w) {
                continue;
            }
            let start = end.saturating_sub(length * 13 / 10);
            let said = self.shared_with(&trigrams_of(&spoken[start..end]), id);
            if said * 100 >= self.sizes[id] as usize * 50 {
                best = Some((wrong, end));
            }
        }
        best.map(|(_, end)| end)
    }

    /// Whether the Bible has this verse.
    pub fn contains(&self, verse: (i32, i32, i32)) -> bool {
        self.refs.contains(&verse)
    }

    /// Which of `chapters` have a verse that [`Self::find_in_chapter`] could
    /// find in `spoken` or in some words of it. A quick look, to leave out
    /// the others.
    pub fn may_hold(&self, spoken: &str, chapters: impl Iterator<Item = (i32, i32)>) -> Vec<(i32, i32)> {
        let a = trigrams(spoken);
        chapters
            .filter(|&(book, chapter)| {
                let in_chapter = |r: &(i32, i32, i32)| (r.0, r.1) == (book, chapter);
                let start = self.refs.iter().position(in_chapter).unwrap_or(self.refs.len());
                (start..self.refs.len()).take_while(|&id| in_chapter(&self.refs[id])).any(|id| {
                    let shared = self.shared_with(&a, id);
                    shared * 2 >= PASSAGE_MIN_SPOKEN && shared * 4 >= self.sizes[id] as usize
                })
            })
            .collect()
    }

    /// Like [`Self::find`] for the chapter the sermon is about: fewer words
    /// do, because only its verses compete. The words must still be nearly
    /// all in the verse, and no verse elsewhere may fit clearly better.
    pub fn find_in_chapter(&self, spoken: &str, (book, chapter): (i32, i32), number: Option<i32>) -> Option<QuoteMatch> {
        let a = trigrams(spoken);
        let n: usize = a.values().sum();
        if n < PASSAGE_MIN_SPOKEN {
            return None;
        }
        let in_chapter = |r: &(i32, i32, i32)| (r.0, r.1) == (book, chapter);
        let start = self.refs.iter().position(in_chapter)?;
        let mut fits: Vec<(usize, usize)> = (start..self.refs.len())
            .take_while(|&id| in_chapter(&self.refs[id]))
            .map(|id| (self.shared_with(&a, id), id))
            .collect();
        fits.sort_unstable_by(|x, y| y.cmp(x));
        let &(shared, id) = fits.first()?;
        let second = fits.get(1).map_or(0, |f| f.0);
        #[expect(clippy::cast_precision_loss, reason = "small counts")]
        let (said, other, verse_share) =
            (shared as f64 / n as f64, second as f64 / n as f64, shared as f64 / f64::from(self.sizes[id].max(1)));
        let verse = self.refs[id].2;
        // A short verse said nearly whole may have other words around it.
        let enough = if number == Some(verse) || verse_share >= 0.55 { 0.5 } else { 0.6 };
        // Few words are often everyday ones ("എന്നു പറയുന്നതു എന്തു").
        let part = if n < 20 { 0.33 } else { 0.25 };
        if said < enough || said - other < 0.25 || verse_share < part {
            return None;
        }
        let (_, best, _) = self.rank(spoken, None, PASSAGE_MIN_SPOKEN);
        best.is_none_or(|b| b.spoken_share - said <= 0.05)
            .then_some(QuoteMatch { book, chapter, verse, spoken_share: said, verse_share })
    }

    /// Like [`Self::find`] when a verse number was just heard ("verse 24",
    /// its book or chapter lost): only verses of that number compete, which
    /// tells apart verses that begin alike (Matthew 7:24 and 7:26).
    pub fn find_numbered(&self, spoken: &str, verse: i32) -> Option<QuoteMatch> {
        let (_, first, second) = self.best_two(spoken, Some(verse));
        let m = first?;
        let ahead = m.spoken_share - second.map_or(0.0, |s| s.spoken_share);
        if m.spoken_share < 0.6 || m.verse_share < 0.25 || ahead < 0.2 {
            return None;
        }
        // Not when another verse that fits clearly better was read instead.
        let (_, any, _) = self.best_two(spoken, None);
        any.is_none_or(|a| a.spoken_share - m.spoken_share <= 0.1).then_some(m)
    }
}

/// The last verse number said ("ഇരുപത്തിനാലാം വാക്യം" is 24), with or
/// without a book and chapter.
pub fn spoken_verse_number(text: &str) -> Option<i32> {
    let (english, _) = rewrite(text);
    let t: Vec<&str> = english.split_whitespace().collect();
    t.windows(2).rev().find(|w| w[0] == "verse").and_then(|w| w[1].parse().ok())
}

/// Whether a numbered book is meant whose name is missing: "ഒന്നാം ലേഖനം"
/// ("the first letter").
pub fn names_numbered_title(text: &str) -> bool {
    let toks: Vec<Tok> = split(text).iter().flat_map(|w| classify(w)).map(|(_, t)| t).collect();
    toks.windows(2).any(|w| {
        matches!(w, [Tok::Num(n), Tok::Word(t)] if (1..=3).contains(&n.value) && matches!(t.as_str(), "letter" | "book"))
    })
}

/// Whether the text names a book other than `book` (its English name):
/// "യോഹന്നാൻ എഴുതിയ ഒന്നാം ലേഖനം".
pub fn names_other_book(text: &str, book: &str) -> bool {
    let book = book.to_ascii_lowercase();
    split(text)
        .iter()
        .flat_map(|w| classify(w))
        .any(|(_, t)| is_book_name(&t) && !matches!(&t, Tok::Word(w) if book.split(' ').any(|b| b == w)))
}

/// Whether the text turns to a book other than `book`. Many of their names are
/// also people: "യോശുവയും കാലേബും വസ്ത്രം കീറി" (Joshua and Caleb tore their
/// clothes) leaves the sermon where it is. Such a name counts with a title or
/// a number, at the end of the phrase, or as in "യെശയ്യാവ് പറയുന്നു" (Isaiah
/// says).
pub fn turns_to_other_book(text: &str, book: &str) -> bool {
    const SAYS: &[&str] = &["പറയ", "പറഞ്ഞ", "എഴുത", "പ്രവച", "പ്രവാച"];
    let book = book.to_ascii_lowercase();
    let (words, toks) = plain_words(text);
    (0..toks.len()).any(|i| {
        let other = is_book_name(&toks[i]) && !matches!(&toks[i], Tok::Word(w) if book.split(' ').any(|b| b == w));
        let number = |k: usize| matches!(toks.get(k), Some(Tok::Num(_)));
        other
            && (titled_book(&words, &toks, i).is_some()
                || i + 1 == toks.len()
                || (i > 0 && number(i - 1))
                || number(i + 1)
                || number(i + 2)
                || SAYS.iter().any(|s| words[i + 1].starts_with(s)))
    })
}

/// A verse number said with nothing else to go by: "മൂന്നാമത്തെ വാക്യം",
/// "നാലും അഞ്ചും വാക്യങ്ങൾ" (its first), "വാക്യം പന്ത്രണ്ട്". Of several, the
/// last one: it is the one to be read now. Not a count ("രണ്ട് വാക്യങ്ങൾ" is
/// two verses) and not when a book or a chapter is named, also as "അഞ്ചിന്റെ
/// മൂന്നാം വാക്യം" (of 5, the third verse): that is a reference of its own.
pub fn bare_verse_number(text: &str) -> Option<i32> {
    let (mut words, mut toks) = plain_words(text);
    join_split_numbers(&mut words, &mut toks);
    last_number_counts(&mut words, &mut toks);
    let is_verse = |t: Option<&Tok>| matches!(t, Some(Tok::Marker(m)) if m.starts_with("verse"));
    if toks.iter().any(|t| is_book_name(t) || matches!(t, Tok::Marker("chapter"))) {
        return None;
    }
    let mut meant = None;
    let mut at = 0;
    while at < toks.len() {
        let numbers: Vec<&MlNum> = toks[at..].iter().map_while(|t| if let Tok::Num(n) = t { Some(n) } else { None }).collect();
        if numbers.is_empty() {
            at += 1;
            continue;
        }
        let after = at + numbers.len();
        if is_verse(toks.get(after)) {
            let ok = match numbers.as_slice() {
                [n] => n.ordinal || (n.value > 10 && toks.get(after) == Some(&Tok::Marker("verse"))),
                [a, b] => (a.ordinal || a.and) && b.value > a.value,
                _ => false,
            };
            // "അഞ്ച് മൂന്നാം വാക്യം" names its chapter.
            if !ok && numbers.len() > 1 {
                return None;
            }
            if ok {
                meant = Some(numbers[0].value);
            }
        } else if at > 0 && is_verse(toks.get(at - 1)) && numbers.len() == 1 && !numbers[0].ordinal && numbers[0].value > 1 {
            // Not "… നാലാം വാക്യം രണ്ട് പേർ" (verse 4. Two people).
            if at < 2 || !matches!(toks[at - 2], Tok::Num(_)) {
                meant = Some(numbers[0].value);
            }
        }
        at = after;
    }
    i32::try_from(meant?).ok()
}

/// The book of a lost-book reference, read from another transcript of the
/// same speech (`other`): only when that transcript names a book itself and
/// gives the very same chapter and verse (and a gospel after "സുവിശേഷം").
pub fn rescued_book(lost: &Bookless, other: &str) -> Option<u8> {
    crate::detect(other)
        .into_iter()
        .filter(|d| d.source != crate::Source::Context)
        .map(|d| d.reference)
        .find(|r| {
            r.chapter == lost.chapter
                && r.verse_start == Some(lost.verse)
                && (!lost.gospel || (40..=43).contains(&r.book))
        })
        .map(|r| r.book)
}

/// What is said right before a chapter and verse without a book. It decides
/// whether they can belong to the book the sermon is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeadIn {
    /// The chapter comes first; a book name may have been cut off.
    Nothing,
    /// Ordinary speech: "ആയിരുന്നു ആറാം അധ്യായം" (it was. Chapter 6 ...), or
    /// "its": "അതിന്റെ അഞ്ചാം അധ്യായം".
    Speech,
    /// Some word that sounds like no book.
    Unknown,
    /// Perhaps the name of a book that could not be made out.
    Unclear,
}

/// How a sentence or a phrase ends in Malayalam. No book name does.
const SPEECH_ENDINGS: &[&str] = &[
    "യിരുന്നു", "യിരുന്ന", "ുന്നു", "ുന്ന", "ുന്നത്", "ുന്നുണ്ട്", "ുകയാണ്", "ാണ്", "ാണു", "ട്ടെ", "ട്ടേ", "ില്ല", "ില്ലേ", "ുമ്പോൾ", "ിട്ട്",
    "ിട്ടുണ്ട്", "ുകയും", "ുവാൻ", "ണമേ", "ുണ്ട്", "ല്ലോ", "ാലോ", "ല്ലേ", "ച്ചു", "ിരിക്കും", "ാട്ടെ",
];
/// Words said between a sentence and a reference.
const FILLERS: &[&str] = &["ഹാലേലുയ്യ", "ഹാലേലൂയ", "ഹാലേലൂയ്യ", "ഹാലുലിയ", "ഹാലുലുയ", "ആമേൻ", "ആമീൻ", "പിന്നെ", "അവിടെ", "ഇവിടെ", "അപ്പോൾ", "അപ്പൊ", "നമുക്ക്"];
/// How the one who reads is spoken to: aunty, brother, sister, pastor ...
const ADDRESSED: &[&str] = &[
    "ആന്റി", "ആൻറ്റി", "ആൻഡി", "ആന്റീ", "ആൻഡ്രി", "അങ്കിൾ", "അച്ചാ", "അച്ചായാ", "അമ്മ", "അമ്മേ", "അമ്മച്ചി", "അമ്മാമ്മ", "ചേച്ചി", "ചേട്ടാ", "മോനെ", "മോനേ",
    "മോളെ", "മോളേ", "ബ്രദർ", "സിസ്റ്റർ", "പാസ്റ്റർ", "പാസ്റ്ററെ", "പാസ്റ്ററേ", "സഹോദരാ", "സഹോദരി",
];
/// A word this close to a book's name (percent unlike) may be that book.
const MAY_BE_BOOK: u32 = 45;

/// See [`LeadIn`]. `None` when no chapter is named.
pub fn lead_in(text: &str) -> Option<LeadIn> {
    let (words, toks) = read_words(text);
    let at = (0..toks.len()).find(|&i| match &toks[i] {
        Tok::Num(n) => {
            toks.get(i + 1) == Some(&Tok::Marker("chapter")) || (n.of && matches!(toks.get(i + 1), Some(Tok::Num(_))))
        }
        Tok::Marker("chapter") => matches!(toks.get(i + 1), Some(Tok::Num(_))),
        _ => false,
    })?;
    // "ഇരുപത്തി ഏഴാം": the number begins a word earlier.
    let mut end = at;
    while end > 0 && (compound_prefix(&words[end - 1], &toks[end - 1]).is_some()) {
        end -= 1;
    }
    // A title without its name: "<unclear> പുസ്തകം നാലാം അധ്യായം".
    let near = end.saturating_sub(5);
    if toks[near..end].iter().any(|t| matches!(t, Tok::Word(w) if matches!(w.as_str(), "book" | "letter" | "gospel")))
        || words[near..end].iter().any(|w| is_prophecy(w) || w.ends_with("വിശേഷം"))
    {
        return Some(LeadIn::Unclear);
    }
    let its = end > 0 && words[end - 1] == ITS;
    if its {
        end -= 1;
    }
    let Some(last) = end.checked_sub(1) else {
        return Some(if its { LeadIn::Speech } else { LeadIn::Nothing });
    };
    let w = &words[last];
    if FILLERS.iter().chain(ADDRESSED).any(|f| norm(f) == *w) || is_everyday(w) {
        return Some(LeadIn::Speech);
    }
    // "പറയുന്നത്", "നോക്കുക", "കാണുന്നത്": everyday words of a sermon that
    // only sound a little like a book's name (real sermon on Job, 2026-12-30:
    // "സാത്താനോട് പറയുന്നത് ഒന്നിന്റെ ഒന്നിന്റെ എട്ടിൽ" was Job 1:8, missed).
    if toks[last] == Tok::Other && is_linking(w) {
        return Some(LeadIn::Speech);
    }
    if toks[last] != Tok::Other {
        return Some(LeadIn::Unclear);
    }
    let speech = its || SPEECH_ENDINGS.iter().any(|e| w.ends_with(e));
    Some(match (sounds_like_book(w), speech) {
        (true, _) => LeadIn::Unclear,
        (false, true) => LeadIn::Speech,
        (false, false) => LeadIn::Unknown,
    })
}

/// "പുസ്തകത്തിലേക്ക്" (to the book) and the like, without their endings.
fn title_with_ending(word: &str) -> Option<String> {
    ["പുസ്തക", "ലേഖന", "സുവിശേഷ"].into_iter().find(|t| word.starts_with(t)).map(|t| format!("{t}ം"))
}

/// Whether a word may be the name of a book, going by its sound.
fn sounds_like_book(word: &str) -> bool {
    static SEEN: Memo<bool> = Memo::new();
    SEEN.get(word, "", || sound_ranking(word, |_| true).is_some_and(|((unlike, ..), _)| unlike <= MAY_BE_BOOK))
}

/// Words said between a book and its chapter: "നമ്മൾ വായിക്കുന്ന സമയത്ത്"
/// (when we read), "നമുക്ക് തുറക്കാം" (let us open).
const LINKING: &[&str] = &[
    "ഞാൻ", "നാം", "നമ്മൾ", "നമ്മളും", "നമുക്ക്", "നമ്മുടെ", "നമ്മളെ", "നമുക്കെല്ലാവർക്കും", "നമുക്കറിയാം", "നിങ്ങൾ", "നിങ്ങൾക്ക്", "നിങ്ങളുടെ", "നിങ്ങൾക്കറിയാം",
    "ഞങ്ങൾ", "എല്ലാവരും", "എല്ലാവർക്കും", "എല്ലാം", "അറിയാം", "അറിയാവുന്ന", "ദൈവമക്കളെ", "പ്രിയപ്പെട്ടവരെ", "സഹോദരങ്ങളെ",
    "വായിക്കുന്ന", "വായിക്കുമ്പോൾ", "വായിക്കാം", "വായിക്കാൻ", "വായിക്കുവാൻ", "വായിക്കാനായി", "വായിക്കണം", "വായിച്ചാൽ", "വായിച്ചു", "വായിച്ച", "വായിച്ചിട്ട്", "വായന",
    "നോക്കാം", "നോക്കുമ്പോൾ", "നോക്കിയാൽ", "നോക്കുക", "നോക്കിക്കേ", "നോക്കിയേ", "നോക്കണം", "കാണാം", "കാണാൻ", "കാണുന്നു", "കാണുന്ന", "കാണുന്നത്", "കണ്ടു", "കണ്ട",
    "എടുക്കാം", "എടുക്കുക", "എടുത്താൽ", "എടുത്താട്ടെ", "എടുത്തു", "എടുത്തിട്ട്", "എടുക്കുമ്പോൾ", "എടുക്കണം", "തുറക്കാം", "തുറക്കുക", "തുറന്ന്", "തുറന്നു", "തുറന്നാൽ", "തുറന്നാട്ടെ",
    "വരാം", "വരുമ്പോൾ", "വന്നാൽ", "വന്നാട്ടെ", "വന്നിട്ട്", "വരിക", "വരുവാൻ", "പോകാം", "പോകുമ്പോൾ", "പോയാൽ", "പോകണം", "പോവാം", "പോകുകയാണ്", "പോവുകയാണ്", "കടക്കാം", "മടങ്ങാം",
    "ശ്രദ്ധിക്കാം", "ശ്രദ്ധിക്കുക", "ശ്രദ്ധിച്ചാൽ", "ശ്രദ്ധിക്കുമ്പോൾ", "പഠിക്കുമ്പോൾ", "പഠിക്കുന്ന", "ചിന്തിക്കുമ്പോൾ", "ധ്യാനിക്കുമ്പോൾ", "പരിശോധിച്ചാൽ",
    "പറയുന്ന", "പറയുന്നു", "പറയുന്നത്", "പറഞ്ഞ", "പറഞ്ഞു", "പറയുകയാണ്", "എഴുതിയിരിക്കുന്നു", "എഴുതിയിരിക്കുന്നത്", "എഴുതിയിരിക്കുന്ന", "രേഖപ്പെടുത്തിയിരിക്കുന്നു",
    "രേഖപ്പെടുത്തിയിരിക്കുന്നത്", "കൊടുത്തിരിക്കുന്നു", "കിടക്കുന്നു", "ഉണ്ട്", "ഉള്ള", "ഉള്ളത്", "ആണ്", "കഴിയും", "കഴിയുന്നത്", "സാധിക്കും", "വേണ്ടി",
    "സമയത്ത്", "സമയം", "അവിടെ", "ഇവിടെ", "അതിൽ", "അതിന്റെ", "അതിൻ്റെ", "അതിന്", "അതിനകത്ത്", "അകത്ത്", "ഇതിൽ", "ഇതിന്റെ", "ഇതിൻ്റെ", "ഉടനെ", "വീണ്ടും", "കൂടെ", "കൂടി", "തന്നെ", "മാത്രം",
    "ഇനി", "ഇന്ന്", "ഇപ്പോൾ", "അപ്പോൾ", "പിന്നെ", "ഒരു", "ആ", "ഈ", "പെട്ടെന്ന്", "വേഗം", "ദയവായി", "ഭാഗം", "ഭാഗത്ത്", "ഭാഗത്തേക്ക്", "ബൈബിൾ", "ബൈബിളിൽ", "വേദഭാഗം", "വചനം", "വചനത്തിൽ",
];

fn is_linking(word: &str) -> bool {
    static WORDS: OnceLock<HashSet<String>> = OnceLock::new();
    WORDS.get_or_init(|| LINKING.iter().map(|w| norm(w)).collect()).contains(word)
}

/// "ആവർത്തന പുസ്തകം നമ്മൾ വായിക്കുന്ന സമയത്ത് ഒന്നാം അധ്യായം ആറാം വാക്യം"
/// (when we read Deuteronomy, chapter 1 verse 6): a book said with its title
/// is still the one meant after a few words that sound like no book.
fn drop_words_after_book(words: &[String], toks: &mut [Tok]) {
    /// More words than this, and the speaker may have moved on.
    const FEW: usize = 6;
    for at in 0..toks.len() {
        let Some(from) = titled_book(words, toks, at) else { continue };
        let between = toks[from..]
            .iter()
            .take_while(|t| **t == Tok::Other || matches!(t, Tok::Word(w) if w.is_empty()))
            .count();
        // "ഇരുപത്തി ഏഴാം": the number begins a word earlier.
        let mut to = from + between;
        while to > from && compound_prefix(&words[to - 1], &toks[to - 1]).is_some() {
            to -= 1;
        }
        let chapter = matches!(toks.get(from + between), Some(Tok::Num(n)) if n.ordinal)
            && toks.get(from + between + 1) == Some(&Tok::Marker("chapter"));
        let plain = |k: usize| toks[k] != Tok::Other || words[k] == ITS || is_linking(&words[k]) || !sounds_like_book(&words[k]);
        if to > from && to - from <= FEW && chapter && (from..to).all(plain) {
            // Also "പുസ്തകത്തിലേക്ക്" (to the book), which is no title of its own.
            toks[at + 1..to].iter_mut().filter(|t| **t == Tok::Other).for_each(|t| *t = Tok::Word(String::new()));
        }
    }
}

/// Where the words after a book's name and title begin, for a name at `at`
/// that can only be the book: "യോഹന്നാൻ", "യോശുവ" without a title are people.
fn titled_book(words: &[String], toks: &[Tok], at: usize) -> Option<usize> {
    if !toks.get(at).is_some_and(is_book_name) {
        return None;
    }
    let title = |k: usize| words.get(k).is_some_and(|w| is_title(w) || is_prophecy(w) || title_with_ending(w).is_some());
    let mut end = at + 1;
    while end < toks.len() && (title(end) || matches!(&toks[end], Tok::Word(w) if w.is_empty())) {
        end += 1;
    }
    // "കൊരിന്ത്യർക്ക് എഴുതിയ ഒന്നാം ലേഖനം"
    if matches!(toks.get(end), Some(Tok::Num(n)) if n.ordinal && n.value <= 3) && title(end + 1) {
        end += 2;
    }
    let no_person = matches!(&toks[at], Tok::Word(w) if NO_PERSON.contains(&w.as_str()));
    (no_person || (at + 1..end).any(title)).then_some(end)
}

/// Books whose name means nothing else in Malayalam.
const NO_PERSON: &[&str] = &["psalms", "numbers", "deuteronomy", "leviticus", "chronicles"];

/// The book named in a phrase that says no chapter of it: "ഇനി ആവർത്തന
/// പുസ്തകത്തിലേക്ക് വരാം" (now let us come to Deuteronomy). Only a clear name
/// with its title: "യോഹന്നാൻ", "യോശുവ" alone are people.
pub fn named_book(text: &str) -> Option<u8> {
    let (words, toks) = plain_words(text);
    let at = toks.iter().rposition(is_book_name)?;
    let end = titled_book(&words, &toks, at)?;
    if toks[end..].iter().any(|t| matches!(t, Tok::Marker("chapter"))) {
        return None;
    }
    let start = at - usize::from(at > 0 && matches!(&toks[at - 1], Tok::Num(n) if n.value <= 3 && !n.and));
    let name: Vec<String> = words[start..end].iter().map(|w| title_with_ending(w).unwrap_or_else(|| w.clone())).collect();
    let whole = format!("{} ഒന്നാം അധ്യായം ഒന്നാം വാക്യം", name.join(" "));
    match crate::detect(&whole).as_slice() {
        [d] if d.source == crate::Source::Explicit && d.reference.chapter == 1 => Some(d.reference.book),
        _ => None,
    }
}

/// An English book name without its number: "1 Samuel" is (1, "samuel").
fn which_and_name(book: &str) -> (Option<u32>, String) {
    let book = book.to_ascii_lowercase();
    match book.split_once(' ') {
        Some((n, name)) if n.len() == 1 => (n.parse().ok(), name.to_string()),
        _ => (None, book),
    }
}

/// The text with a word that can't be made out read as `book` (its English
/// name), when no other book sounds more like that word: "വോവേൽ രണ്ടിന്റെ
/// ഇരുപത്തഞ്ച്" for Joel. Only words with a number soon after them are tried.
/// The caller must check that the reference is one it expects.
pub fn read_as(text: &str, book: &str) -> Vec<String> {
    let (_, family) = which_and_name(book);
    let Some(name) = BOOKS.iter().find(|(en, _)| *en == family).and_then(|(_, forms)| forms.first()) else {
        return Vec::new();
    };
    let words = split(text);
    let kinds: Vec<Vec<(String, Tok)>> = words.iter().map(|w| classify(w)).collect();
    let number = |i: usize| {
        words[i].contains(|c: char| c.is_ascii_digit())
            || kinds[i].iter().any(|(w, t)| matches!(t, Tok::Num(_)) || compound_prefix(w, t).is_some())
    };
    let like = |w: &str, ours: bool| sound_ranking(w, |en| (en == family) == ours).map_or(100, |((unlike, ..), _)| unlike);
    (0..words.len())
        .rev()
        .filter(|&i| {
            let w = norm(&words[i]);
            kinds[i].iter().all(|(w, t)| *t == Tok::Other && compound_prefix(w, t).is_none())
                && w != ITS
                && !is_everyday(&w)
                && !FILLERS.iter().any(|f| norm(f) == w)
                && (i + 1..words.len().min(i + 6)).any(number)
        })
        .filter(|&i| {
            let ours = like(&words[i], true);
            ours <= MAY_BE_BOOK && ours <= like(&words[i], false)
        })
        .map(|i| {
            let mut read = words.clone();
            read[i] = (*name).to_string();
            read.join(" ")
        })
        .collect()
}

/// Whether the unclear words before a chapter may well be `book` (its English
/// name), a chapter the preacher is known to use: "ഒരു പത്ത് പുസ്തകം ഏഴാം
/// അധ്യായം" for Genesis 7. The title and the book's number must fit, and no
/// other book may sound more like the words.
pub fn may_mean(text: &str, book: &str) -> bool {
    /// Words further from the chapter are more often plain talk: only one
    /// this close (percent unlike) to another book's name counts.
    const SURELY_BOOK: u32 = 25;
    let (which, family) = which_and_name(book);
    let family = family.as_str();
    if names_other_book(text, book) {
        return false;
    }
    let (words, toks): (Vec<String>, Vec<Tok>) = split(text).iter().flat_map(|w| classify(w)).unzip();
    let Some(chapter) = (0..toks.len()).find(|&i| {
        matches!(toks[i], Tok::Num(_)) && toks.get(i + 1) == Some(&Tok::Marker("chapter"))
            || toks[i] == Tok::Marker("chapter")
    }) else {
        return false;
    };
    let mut end = chapter;
    while end > 0 && compound_prefix(&words[end - 1], &toks[end - 1]).is_some() {
        end -= 1;
    }
    let near = end.saturating_sub(4)..end;
    let like = |w: &str, ours: bool| sound_ranking(w, |en| (en == family) == ours).map_or(100, |((unlike, ..), _)| unlike);
    let mut unclear: Vec<&str> = Vec::new();
    for i in near {
        let (w, t) = (&words[i], &toks[i]);
        if let Some(title) = Title::of(w, t) {
            if !title.allows(family) || (family == "john" && (title == Title::Gospel) == which.is_some()) {
                return false;
            }
        } else if let Tok::Num(n) = t {
            // "ഒന്നാം ലേഖനം": the first letter, whichever.
            if (1..=3).contains(&n.value) && which != Some(n.value) {
                return false;
            }
        } else if *t == Tok::Other && *w != ITS && !is_everyday(w) && !FILLERS.iter().any(|f| norm(f) == *w) {
            unclear.push(w);
        }
    }
    unclear.iter().rev().enumerate().all(|(i, w)| {
        let other = like(w, false);
        other > if i == 0 { MAY_BE_BOOK } else { SURELY_BOOK } || like(w, true) <= other
    })
}

/// The rest of a number that a pause cut in two: `before` ended in a round
/// number ("… നാലാം അധ്യായം ഇരുപത്", chapter 4, 20) and `text` begins with
/// what completes it ("ആറാം വാക്യം", or all of it again: "ഇരുപത്തിയാറ്").
/// Gives the two as one reference, 4:26.
pub fn finish_cut_number(before: &str, text: &str) -> Option<String> {
    const TENS: &[(u32, &str)] = &[
        (20, "ഇരുപത്തി"), (30, "മുപ്പത്തി"), (40, "നാല്പത്തി"), (50, "അമ്പത്തി"), (60, "അറുപത്തി"),
        (70, "എഴുപത്തി"), (80, "എൺപത്തി"), (90, "തൊണ്ണൂറ്റി"), (100, "നൂറ്റി"),
    ];
    let mut kept = split(before);
    let round = match_number(&norm(&kept.pop()?)).filter(|n| !n.and && !n.of)?.value;
    // "മുപ്പത്തി" … after "നൂറ്റി" is part of a longer number: left alone.
    if kept.last().is_some_and(|w| compound_prefix(w, &Tok::Other).is_some()) {
        return None;
    }
    let (_, prefix) = TENS.iter().find(|(v, _)| *v == round)?;
    let limit = if round == 100 { 100 } else { 10 };
    let (mut words, mut toks): (Vec<String>, Vec<Tok>) = split(text).iter().flat_map(|w| classify(w)).unzip();
    join_split_numbers(&mut words, &mut toks);
    let Some(Tok::Num(n)) = toks.first() else { return None };
    let alone = toks.len() == 1;
    let verse = matches!(toks.get(1), Some(Tok::Marker(m)) if m.starts_with("verse"));
    if !(alone || verse) {
        return None;
    }
    let start = kept.join(" ");
    if (1..limit).contains(&n.value) {
        Some(format!("{start} {prefix} {text}"))
    } else if (round + 1..round + limit).contains(&n.value) {
        Some(format!("{start} {text}"))
    } else {
        None
    }
}

/// Whether the reference at the end of a live preview is complete, so that
/// the words still to come cannot change it and one look at it is enough.
/// It has one book name, its chapter and its verse, and the verse is a number
/// that no longer number begins with: "ഇരുപത്" (20) may become "ഇരുപത്തിയാറ്",
/// "നാല്" (4) "നാല്പത്". Measured on the first look at every reference in the
/// live logs up to 2026-12-29.
pub fn is_complete(text: &str) -> bool {
    let (words, toks) = plain_words(text);
    let (mut words, mut toks): (Vec<String>, Vec<Tok>) = words
        .into_iter()
        .zip(toks)
        .filter(|(_, t)| !matches!(t, Tok::Word(w) if w.is_empty()))
        .unzip();
    join_split_numbers(&mut words, &mut toks);
    let is_verse = |t: Option<&Tok>| matches!(t, Some(Tok::Marker(m)) if m.starts_with("verse"));
    let title = |t: Option<&Tok>| matches!(t, Some(Tok::Word(w)) if matches!(w.as_str(), "book" | "letter" | "gospel"));
    // One name only: "സാംസ് നയന്റീൻ സാംസ് നയന്റി …" is someone starting over.
    let names: Vec<usize> = (0..toks.len()).filter(|&i| is_book_name(&toks[i])).collect();
    let [book] = names.as_slice() else { return false };
    let mut at = book + 1;
    let mut titled = false;
    while title(toks.get(at)) {
        titled = true;
        at += 1;
    }
    let Tok::Word(name) = &toks[*book] else { return false };
    let small = |t: Option<&Tok>| matches!(t, Some(Tok::Num(n)) if (1..=3).contains(&n.value));
    let numbered = book.checked_sub(1).is_some_and(|k| small(toks.get(k)));
    if is_family(name) && !numbered {
        // "കൊരിന്ത്യർ ഒന്നാം ലേഖനം …" has its number after it.
        if small(toks.get(at)) && title(toks.get(at + 1)) && !titled {
            at += 2;
        } else if name != "john" || titled && small(toks.get(at)) {
            return false;
        }
    }
    // "എഴുപത്തെട്ടാം സങ്കീർത്തനം പതിനാറ്" (the 78th psalm, 16).
    let psalm_first = name == "psalms"
        && book.checked_sub(1).is_some_and(|k| matches!(&toks[k], Tok::Num(n) if n.ordinal && !n.and));
    if psalm_first {
        toks.swap(book - 1, *book);
        toks.insert(book + 1, Tok::Marker("chapter"));
        at = *book;
    }
    let (Some(Tok::Num(chapter)), rest) = (toks.get(at), &toks[(at + 1).min(toks.len())..]) else { return false };
    let marked = rest.first() == Some(&Tok::Marker("chapter"));
    if chapter.and || (!marked && !chapter.of && (chapter.ordinal || chapter.value % 10 == 0)) {
        return false;
    }
    let rest = &rest[usize::from(marked)..];
    let Some(Tok::Num(verse)) = rest.first() else { return false };
    let closed = verse.ordinal && is_verse(rest.get(1));
    let grows = verse.value % 10 == 0 || (!verse.ordinal && matches!(verse.value, 4 | 7));
    // "അഞ്ചാം അധ്യായം ഒന്ന് വായിക്കാം": "ഒന്ന്" is also "please".
    // "സംഖ്യാപുസ്തകം ഒന്ന് ഒന്ന് …" may go on with "പതിനാറാം അധ്യായം".
    let please = (marked || (!chapter.of && chapter.value == 1)) && verse.value == 1 && !verse.ordinal && !verse.english;
    // "രണ്ട് കൊരിന്ത്യർ അഞ്ചാം അധ്യായം രണ്ട്" may go on with "കൊരിന്ത്യർ" (the
    // name said again).
    let next_name = numbered
        && rest.len() == 1
        && matches!(&toks[*book - 1], Tok::Num(n) if n.value == verse.value);
    let after = &rest[1..];
    !verse.and
        && !please
        && !next_name
        && (closed || !grows)
        && after.len() <= 2
        && after.iter().all(|t| *t == Tok::Other || is_verse(Some(t)))
}

#[cfg(test)]
mod complete_tests {
    use super::{is_complete, may_mean};

    #[test]
    fn previews_that_no_longer_change() {
        for t in [
            "യോഹന്നാൻ മൂന്നിന്റെ പതിനാറ്",
            "റോമർ എട്ടാം അധ്യായം ഇരുപത്തിയെട്ടാം വാക്യം",
            "ഒന്ന് കൊരിന്ത്യർ പതിമൂന്നിന്റെ അഞ്ച്",
            "കൊരിന്ത്യർ ഒന്നാം ലേഖനം പതിമൂന്നാം അധ്യായം അഞ്ചാം വാക്യം",
            "ഇരുപത്തിമൂന്നാം സങ്കീർത്തനം ഒന്നാം വാക്യം",
        ] {
            assert!(is_complete(t), "{t}");
        }
    }

    #[test]
    fn previews_that_may_still_change() {
        for t in [
            // The three wrong first looks of the live logs up to 2026-12-29.
            "ഒന്ന് ദിന വൃത്താന്തം ഒന്ന് ഒന്ന് ദിനവർത്താന്തം",
            "യോഹനാന്റെ പുസ്തകം മൂന്ന് മൂന്നാം യു",
            "സാംസ് നയൻറ്റീൻ സാംസ് നയൻറ്റ",
            // 20 may become 26, and 4 may become 40.
            "റോമർ എട്ടാം അധ്യായം ഇരുപത്",
            "യോഹന്നാൻ മൂന്നിന്റെ നാല്",
            // Which letter?
            "കൊരിന്ത്യർ രണ്ടിന്റെ മൂന്ന്",
            // "Please read chapter 5."
            "റോമർ അഞ്ചാം അധ്യായം ഒന്ന്",
            "റോമർ എട്ടാം അധ്യായം",
            "ഇന്ന് നമ്മൾ കണ്ടത്",
        ] {
            assert!(!is_complete(t), "{t}");
        }
    }

    #[test]
    fn an_unclear_name_of_a_planned_book() {
        assert!(may_mean("ഒരു പത്ത് പുസ്തകം ഏഴാം അധ്യായം", "Genesis"));
        assert!(may_mean("കൊരിന്ത്യർ പതിമൂന്നാം അധ്യായം", "1 Corinthians"));
        assert!(!may_mean("രണ്ട് കൊരിന്ത്യർ പതിമൂന്നാം അധ്യായം", "1 Corinthians"));
        assert!(!may_mean("നിശയാവ് ആറാം അധ്യായം", "Genesis"));
        assert!(!may_mean("യെശയ്യാ ആറാം അധ്യായം", "Genesis"));
        assert!(!may_mean("സുവിശേഷം ആറാം അധ്യായം", "Genesis"));
    }
}
