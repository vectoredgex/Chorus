//! Scores `VerseIndex::find` on a Chorus log against an eBible vpl file.
//! `cargo run --example ml_quote_eval -- <mal2015_vpl.txt> <rhema.log>`
use chorus_refparse::malayalam::VerseIndex;

const CODES: [&str; 66] = [
    "GEN", "EXO", "LEV", "NUM", "DEU", "JOS", "JDG", "RUT", "1SA", "2SA", "1KI", "2KI", "1CH", "2CH", "EZR", "NEH",
    "EST", "JOB", "PSA", "PRO", "ECC", "SNG", "ISA", "JER", "LAM", "EZK", "DAN", "HOS", "JOL", "AMO", "OBA", "JON",
    "MIC", "NAM", "HAB", "ZEP", "HAG", "ZEC", "MAL", "MAT", "MRK", "LUK", "JHN", "ACT", "ROM", "1CO", "2CO", "GAL",
    "EPH", "PHP", "COL", "1TH", "2TH", "1TI", "2TI", "TIT", "PHM", "HEB", "JAS", "1PE", "2PE", "1JN", "2JN", "3JN",
    "JUD", "REV",
];
const ALT: [(&str, &str); 4] = [("MAR", "MRK"), ("JOH", "JHN"), ("EZE", "EZK"), ("SON", "SNG")];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let vpl = std::fs::read_to_string(&args[1]).expect("vpl");
    let log = std::fs::read_to_string(&args[2]).expect("log");
    let mut verses = Vec::new();
    for line in vpl.lines() {
        let mut it = line.splitn(3, ' ');
        let (Some(code), Some(cv), Some(text)) = (it.next(), it.next(), it.next()) else { continue };
        let code = ALT.iter().find(|a| a.0 == code).map_or(code, |a| a.1);
        let Some(b) = CODES.iter().position(|c| *c == code) else { continue };
        let Some((c, v)) = cv.split_once(':') else { continue };
        let (Ok(c), Ok(v)) = (c.parse(), v.parse()) else { continue };
        verses.push((b as i32 + 1, c, v, text.to_string()));
    }
    let t0 = std::time::Instant::now();
    let idx = VerseIndex::new(verses);
    eprintln!("index {} verses in {:?}", idx.len(), t0.elapsed());
    let mut lines: Vec<&str> = log
        .lines()
        .filter_map(|l| l.split_once("[ML-Combo] ").map(|x| x.1))
        .filter_map(|l| l.split_once(": \"").map(|x| x.1.trim_end_matches('"')))
        .collect();
    lines.sort_unstable();
    lines.dedup();
    let t0 = std::time::Instant::now();
    let mut hits = 0;
    for l in &lines {
        if let Some(m) = idx.find(l) {
            hits += 1;
            println!("HIT {} {}:{} {:.2}/{:.2} {}", m.book, m.chapter, m.verse, m.spoken_share, m.verse_share, l);
        }
    }
    eprintln!("{} lines, {hits} hits, {:?} per line", lines.len(), t0.elapsed() / lines.len().max(1) as u32);
}
