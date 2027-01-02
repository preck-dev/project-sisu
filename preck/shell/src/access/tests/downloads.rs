// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of downloads in the accessibility tree.

use super::*;

/// The window as the Windows run reads it after a file came from the loopback server: the
/// button after the address field, and the page of downloads with the one row.
fn downloads_state(panel: bool, page: bool) -> State {
    use crate::download::{Entry, State as Row};
    use crate::download_list::List;
    use crate::download_page::{Bar, Screen};

    let mut list = List::in_memory();
    list.add(Entry {
        id: 0,
        name: "download-sample.bin".to_owned(),
        folder: "/tmp".to_owned(),
        url: "http://127.0.0.1:8732/download-sample.bin".to_owned(),
        ask_url: String::new(),
        host: "127.0.0.1:8732".to_owned(),
        state: Row::Finished,
        received: 56,
        total: Some(56),
        accepts_ranges: false,
        validator: None,
        referrer: None,
        repeatable: true,
        started: 0,
    });
    let zone = jiff::tz::TimeZone::system();
    let screen = Screen::page(&list).arranged("", &zone, crate::history::now());
    State {
        title: "Downloads - Preck".to_owned(),
        tabs: vec!["Downloads".to_owned()],
        address: "about:downloads".to_owned(),
        status: None,
        private: false,
        private_page: false,
        page_stops: if page { screen.stops().len() } else { 0 },
        downloads: Bar::of(&list, panel),
        downloads_page: page.then_some(screen),
        focus: Focus::Page,
        ..state()
    }
}

/// The list of downloads has no upper end, and its numbers must not run into others (issue
/// #2783).
#[test]
fn a_page_of_thousands_of_downloads_has_no_node_twice() {
    use crate::download_page::Screen;

    let mut list = crate::download_list::List::in_memory();
    for _ in 0..10_001 {
        list.add(crate::download::Entry {
            id: 0,
            name: "a".to_owned(),
            folder: "/tmp".to_owned(),
            url: "http://example.org/a".to_owned(),
            ask_url: String::new(),
            host: "example.org".to_owned(),
            state: crate::download::State::Finished,
            received: 1,
            total: Some(1),
            accepts_ranges: false,
            validator: None,
            referrer: None,
            repeatable: true,
            started: 0,
        });
    }
    let screen = Screen::page(&list).arranged("", &jiff::tz::TimeZone::UTC, 0);
    let last_stop = screen.stops().len() - 1;
    let state = State {
        downloads_page: Some(screen),
        ..downloads_state(false, true)
    };
    let update = build(&state, &Layout::default());
    let mut seen = std::collections::HashSet::new();
    for (id, _) in &update.nodes {
        assert!(seen.insert(*id), "{id:?} is there twice");
    }
    // The last button is still told from every other control.
    assert!(seen.contains(&ours_button_node(last_stop)));
    for index in [last_stop, 1_000_000] {
        assert_eq!(
            focus_of(ours_button_node(index), 1),
            Some(Focus::Stop(index))
        );
    }
    // The buttons, the rows and their words are numbered above every range that has an end.
    // Rows or words alone would meet another range only after far more downloads than here.
    let bounded_end = SELECT_OPTION + SELECT_SPAN;
    assert!(ours_button_node(0).0 >= bounded_end);
    let mut rows = 0;
    for (id, node) in &update.nodes {
        if node.role() == accesskit::Role::ListItem {
            rows += 1;
            assert!(id.0 >= bounded_end, "the row {id:?}");
            let words = node.children()[0];
            assert!(words.0 >= bounded_end, "the words {words:?}");
        }
    }
    assert_eq!(rows, 10_001);
}

/// A node that is there twice makes the whole update be left out.
#[test]
fn the_new_tab_page_and_the_panel_of_downloads_share_no_node() {
    let state = State {
        address: String::new(),
        page_stops: 2,
        start: Some(crate::access::StartTree {
            stops: vec![
                ("one.example".to_owned(), None),
                ("Add a site".to_owned(), None),
            ],
            tiles: 1,
            note: Some("Removed".to_owned()),
            blocked: Some(3),
            closed: Vec::new(),
            search: Some(("Search".to_owned(), String::new())),
            customising: true,
            panel: vec![crate::access::StartChoice {
                name: "Cards".to_owned(),
                on: true,
                one_of: false,
            }],
        }),
        ..downloads_state(true, false)
    };
    let update = build(&state, &Layout::default());
    let mut seen = std::collections::HashSet::new();
    for (id, _) in &update.nodes {
        assert!(seen.insert(*id), "{id:?} is there twice");
    }
    for name in ["one.example", "Add a site"] {
        node_named(&update, Role::Button, name);
    }
    node_named(&update, Role::Dialog, "Downloads");
}

#[test]
fn the_page_of_downloads_is_a_document_with_the_row_its_buttons_and_the_one_that_clears() {
    // What the Windows run compares with the window is
    // preck/shell/uia-expected-tree-downloads.txt: the same file, read here as UI Automation
    // would name each control.
    let update = build(&downloads_state(false, true), &Layout::default());
    let text = uia_lines(&update);
    let expected = include_str!("../../../uia-expected-tree-downloads.txt")
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    // The address field holds `about:downloads` there, as it does in the file, and the
    // tab is named for the page.
    assert_eq!(
        text, expected,
        "the tree of the page of downloads differs from preck/shell/uia-expected-tree-downloads.txt; \
         this is what the tree says:\n{text}"
    );
    // The keyboard reaches each button of the page: they are the stops of a page of ours.
    let stops = crate::download_page::Screen::page(&{
        let mut list = crate::download_list::List::in_memory();
        list.add(crate::download::Entry {
            id: 0,
            name: "a".to_owned(),
            folder: "/tmp".to_owned(),
            url: "http://example.org/a".to_owned(),
            ask_url: String::new(),
            host: "example.org".to_owned(),
            state: crate::download::State::Finished,
            received: 1,
            total: Some(1),
            accepts_ranges: false,
            validator: None,
            referrer: None,
            repeatable: true,
            started: 0,
        });
        list
    })
    .stops()
    .len();
    assert_eq!(
        stops, 6,
        "Search, Clear the list, Open folder, Open, Show in folder, the three dots"
    );
    assert_eq!(ours_button_of(ours_button_node(3)), Some(3));
}

/// The panel hangs over whatever page the tab shows. A node id that is there twice makes the
/// whole update be dropped.
#[test]
fn the_downloads_panel_over_the_new_tab_page_has_no_node_id_twice() {
    let state = State {
        start: Some(StartTree {
            stops: vec![("Example".to_owned(), None)],
            tiles: 1,
            note: Some("Removed".to_owned()),
            blocked: Some(1),
            closed: vec!["Closed".to_owned()],
            ..StartTree::default()
        }),
        ..downloads_state(true, false)
    };
    let update = build(&state, &Layout::default());
    let mut seen = std::collections::HashSet::new();
    for (id, _) in &update.nodes {
        assert!(seen.insert(*id), "{id:?} is there twice");
    }
}

#[test]
fn the_menu_of_a_row_puts_remove_under_its_three_dots() {
    let mut state = downloads_state(false, true);
    let closed = build(&state, &Layout::default());
    let dots = node_named(&closed, Role::Button, "More for download-sample.bin");
    assert_eq!(dots.is_expanded(), Some(false));
    assert!(dots.supports_action(Action::Expand));
    let screen = state.downloads_page.as_mut().expect("the page");
    screen.menu = Some(screen.rows[0].id);
    let open = build(&state, &Layout::default());
    assert_eq!(
        node_named(&open, Role::Button, "More for download-sample.bin").is_expanded(),
        Some(true)
    );
    assert!(uia_lines(&open).contains("Button \"Remove from the list: download-sample.bin\""));
}

#[test]
fn the_downloads_button_and_its_panel_are_a_button_that_expands_and_a_dialog_with_a_list() {
    // Without the panel: a button after the address field that can be opened.
    let closed = build(&downloads_state(false, false), &Layout::default());
    let button = node_named(&closed, Role::Button, "Downloads");
    assert!(button.supports_action(Action::Click));
    assert!(button.supports_action(Action::Focus));
    assert_eq!(button.is_expanded(), Some(false));
    assert!(
        !closed
            .nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Dialog && node.label() == Some("Downloads")),
        "no panel while it is shut"
    );
    // With it: a dialog named for the button, holding the list, the buttons of the row named
    // for what they do and to which file, then "Show all downloads" and "Clear the list".
    let open = build(&downloads_state(true, false), &Layout::default());
    assert_eq!(
        node_named(&open, Role::Button, "Downloads").is_expanded(),
        Some(true)
    );
    let text = uia_lines(&open);
    for line in [
        "Window \"Downloads\"",
        "List \"Downloads\"",
        "ListItem \"download-sample.bin\"",
        "Text \"56 B, finished. From 127.0.0.1:8732\"",
        "Button \"Open: download-sample.bin\"",
        "Button \"Show in folder: download-sample.bin\"",
        "Button \"More for download-sample.bin\"",
        "Button \"Show all downloads\"",
        "Button \"Clear the list\"",
        "Text \"The files stay where they are.\"",
    ] {
        assert!(text.contains(line), "{line} is not in\n{text}");
    }
    // The keyboard is on the panel's buttons by their number, and on the button.
    assert_eq!(focus_of(DOWNLOADS_BUTTON, 1), Some(Focus::Downloads));
    assert_eq!(node_of(Focus::Downloads), DOWNLOADS_BUTTON);
    for index in 0..5 {
        assert_eq!(
            focus_of(download_panel_stop_node(index), 1),
            Some(Focus::Download(index))
        );
        assert_eq!(
            node_of(Focus::Download(index)),
            download_panel_stop_node(index)
        );
        assert_eq!(
            download_panel_stop_of(download_panel_stop_node(index)),
            Some(index)
        );
    }
    assert_eq!(download_panel_stop_of(ours_button_node(0)), None);
}
