//! References whose book name was lost, confirmed by the verse wording
//! that follows. Lines are from a live test on 2026-12-20 (a Malayalam
//! sermon played from a phone); verse texts are the 1910 Bible (ML1910).
use chorus_refparse::malayalam::{bookless_reference, verse_text_score, verse_text_size, Bookless};

const LUK_6_46: &str = "നിങ്ങൾ എന്നെ കർത്താവേ, കർത്താവേ എന്നു വിളിക്കയും ഞാൻ പറയുന്നതു ചെയ്യാതിരിക്കയും ചെയ്യുന്നതു എന്തു?";
const MAR_6_46: &str = "അവരെ പറഞ്ഞയച്ചു വിട്ടശേഷം താൻ പ്രാർത്ഥിപ്പാൻ മലയിലേക്കു പോയി.";
const JOH_6_46: &str =
    "പിതാവിനെ ആരെങ്കിലും കണ്ടിട്ടുണ്ടു എന്നല്ല, ദൈവത്തിന്റെ അടുക്കൽനിന്നു വന്നവൻ മാത്രം പിതാവിനെ കണ്ടിട്ടുണ്ടു.";

#[test]
fn gospel_reference_without_its_book() {
    let heard = "സുവിശേഷം ആറാം അധ്യായത്തിന്റെ നാല്പത്തിയാറാമത്തെ വാക്യം വായിക്കുമ്പോൾ നിങ്ങളെന്നെ കർത്താവേ കർത്താവേ എന്ന്";
    assert_eq!(
        bookless_reference(heard),
        Some(Bookless {
            chapter: 6,
            verse: 46,
            gospel: true
        })
    );
    // The book word misheard as a different word.
    let misheard = "ബിസിനസ് സുവിശേഷം ആറാം അധ്യായത്തിന്റെ നാല്പത്തിയാറാമത്തെ വാക്യം";
    assert_eq!(
        bookless_reference(misheard),
        Some(Bookless {
            chapter: 6,
            verse: 46,
            gospel: true
        })
    );
}

#[test]
fn not_bookless() {
    // The book was heard.
    assert_eq!(
        bookless_reference("ലൂക്കോസിന്റെ സുവിശേഷം ആറാം അധ്യായം നാല്പത്തിയാറാം വാക്യം"),
        None
    );
    assert_eq!(
        bookless_reference("മത്തായിയുടെ സുവിശേഷം ഏഴാം അധ്യായത്തിൽ തന്നെ ഇരുപത്തിനാലാം വാക്യം"),
        None
    );
    // Ordinary talk.
    assert_eq!(
        bookless_reference("അപ്പോൾ ഈ ഫൗണ്ടേഷൻ എന്ന് പറയാവുന്ന ഒരു വീടിന്റെ ഫൗണ്ടേഷൻ"),
        None
    );
    assert_eq!(
        bookless_reference("For God so loved the world chapter 6 verse 46"),
        None
    );
}

#[test]
fn spoken_wording_picks_the_right_gospel() {
    let said = "വായിക്കുമ്പോൾ നിങ്ങളെന്നെ കർത്താവേ കർത്താവേ എന്ന് വിളിക്കുകയും ഞാൻ പറയുന്നത് ചെയ്യാതിരിക്കുകയും ചെയ്യുന്നതെന്ത്";
    let luke = verse_text_score(said, LUK_6_46);
    assert!(luke > 0.8, "{luke}");
    assert!(verse_text_score(said, MAR_6_46) < 0.3);
    assert!(verse_text_score(said, JOH_6_46) < 0.3);
    assert!(verse_text_size(LUK_6_46) >= 15);
}

#[test]
fn unrelated_talk_matches_no_verse() {
    let talk = "അപ്പോൾ ഈ ഫൗണ്ടേഷൻ എന്ന് പറയാവുന്ന ഒരു വീടിന്റെ ഫൗണ്ടേഷൻ ആണ് അതിന്റെ ഏറ്റവും പ്രധാനപ്പെട്ട ഭാഗം";
    for v in [LUK_6_46, MAR_6_46, JOH_6_46] {
        assert!(verse_text_score(talk, v) < 0.4, "{v}");
    }
}

#[test]
fn book_rescued_from_another_transcript() {
    use chorus_refparse::malayalam::rescued_book;
    let lost = bookless_reference("സുവിശേഷം ആറാം അധ്യായത്തിന്റെ നാല്പത്തിയാറാമത്തെ വാക്യം").unwrap();
    assert_eq!(
        rescued_book(&lost, "ലൂക്കോസിന്റെ സുവിശേഷം ആറാം അധ്യായത്തിന്റെ നാല്പത്തിയാറാമത്തെ വാക്യം"),
        Some(42)
    );
    // A different verse, or no book, rescues nothing.
    assert_eq!(
        rescued_book(&lost, "ലൂക്കോസിന്റെ സുവിശേഷം ആറാം അധ്യായത്തിന്റെ നാല്പത്തിയേഴാമത്തെ വാക്യം"),
        None
    );
    assert_eq!(
        rescued_book(&lost, "ബിസിനസ് വിശേഷം ആറാം അധ്യായത്തിന്റെ നാല്പത്തിയാറാമത്തെ വാക്യം"),
        None
    );
    // Not a gospel after "സുവിശേഷം".
    assert_eq!(
        rescued_book(&lost, "ഉല്പത്തി ആറാം അധ്യായത്തിന്റെ നാല്പത്തിയാറാമത്തെ വാക്യം"),
        None
    );
}
