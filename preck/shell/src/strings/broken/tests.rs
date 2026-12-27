// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::{ALL, HERE, Kind, OWN, fill};

const DOCUMENT: &str = include_str!("../../../../../docs/design/ux/broken-site.md");

/// A code span of the document's Markdown is plain text on screen: `{kind}` and `ftp` are
/// formatting, not words, so the backticks are not part of the string (NM8).
fn plain(cell: &str) -> String {
    cell.replace('`', "")
}

/// The table of section 14 of the document: name, words, what it is.
fn table() -> Vec<(String, String, String)> {
    let start = DOCUMENT
        .find("## 14. Every word")
        .expect("section 14 of the document");
    let end = DOCUMENT[start..]
        .find("One hundred and fifty-two strings")
        .expect("the sentence under the table") +
        start;
    DOCUMENT[start..end]
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            let cells: Vec<&str> = line
                .trim_start_matches("| ")
                .trim_end_matches(" |")
                .split(" | ")
                .collect();
            assert_eq!(cells.len(), 4, "{line}");
            (
                cells[0].trim_matches('`').to_owned(),
                plain(cells[1]),
                cells[3].to_owned(),
            )
        })
        .collect()
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "text",
        Kind::Button => "button",
        Kind::Heading => "heading",
        Kind::Label => "label",
        Kind::Status => "status",
        Kind::Word => "word",
        Kind::Report => "report",
    }
}

/// NT1: every string of section 14 is in the text module under its name, with its words and what
/// it is, in the order of the table, and the table has no other.
#[test]
fn every_string_of_section_14_is_in_the_text_module() {
    let rows = table();
    assert_eq!(rows.len(), 152);
    assert_eq!(ALL.len(), rows.len());
    for ((name, words, kind), (our_name, our_words, our_kind)) in rows.iter().zip(ALL.iter()) {
        assert_eq!(name, our_name);
        assert_eq!(words, our_words, "{name}");
        assert_eq!(kind, kind_word(*our_kind), "{name}");
    }
}

#[test]
fn no_two_strings_have_one_name() {
    for (at, (name, _, _)) in ALL.iter().enumerate() {
        assert!(
            ALL[at + 1..].iter().all(|(other, _, _)| other != name),
            "{name}"
        );
    }
}

/// Words that these screens do not use (rule NV1): none calls a site or a choice safe, none
/// apologises, none jokes, none names a product.
const NOT_USED: [&str; 18] = [
    "safe",
    "secure",
    "trusted",
    "trustworthy",
    "sorry",
    "apolog",
    "oops",
    "whoops",
    "unfortunately",
    "sadly",
    "please",
    "firefox",
    "chrome",
    "chromium",
    "safari",
    "edge",
    "google",
    "mozilla",
];

/// Spellings that are not British.
const NOT_BRITISH: [&str; 11] = [
    "color", "center", "behavior", "organiz", "recogniz", "customiz", "favorite", "gray",
    "license", "analyz", "defense",
];

#[test]
fn no_string_holds_a_word_that_these_screens_do_not_use() {
    for &(name, words, _) in ALL.iter().chain(HERE.iter()).chain(OWN.iter()) {
        let lower = words.to_lowercase();
        // The words of a sentence, so that "edge" is not found in "knowledge".
        let separate: Vec<&str> = lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        for banned in NOT_USED {
            assert!(
                !separate.iter().any(|word| word.starts_with(banned)),
                "{name} has {banned}"
            );
        }
        for spelling in NOT_BRITISH {
            assert!(!lower.contains(spelling), "{name} has {spelling}");
        }
        assert!(!words.contains('!'), "{name}");
        // Not a word written the way the engine writes its names (`LoadCancelled`).
        let chars: Vec<char> = words.chars().collect();
        assert!(
            !chars
                .windows(2)
                .any(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase()),
            "{name} has a word written the way the engine writes its names"
        );
        // No number, but for "1 request" and the version of Linux that has Landlock.
        if words.chars().any(|c| c.is_ascii_digit()) {
            assert!(
                matches!(name, "rw_requests_one" | "no_lockdown_t"),
                "{name} has a number"
            );
        }
    }
}

#[test]
fn a_word_in_braces_is_filled_in_and_the_rest_is_left_alone() {
    assert_eq!(
        fill(super::FAIL_NAME_H, &[("host", "example.org")]),
        "example.org could not be found"
    );
    assert_eq!(fill("{a} and {b}", &[("a", "x")]), "x and {b}");
    assert_eq!(fill("no braces", &[("a", "x")]), "no braces");
    // Every name in braces is one that a caller fills.
    let known = [
        "kind",
        "site",
        "host",
        "status",
        "meaning",
        "port",
        "names",
        "issuer",
        "from",
        "until",
        "today",
        "form_host",
        "problem",
        "description",
        "sentence",
        "version",
        "platform",
        "mode",
        "cookies",
        "http",
        "close",
        "blocking",
        "address",
        "count",
        "date",
        "kinds",
        "text",
        "n",
    ];
    for &(name, words, _) in ALL.iter().chain(HERE.iter()) {
        let mut rest = words;
        while let Some(open) = rest.find('{') {
            let close = rest[open..].find('}').expect("a closing brace") + open;
            let inside = &rest[open + 1..close];
            assert!(known.contains(&inside), "{name} has {{{inside}}}");
            rest = &rest[close + 1..];
        }
    }
}
