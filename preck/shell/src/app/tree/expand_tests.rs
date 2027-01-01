// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Expand and Collapse of an assistive tool on the pages of the window's own (issue #2706), on a
//! window that has no engine. Each request is given to the window as the adapter gives it, and
//! the controls are read from the tree that the window publishes.

use super::*;
use crate::bookmarks::page::OpenAt as BookmarksAt;
use crate::settings::page::OpenAt;
use crate::settings::tree::Cat;

fn window() -> App {
    let system = look::System {
        dark: false,
        contrast: appearance::contrast(),
    };
    App::without_engine(Options::default(), system).0
}

/// The node of the tree that has this name.
fn named(app: &App, name: &str) -> (accesskit::NodeId, accesskit::Node) {
    access::build(&app.access_state(), &access::Layout::default())
        .nodes
        .into_iter()
        .find(|(_, node)| node.label() == Some(name))
        .unwrap_or_else(|| panic!("no control named {name:?}"))
}

/// Whether the control says it is open, after checking that it offers the one action that
/// changes that.
fn is_open(app: &App, name: &str) -> bool {
    let node = named(app, name).1;
    let open = node.is_expanded().expect("an open or closed state");
    assert_eq!(node.supports_action(AccessAction::Expand), !open, "{name}");
    assert_eq!(node.supports_action(AccessAction::Collapse), open, "{name}");
    open
}

fn ask(app: &mut App, name: &str, action: AccessAction) {
    let target_node = named(app, name).0;
    let _ = app.access_action(ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node,
        data: None,
    });
}

/// Expand twice and Collapse twice, from closed: the second of each finds the state as asked.
fn opens_and_closes(app: &mut App, name: &str) {
    for (action, open) in [
        (AccessAction::Collapse, false),
        (AccessAction::Expand, true),
        (AccessAction::Expand, true),
        (AccessAction::Collapse, false),
        (AccessAction::Collapse, false),
    ] {
        ask(app, name, action);
        assert_eq!(is_open(app, name), open, "{name} after {action:?}");
    }
}

#[test]
fn a_list_of_settings_is_opened_and_closed() {
    let mut app = window();
    app.show_settings(OpenAt::Menu);
    let name = "When the browser starts, open";
    opens_and_closes(&mut app, name);
}

/// Collapse is no choice: the value that the arrows are on is not taken.
#[test]
fn closing_a_list_of_settings_changes_no_setting() {
    let mut app = window();
    app.show_settings(OpenAt::Menu);
    let name = "When the browser starts, open";
    let value = |app: &App| named(app, name).1.value().map(str::to_owned);
    let before = value(&app);
    ask(&mut app, name, AccessAction::Expand);
    app.settings
        .as_mut()
        .expect("the page of settings")
        .press(crate::settings::page::Key::Down);
    app.refresh_settings();
    ask(&mut app, name, AccessAction::Collapse);
    assert!(!is_open(&app, name));
    assert_eq!(value(&app), before);
}

#[test]
fn details_of_an_engine_are_opened_and_closed() {
    let mut app = window();
    app.show_settings(OpenAt::Menu);
    app.settings
        .as_mut()
        .expect("the page of settings")
        .show_category(Cat::Search);
    app.refresh_settings();
    opens_and_closes(&mut app, "Details of Mojeek");
}

#[test]
fn a_folder_and_the_dots_of_a_bookmark_are_opened_and_closed() {
    let mut app = window();
    {
        let mut bookmarks = app.bookmarks.bookmarks.borrow_mut();
        let folder = bookmarks.add_folder(&[], "Kitchen", 1).expect("a folder");
        bookmarks
            .add_link(&folder, "Bread", "https://example.org/bread", 2)
            .expect("a bookmark");
    }
    app.show_bookmarks(BookmarksAt::Top);
    // A folder is open until it is closed.
    ask(&mut app, "Kitchen", AccessAction::Expand);
    assert!(is_open(&app, "Kitchen"));
    ask(&mut app, "Kitchen", AccessAction::Collapse);
    assert!(!is_open(&app, "Kitchen"));
    opens_and_closes(&mut app, "Kitchen");
    ask(&mut app, "Kitchen", AccessAction::Expand);
    opens_and_closes(&mut app, "More for Bread");
}

#[test]
fn the_dots_of_a_page_of_history_are_opened_and_closed() {
    let mut app = window();
    app.history.history.borrow_mut().visit(
        "https://example.org/bread",
        Some("Bread"),
        crate::history::now(),
    );
    app.show_history();
    opens_and_closes(&mut app, "More for Bread");
}

/// A greyed list cannot be opened, and offers neither.
#[test]
fn a_greyed_list_of_settings_offers_neither() {
    let mut app = window();
    app.show_settings(OpenAt::Menu);
    let page = app.settings.as_mut().expect("the page of settings");
    page.choose("appearance.palette", "kaamos");
    page.show_category(Cat::Appearance);
    app.refresh_settings();
    let name = crate::strings::settings::THEME_NAME;
    let node = named(&app, name).1;
    assert!(!node.supports_action(AccessAction::Expand));
    assert!(!node.supports_action(AccessAction::Collapse));
    ask(&mut app, name, AccessAction::Expand);
    assert_eq!(named(&app, name).1.is_expanded(), Some(false));
}
