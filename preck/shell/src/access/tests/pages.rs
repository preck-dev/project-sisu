// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of pages in the accessibility tree.

use super::*;

/// The window as the Windows run starts it for the page of bookmarks, with a new profile
/// folder: no bookmarks yet (`preck-shell.exe --profile FOLDER about:bookmarks`, issue #345).
fn bookmarks_state() -> State {
    use crate::bookmarks::describe::{describe, keyboard_index};
    use crate::bookmarks::model::Bookmarks;
    use crate::bookmarks::page::Page;
    let page = Page::new(Bookmarks::default(), None);
    let items = describe(&page);
    let keyboard = keyboard_index(&page, &items);
    State {
        title: "Bookmarks - Preck".to_owned(),
        tabs: vec!["Bookmarks".to_owned()],
        address: "about:bookmarks".to_owned(),
        focus: Focus::Page,
        bookmarks: Some(BookmarksTree { items, keyboard }),
        ..plain_state()
    }
}

#[test]
fn the_page_of_bookmarks_is_a_document_in_the_page_group_with_its_search_and_its_list() {
    let update = build(&bookmarks_state(), &Layout::default());
    let text = uia_lines(&update);
    // What the Windows run compares with what UI Automation reports of the window
    // (`preck/shell/uia-expected-bookmarks-tree.txt`, issue #345).
    let expected = include_str!("../../../uia-expected-bookmarks-tree.txt")
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    assert_eq!(
        text, expected,
        "the tree of the page of bookmarks differs from preck/shell/uia-expected-bookmarks-tree.txt; \
         this is what the tree says:\n{text}"
    );
}

/// The window as the Windows run starts it for the page of history, with a profile folder
/// that has no list yet (`preck-shell.exe --profile FOLDER about:history`, issue #358).
fn history_state() -> State {
    use crate::history::describe::{describe, keyboard_index};
    use crate::history::page::Page;
    let page = Page::new(Default::default(), None);
    let items = describe(&page);
    let keyboard = keyboard_index(&page, &items);
    State {
        title: "History - Preck".to_owned(),
        tabs: vec!["History".to_owned()],
        address: "about:history".to_owned(),
        focus: Focus::Page,
        history: Some(HistoryTree { items, keyboard }),
        ..plain_state()
    }
}

#[test]
fn the_page_of_history_is_a_document_in_the_page_group_with_its_search_and_its_list() {
    let update = build(&history_state(), &Layout::default());
    let text = uia_lines(&update);
    // What the Windows run compares with what UI Automation reports of the window
    // (`preck/shell/uia-expected-history-tree.txt`, issue #358).
    let expected = include_str!("../../../uia-expected-history-tree.txt")
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    assert_eq!(
        text, expected,
        "the tree of the page of history differs from preck/shell/uia-expected-history-tree.txt; \
         this is what the tree says:\n{text}"
    );
}

/// A page of the web that is kept has a star that says it can be edited, and one that is not
/// kept says it can be added; a page that cannot be kept has a star that is not pressable.
#[test]
fn the_star_is_named_for_what_it_does_and_is_off_for_a_page_that_cannot_be_kept() {
    let mut state = State {
        address: "https://example.org/".to_owned(),
        star: Star {
            available: true,
            kept: false,
        },
        ..plain_state()
    };
    let add = build(&state, &Layout::default());
    assert!(!node_named(&add, Role::Button, strings::bookmarks::STAR_ADD).is_disabled());
    state.star.kept = true;
    let edit = build(&state, &Layout::default());
    assert!(!node_named(&edit, Role::Button, strings::bookmarks::STAR_EDIT).is_disabled());
    state.star = Star::default();
    let none = build(&state, &Layout::default());
    let star = node_named(&none, Role::Button, strings::bookmarks::STAR_ADD);
    assert!(star.is_disabled());
    assert_eq!(star.description(), Some(strings::bookmarks::STAR_NONE));
}

/// The nodes that carry an automation id, as the name and the id each says.
fn automation_ids(update: &TreeUpdate) -> Vec<(Role, String, String)> {
    update
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            node.author_id().map(|id| {
                (
                    node.role(),
                    node.label().unwrap_or_default().to_owned(),
                    id.to_owned(),
                )
            })
        })
        .collect()
}

/// The window marks the head of each of its own pages with an automation id made of the page's
/// address, so that the Windows run knows an own page without a list of names (issue #386).
#[test]
fn each_page_of_the_windows_own_has_one_document_that_says_which_page_it_is() {
    let cases = [
        (settings_state(), "Settings", "own-page:about:settings"),
        (bookmarks_state(), "Bookmarks", "own-page:about:bookmarks"),
        (history_state(), "History", "own-page:about:history"),
    ];
    for (state, name, id) in cases {
        let update = build(&state, &Layout::default());
        assert_eq!(
            automation_ids(&update),
            [(Role::Document, name.to_owned(), id.to_owned())],
            "{name}"
        );
        // It is a child of the group `Page`, where the check looks for it.
        let (_, page) = update.nodes.iter().find(|(id, _)| *id == PAGE).unwrap();
        let document = update
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some(id))
            .map(|(id, _)| *id)
            .unwrap();
        assert!(page.children().contains(&document), "{name}");
    }
}

/// A page of the web is drawn by the engine, and the window sets no automation id on anything
/// of it or beside it, however the page is titled.
#[test]
fn a_page_of_the_web_titled_like_one_of_the_windows_own_has_no_such_id() {
    for title in ["Settings", "Bookmarks", "History"] {
        let state = State {
            title: format!("{title} - Preck"),
            tabs: vec![title.to_owned()],
            address: "https://www.example.org/".to_owned(),
            page_tree: page_tree(true, true),
            ..plain_state()
        };
        let update = build(&state, &Layout::default());
        assert_eq!(automation_ids(&update), [], "{title}");
    }
}

/// A private window with two new tabs, as `--check-private-look` leaves it on Windows: the
/// words of its first page are a document of the window's own, which the check goes into.
#[test]
fn the_words_of_a_private_window_are_a_document_that_the_windows_run_reads() {
    let state = State {
        title: "Private window".to_owned(),
        tabs: vec!["New tab".to_owned(), "New tab".to_owned()],
        active_tab: 1,
        address: String::new(),
        private: true,
        private_page: true,
        ..plain_state()
    };
    let update = build(&state, &Layout::default());
    // The file gives the empty address field no value.
    let text = uia_lines(&update).replace(" value=\"\"", "");
    let expected = include_str!("../../../uia-expected-tree-private.txt")
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    assert_eq!(text, expected, "this is what the tree says:\n{text}");
    let words = node_named(&update, Role::Document, "Private window");
    assert_eq!(words.author_id(), Some("own-page:about:newtab"));
}
