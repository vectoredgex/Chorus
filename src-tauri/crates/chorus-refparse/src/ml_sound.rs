//! Matches a misheard Malayalam book name by how it sounds.
//!
//! The skeleton match in `malayalam.rs` compares consonants only, so short
//! names ("യോനാ", "രൂത്ത്") have too little left to tell apart, and names
//! that are mostly vowels ("യെശയ്യാവ്" heard as "ഇഷ്യാവ്") look like many
//! others. Here vowels count too, but less than consonants, and sounds that
//! speech engines mix up (ശ/ഷ/സ, ന/മ, a lost യ or ഹ) cost little.

/// Costs are in hundredths of one lost consonant.
type Cost = u32;

const VIRAMA: char = '\u{0D4D}';

/// The sounds of a normalized word (see `malayalam::norm`): consonants as
/// capital letters, vowels as small ones. Doubled consonants and the length
/// of vowels are dropped, because engines write them either way.
pub(crate) fn sounds(word: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(word.len() / 2);
    let mut push = |c: char| {
        if out.last() != Some(&c) {
            out.push(c);
        }
    };
    let mut chars = word.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(v) = vowel(c) {
            push(v);
            continue;
        }
        let Some(k) = consonant(c) else { continue };
        push(k);
        // A consonant without a sign of its own carries a short "a".
        let bare = c != 'ം' && !chars.peek().is_some_and(|&n| n == VIRAMA || (n != 'ം' && vowel_sign(n)));
        if bare {
            push('a');
        }
    }
    out
}

const fn vowel_sign(c: char) -> bool {
    matches!(c, '\u{0D3E}'..='\u{0D4C}' | '\u{0D57}')
}

const fn vowel(c: char) -> Option<char> {
    Some(match c {
        'അ' | 'ആ' | '\u{0D3E}' => 'a',
        'ഇ' | 'ഈ' | '\u{0D3F}' | '\u{0D40}' => 'i',
        'ഉ' | 'ഊ' | 'ഋ' | '\u{0D41}' | '\u{0D42}' | '\u{0D43}' => 'u',
        'എ' | 'ഏ' | 'ഐ' | '\u{0D46}' | '\u{0D47}' | '\u{0D48}' => 'e',
        'ഒ' | 'ഓ' | 'ഔ' | '\u{0D4A}' | '\u{0D4B}' | '\u{0D57}' => 'o',
        _ => return None,
    })
}

const fn consonant(c: char) -> Option<char> {
    Some(match c {
        'ക' | 'ഖ' | 'ഗ' | 'ഘ' => 'K',
        'ച' | 'ഛ' | 'ജ' | 'ഝ' => 'C',
        'ട' | 'ഠ' | 'ഡ' | 'ഢ' => 'D',
        'ത' | 'ഥ' | 'ദ' | 'ധ' => 'T',
        'പ' | 'ഫ' => 'P',
        'ബ' | 'ഭ' => 'B',
        'വ' => 'V',
        'ശ' | 'ഷ' | 'സ' => 'S',
        'മ' | 'ം' => 'M',
        'ന' | 'ണ' => 'N',
        'ങ' | 'ഞ' => 'G',
        'ര' | 'റ' => 'R',
        'ല' | 'ള' | 'ഴ' => 'L',
        'യ' => 'Y',
        'ഹ' => 'H',
        _ => return None,
    })
}

const fn is_vowel(c: char) -> bool {
    c.is_ascii_lowercase()
}

/// How much a sound adds to a word, and costs when lost or put in.
const fn weight(c: char) -> Cost {
    match c {
        'a' => 25,
        'Y' => 30,
        'H' => 50,
        'V' => 70,
        _ if is_vowel(c) => 35,
        _ => 100,
    }
}

/// How far apart two sounds are.
const fn swap(a: char, b: char) -> Cost {
    if a == b {
        return 0;
    }
    match (a, b) {
        ('a', 'e') | ('e', 'a' | 'i') | ('i', 'e') | ('a' | 'u', 'o') | ('o', 'a' | 'u') => 25,
        ('Y', 'i' | 'e') | ('i' | 'e', 'Y') => 15,
        _ if is_vowel(a) && is_vowel(b) => 45,
        ('P' | 'V', 'B') | ('B', 'P' | 'V') => 30,
        ('N', 'G' | 'M') | ('G' | 'M', 'N') => 40,
        ('T', 'D') | ('D', 'T') | ('P', 'V') | ('V', 'P') | ('S', 'C') | ('C', 'S' | 'Y') | ('Y', 'C') | ('H', 'K') | ('K', 'H') => 50,
        ('R', 'L') | ('L', 'R') | ('N', 'L') | ('L', 'N') | ('R', 'D') | ('D', 'R') => 65,
        _ if is_vowel(a) || is_vowel(b) => 130,
        _ => 100,
    }
}

/// Total weight of a word's sounds.
pub(crate) fn size(s: &[char]) -> Cost {
    s.iter().map(|&c| weight(c)).sum()
}

/// The cheapest way to turn one word's sounds into another's.
pub(crate) fn distance(a: &[char], b: &[char]) -> Cost {
    let mut prev: Vec<Cost> = std::iter::once(0)
        .chain(b.iter().scan(0, |sum, &c| {
            *sum += weight(c);
            Some(*sum)
        }))
        .collect();
    for &ca in a {
        let mut cur = Vec::with_capacity(prev.len());
        cur.push(prev[0] + weight(ca));
        for (j, &cb) in b.iter().enumerate() {
            cur.push((prev[j + 1] + weight(ca)).min(cur[j] + weight(cb)).min(prev[j] + swap(ca, cb)));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// How unlike two words sound, in percent of the longer one.
pub(crate) fn unlike(a: &[char], b: &[char]) -> Cost {
    let longer = size(a).max(size(b));
    (distance(a, b) * 100).checked_div(longer).unwrap_or(100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::malayalam::norm;

    fn apart(a: &str, b: &str) -> Cost {
        unlike(&sounds(&norm(a)), &sounds(&norm(b)))
    }

    #[test]
    fn same_name_written_differently_is_close() {
        for (heard, name) in [
            ("ഇഷായ", "യെശയ്യാ"), ("ഐഷയ", "യെശയ്യാ"), ("കൊറിന്ത്യ", "കൊരിന്ത്യ"), ("ഫോറിന്ത്യ", "കൊരിന്ത്യ"),
            ("യോഹൻാൻ", "യോഹന്നാൻ"), ("നഹും", "നഹൂം"),
        ] {
            assert!(apart(heard, name) <= 22, "{heard} {name}: {}", apart(heard, name));
        }
    }

    #[test]
    fn different_names_are_far() {
        for (a, b) in [("യെശയ്യാ", "ഹോശേയ"), ("കൊരിന്ത്യ", "ഗലാത്യ"), ("നഹൂം", "നെഹെമ്യാ"), ("യോനാ", "യോവേൽ")] {
            assert!(apart(a, b) >= 30, "{a} {b}: {}", apart(a, b));
        }
    }
}
