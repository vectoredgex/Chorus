//! Runs every phrase in tests/cases.txt and reports all failures at once.

use chorus_refparse::{Confidence, Detector};

fn conf_tag(c: Confidence) -> &'static str {
    match c {
        Confidence::High => "H",
        Confidence::Medium => "M",
        Confidence::Low => "L",
    }
}

#[test]
fn sermon_phrases() {
    run(include_str!("cases.txt"));
}

#[test]
fn malayalam_phrases() {
    run(include_str!("cases_ml.txt"));
}

/// Every book of the Bible, each said in 15 of about 30 ways, with the numbers
/// written in one word or in several.
#[test]
fn malayalam_every_book_every_way() {
    every_line(include_str!("cases_ml_ways.txt"));
}

/// English words and numbers, digits, and everyday ways of saying it: "chapter
/// 4, sorry, chapter 3", "open Genesis … chapter 43", "the first verse".
#[test]
fn malayalam_mixed_and_everyday_wordings() {
    every_line(include_str!("cases_ml_mixed.txt"));
}

fn every_line(data: &str) {
    let failures: Vec<String> = data
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            let (input, expected) = line.split_once(" => ").expect("missing =>");
            let mut found = Detector::new().detect(input);
            // "the fourth verse, the fourth verse"
            found.dedup_by(|a, b| a.reference == b.reference);
            let ok = matches!(found.as_slice(), [d] if d.confidence >= Confidence::Medium && {
                let said = d.reference.to_string();
                said == expected || said.strip_prefix(expected).is_some_and(|end| end.starts_with('-'))
            });
            let got: Vec<String> = found.iter().map(|d| d.reference.to_string()).collect();
            (!ok).then(|| format!("{input}\n    expected: {expected}\n    got:      {}", got.join(" | ")))
        })
        .collect();
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

fn run(data: &str) {
    let mut det = Detector::new();
    let mut failures = Vec::new();
    let mut total = 0;

    for (lineno, line) in data.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            det = Detector::new();
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let (input, expected) = line.split_once("=>").expect("missing =>");
        let (input, expected) = (input.trim(), expected.trim());
        total += 1;

        let found = det.detect(input);
        let wants_low = expected.contains("[L]");
        let considered: Vec<_> = found
            .iter()
            .filter(|d| wants_low || d.confidence >= Confidence::Medium)
            .collect();

        let ok = if expected == "NONE" {
            considered.is_empty()
        } else {
            let exp: Vec<&str> = expected.split(" | ").map(str::trim).collect();
            exp.len() == considered.len()
                && exp.iter().zip(&considered).all(|(e, d)| {
                    let (r, tag) = match e.split_once(" [") {
                        Some((r, t)) => (r, Some(t.trim_end_matches(']'))),
                        None => (*e, None),
                    };
                    d.reference.to_string() == r && tag.is_none_or(|t| t == conf_tag(d.confidence))
                })
        };
        if !ok {
            let got: Vec<String> = found
                .iter()
                .map(|d| format!("{} [{}]", d.reference, conf_tag(d.confidence)))
                .collect();
            failures.push(format!(
                "line {}: {:?}\n    expected: {}\n    got:      {}",
                lineno + 1,
                input,
                expected,
                if got.is_empty() { "nothing".into() } else { got.join(" | ") }
            ));
        }
    }

    println!("{} of {} phrases correct", total - failures.len(), total);
    if !failures.is_empty() {
        panic!("{} failures:\n{}", failures.len(), failures.join("\n"));
    }
}
