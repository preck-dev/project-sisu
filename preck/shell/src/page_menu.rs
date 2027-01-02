// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The menu of the right mouse button on a page, as data (issue #2492,
//! `docs/design/ux/page-menu.md`): which entries it has for what was pressed.
//!
//! What the engine says of the press comes from the page's process, so it is taken as the page's
//! word: an address is opened, saved or copied as a picture only if it is of a kind that a page
//! could send the person to anyway.

use url::Url;

use crate::strings;

/// How many characters of the marked text the entry that searches for it shows.
const SHOWN_WORDS: usize = 24;

/// What is known of the place that was pressed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Facts {
    /// The address of the link there.
    pub link: Option<Url>,
    /// Whether a picture is there, and its address if it has one.
    pub picture: Option<Url>,
    /// Whether the page's process has that picture's pixels to give.
    pub can_copy_picture: bool,
    /// The beginning of the marked text.
    pub selected: Option<String>,
    /// Whether it is a field that takes text.
    pub editable: bool,
    pub can_cut: bool,
    pub can_copy: bool,
    pub can_paste: bool,
    pub can_select_all: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// The address of the page in the tab.
    pub page: Option<Url>,
}

/// What an entry does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    OpenLinkInTab,
    OpenLinkInPrivate,
    CopyLink,
    SavePicture,
    CopyPicture,
    CopyPictureAddress,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Search,
    Back,
    Forward,
    Reload,
    SavePage,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub action: Action,
    pub label: String,
    pub enabled: bool,
    /// Whether a line stands over it, between it and the entries before.
    pub starts_section: bool,
}

/// Whether a link may be opened in a tab: what a click on it could open too.
fn opens(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

/// Whether the window may fetch this address itself, to save it: never a
/// file of this computer, and a `blob:` address cannot be asked for again.
pub fn fetchable(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "data")
}

/// The words that the marked text is searched for with.
pub fn search_words(selected: &str) -> String {
    selected.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shortened(words: &str) -> String {
    // The page's words must not reorder the label: direction marks are taken out, as in its
    // message boxes.
    let mut left = words
        .chars()
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| if c.is_control() { ' ' } else { c });
    let mut shown: String = left.by_ref().take(SHOWN_WORDS).collect();
    if left.next().is_some() {
        shown.push('…');
    }
    shown
}

/// The entries of the menu, in order. What the window cannot do for this place is left out; what
/// it could do but not now (Paste in a field that takes none, Back with nowhere to go) is shown
/// and cannot be chosen.
///
/// `engine` is the name of the search engine that is chosen.
pub fn entries(facts: &Facts, engine: &str) -> Vec<Entry> {
    let mut sections: Vec<Vec<(Action, String, bool)>> = Vec::new();
    let entry = |action, label: &str| (action, label.to_owned(), true);

    if let Some(link) = &facts.link {
        let mut section = Vec::new();
        if opens(link) {
            section.push(entry(Action::OpenLinkInTab, strings::page_menu::OPEN_TAB));
            section.push(entry(
                Action::OpenLinkInPrivate,
                strings::page_menu::OPEN_PRIVATE,
            ));
        }
        section.push(entry(Action::CopyLink, strings::page_menu::COPY_LINK));
        sections.push(section);
    }
    if let Some(picture) = &facts.picture {
        let mut section = Vec::new();
        if fetchable(picture) {
            section.push(entry(Action::SavePicture, strings::page_menu::SAVE_PICTURE));
        }
        section.push((
            Action::CopyPicture,
            strings::page_menu::COPY_PICTURE.to_owned(),
            facts.can_copy_picture,
        ));
        section.push(entry(
            Action::CopyPictureAddress,
            strings::page_menu::COPY_PICTURE_ADDRESS,
        ));
        sections.push(section);
    }
    let words = facts
        .selected
        .as_deref()
        .map(search_words)
        .filter(|words| !words.is_empty());
    if facts.editable {
        sections.push(vec![
            (
                Action::Cut,
                strings::page_menu::CUT.to_owned(),
                facts.can_cut,
            ),
            (
                Action::Copy,
                strings::page_menu::COPY.to_owned(),
                facts.can_copy,
            ),
            (
                Action::Paste,
                strings::page_menu::PASTE.to_owned(),
                facts.can_paste,
            ),
            (
                Action::SelectAll,
                strings::page_menu::SELECT_ALL.to_owned(),
                facts.can_select_all,
            ),
        ]);
    } else if facts.can_copy {
        let mut section = vec![entry(Action::Copy, strings::page_menu::COPY)];
        if let Some(words) = &words {
            section.push((
                Action::Search,
                strings::page_menu::search(engine, &shortened(words)),
                true,
            ));
        }
        sections.push(section);
    }
    // The page's own entries only where nothing else was pressed.
    if sections.is_empty() {
        let mut section = vec![
            (
                Action::Back,
                strings::page_menu::BACK.to_owned(),
                facts.can_go_back,
            ),
            (
                Action::Forward,
                strings::page_menu::FORWARD.to_owned(),
                facts.can_go_forward,
            ),
            entry(Action::Reload, strings::page_menu::RELOAD),
        ];
        if facts.page.as_ref().is_some_and(opens) {
            section.push(entry(Action::SavePage, strings::page_menu::SAVE_PAGE));
        }
        sections.push(section);
    }

    sections
        .into_iter()
        .filter(|section| !section.is_empty())
        .enumerate()
        .flat_map(|(number, section)| {
            section
                .into_iter()
                .enumerate()
                .map(move |(at, (action, label, enabled))| Entry {
                    action,
                    label,
                    enabled,
                    starts_section: number > 0 && at == 0,
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(address: &str) -> Url {
        Url::parse(address).expect("an address")
    }

    fn actions(facts: &Facts) -> Vec<Action> {
        entries(facts, "Brave Search")
            .iter()
            .map(|entry| entry.action)
            .collect()
    }

    fn plain() -> Facts {
        Facts {
            page: Some(url("https://example.org/")),
            can_select_all: true,
            ..Facts::default()
        }
    }

    #[test]
    fn the_words_of_a_page_do_not_reorder_the_label_of_search() {
        assert_eq!(shortened("a\u{202e}b\u{2066}c\nd"), "abc d");
    }

    #[test]
    fn a_page_has_back_forward_reload_and_save() {
        let menu = entries(&plain(), "Brave Search");
        assert_eq!(
            actions(&plain()),
            [
                Action::Back,
                Action::Forward,
                Action::Reload,
                Action::SavePage
            ]
        );
        assert!(!menu[0].enabled && !menu[1].enabled && menu[2].enabled);
        let local = Facts {
            page: Some(url("file:///a.html")),
            ..Facts::default()
        };
        assert!(!actions(&local).contains(&Action::SavePage));
    }

    #[test]
    fn a_link_and_a_picture_have_their_own_entries_with_a_line_between() {
        let facts = Facts {
            link: Some(url("https://example.org/a")),
            picture: Some(url("https://example.org/b.png")),
            ..plain()
        };
        assert_eq!(
            actions(&facts),
            [
                Action::OpenLinkInTab,
                Action::OpenLinkInPrivate,
                Action::CopyLink,
                Action::SavePicture,
                Action::CopyPicture,
                Action::CopyPictureAddress,
            ]
        );
        let lines: Vec<bool> = entries(&facts, "Brave Search")
            .iter()
            .map(|e| e.starts_section)
            .collect();
        assert_eq!(lines, [false, false, false, true, false, false]);
        // A picture that the page's process has no pixels of is shown and cannot be chosen.
        let copy = |facts: &Facts| entries(facts, "Brave Search")[4].enabled;
        assert!(!copy(&facts));
        assert!(copy(&Facts {
            can_copy_picture: true,
            ..facts
        }));
    }

    #[test]
    fn what_a_page_could_not_open_is_not_offered() {
        for address in ["file:///etc/passwd", "javascript:alert(1)"] {
            let facts = Facts {
                link: Some(url(address)),
                picture: Some(url(address)),
                ..plain()
            };
            assert_eq!(
                actions(&facts),
                [
                    Action::CopyLink,
                    Action::CopyPicture,
                    Action::CopyPictureAddress
                ],
                "{address}"
            );
        }
        let data = Facts {
            link: Some(url("data:text/html,a")),
            picture: Some(url("data:image/png;base64,AA==")),
            ..plain()
        };
        assert_eq!(actions(&data)[..2], [Action::CopyLink, Action::SavePicture]);
    }

    #[test]
    fn marked_text_is_copied_and_searched_for() {
        let facts = Facts {
            selected: Some("  two\nwords  that are much too long to show".to_owned()),
            can_copy: true,
            ..plain()
        };
        assert_eq!(actions(&facts), [Action::Copy, Action::Search]);
        assert_eq!(
            entries(&facts, "Brave Search")[1].label,
            strings::page_menu::search("Brave Search", "two words that are much …")
        );
        // Another engine is named by its own name (issue #2666).
        assert_eq!(
            entries(&facts, "Mojeek")[1].label,
            "Search Mojeek for “two words that are much …”"
        );
    }

    #[test]
    fn a_field_has_cut_copy_paste_and_select_all() {
        let facts = Facts {
            editable: true,
            can_paste: true,
            ..plain()
        };
        let menu = entries(&facts, "Brave Search");
        assert_eq!(
            actions(&facts),
            [Action::Cut, Action::Copy, Action::Paste, Action::SelectAll]
        );
        let enabled: Vec<bool> = menu.iter().map(|entry| entry.enabled).collect();
        assert_eq!(enabled, [false, false, true, true]);
    }
}
