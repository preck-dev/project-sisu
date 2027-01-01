// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a page's file field asks of the system's file window (issue #2492).

use crate::strings::page_menu as words;

/// How many kinds, and how long a kind, are taken of what a page names. The engine has already
/// turned each kind into its endings (`image/*` alone is about a hundred), so the limit is one
/// that ordinary lists do not reach.
const KINDS: usize = 512;
const KIND_LENGTH: usize = 16;

/// A request of the shown page for a file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileRequest {
    /// Which request this is: the answer names it.
    pub number: u64,
    pub multiple: bool,
    pub folder: bool,
    /// The endings of the names that the page asks for, without the dot: none means any.
    pub kinds: Vec<String>,
}

impl FileRequest {
    pub fn title(&self) -> &'static str {
        if self.folder {
            words::CHOOSE_FOLDER
        } else if self.multiple {
            words::CHOOSE_FILES
        } else {
            words::CHOOSE_FILE
        }
    }
}

/// The endings that a page named, as the system's window can take them: it is the page's word,
/// so only letters, digits and `+`, `-`, `_` and `.` within are kept. More than the limit (as
/// `*/*` is) gives no filter at all: a cut list would hide files that the page asked for.
pub fn kinds<'a>(named: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut kinds: Vec<String> = Vec::new();
    for kind in named {
        let kind = kind.to_ascii_lowercase();
        let fits = !kind.is_empty() &&
            kind.len() <= KIND_LENGTH &&
            !kind.starts_with('.') &&
            kind.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-_.".contains(c));
        if fits && !kinds.contains(&kind) {
            if kinds.len() == KINDS {
                return Vec::new();
            }
            kinds.push(kind);
        }
    }
    kinds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_endings_that_are_endings_are_passed_on() {
        assert_eq!(
            kinds([
                "PNG",
                "png",
                "*",
                "",
                "a/b",
                ".x",
                "tar.gz",
                "a very long ending indeed"
            ]),
            ["png", "tar.gz"]
        );
    }

    #[test]
    fn more_endings_than_the_limit_are_no_filter_and_not_a_cut_one() {
        let many: Vec<String> = (0..=KINDS).map(|n| format!("e{n}")).collect();
        assert_eq!(kinds(many[..KINDS].iter().map(String::as_str)).len(), KINDS);
        assert!(kinds(many.iter().map(String::as_str)).is_empty());
    }

    #[test]
    fn the_title_says_what_is_asked_for() {
        let mut request = FileRequest {
            number: 1,
            multiple: false,
            folder: false,
            kinds: Vec::new(),
        };
        assert_eq!(request.title(), words::CHOOSE_FILE);
        request.multiple = true;
        assert_eq!(request.title(), words::CHOOSE_FILES);
        request.folder = true;
        assert_eq!(request.title(), words::CHOOSE_FOLDER);
    }
}
