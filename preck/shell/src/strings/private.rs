// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The words of a private window: its mark, its title and its first page
//! (`docs/design/ux/windows.md`, sections 4 and 5).

/// The window's title, its name in the accessibility tree and the heading of its first page.
pub const WINDOW: &str = "Private window";
/// The mark at the left of the row of tabs.
pub const MARK: &str = "Private";

/// The three paragraphs of the first page: what each begins with, and the rest.
pub const PAGE: [(&str, &str); 3] = [
    (
        "Forgotten when you close all private windows:",
        "the pages you visit, cookies and site data, cached files, and your answers to sites.",
    ),
    (
        "Kept:",
        "files you download, bookmarks you add, and changes to settings. A downloaded file that \
         you open may appear in the system's list of recent files.",
    ),
    (
        "Not hidden:",
        "A private window does not make you anonymous. The sites you visit still see your IP \
         address, and know who you are if you sign in. Your internet provider, your employer or \
         school, and whoever runs your network can still see which sites you connect to. \
         Programs on this computer can watch what you do, and the system may keep traces of its \
         own, such as names of sites it looked up or memory it saved to disk.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    const DOCUMENT: &str = include_str!("../../../../docs/design/ux/windows.md");

    /// Rule PV10: the words are those of the page of the design, and no others.
    #[test]
    fn the_first_page_says_what_the_design_says() {
        let quoted: Vec<String> = DOCUMENT
            .lines()
            .skip_while(|line| !line.starts_with("## 4. "))
            .take_while(|line| !line.starts_with("## 5. "))
            .filter_map(|line| line.strip_prefix("> "))
            .map(|line| line.replace("**", ""))
            .collect();
        let mut shown = vec![WINDOW.to_owned()];
        shown.extend(PAGE.map(|(lead, rest)| format!("{lead} {rest}")));
        assert_eq!(quoted, shown);
    }

    /// Rule PV10: the words promise nothing more.
    #[test]
    fn the_words_promise_nothing_more() {
        let all = PAGE.iter().flat_map(|(lead, rest)| [*lead, *rest]).chain([
            WINDOW,
            MARK,
            crate::strings::menu::NEW_PRIVATE_WINDOW,
        ]);
        for words in all {
            let lower = words
                .to_lowercase()
                .replace("does not make you anonymous", "");
            for promise in [
                "anonymous",
                "anonymity",
                "incognito",
                "secure",
                "invisible",
                "no trace",
            ] {
                assert!(!lower.contains(promise), "{words:?} says {promise:?}");
            }
        }
    }
}
