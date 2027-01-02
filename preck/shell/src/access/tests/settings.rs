// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of settings in the accessibility tree.

use super::*;

#[test]
fn a_node_of_another_part_of_the_window_is_no_item_of_settings() {
    assert_eq!(settings_item_of(settings_node(0)), Some(0));
    for node in [
        side_node(crate::sidebar::Entry::History),
        bookmarks_node(0),
        history_node(0),
        answer_node(crate::permission::Answer::Block),
    ] {
        assert_eq!(settings_item_of(node), None, "{node:?}");
    }
}

#[test]
fn the_page_of_settings_is_a_document_in_the_page_group_with_its_categories_and_controls() {
    let update = build(&settings_state(), &Layout::default());
    let text = uia_lines(&update);
    // What the Windows run compares with what UI Automation reports of the window
    // (`preck/shell/uia-expected-settings-tree.txt`, issue #285).
    let mut expected = include_str!("../../../uia-expected-settings-tree.txt")
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    // The file is the window on Windows. The group "Pages" with its switch for content
    // processes is there only (issue #2584).
    if !cfg!(windows) {
        let from = expected.find("      Text \"Pages\"\n").expect("the group");
        let to = expected.find("      Text \"Network\"\n").expect("the next");
        expected.replace_range(from..to, "");
    }
    assert_eq!(
        text, expected,
        "the tree of the page of settings differs from preck/shell/uia-expected-settings-tree.txt; \
         this is what the tree says:\n{text}"
    );
}

/// The tree of the page of settings with a place for the page, and one for every item that
/// is drawn as a widget (what the survey finds), as the window gives them.
fn settings_update_with_places() -> (State, TreeUpdate) {
    let state = settings_state();
    let mut layout = Layout::default();
    layout
        .parts
        .insert(Part::Page, Rect::new(6.0, 82.0, 906.0, 682.0));
    let items = &state.settings.as_ref().expect("a page of settings").items;
    for (index, item) in items.iter().enumerate() {
        let drawn = !matches!(
            item.kind,
            SettingsKind::Document |
                SettingsKind::Categories |
                SettingsKind::Dialog |
                SettingsKind::Group
        );
        if drawn {
            let top = 100.0 + 30.0 * index as f64;
            layout.parts.insert(
                Part::Settings(index),
                Rect::new(20.0, top, 300.0, top + 24.0),
            );
        }
    }
    let update = build(&state, &layout);
    (state, update)
}

#[test]
fn the_categories_say_their_place_as_accesskit_and_the_adapters_read_it() {
    // AccessKit counts places from zero and the adapters add one; the size of the set is
    // read from the list that holds the set, not from each member (issue #285, rule ED1).
    let (_, update) = settings_update_with_places();
    let nodes: HashMap<NodeId, &Node> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let list = nodes
        .values()
        .find(|node| node.role() == Role::List && node.label() == Some("Categories"))
        .expect("the list of categories");
    assert_eq!(list.size_of_set(), Some(7));
    let places: Vec<(Option<&str>, Option<usize>, Option<usize>)> = list
        .children()
        .iter()
        .map(|child| {
            let node = nodes[child];
            (node.label(), node.position_in_set(), node.size_of_set())
        })
        .collect();
    assert_eq!(places.len(), 7);
    for (index, (name, place, size)) in places.iter().enumerate() {
        assert_eq!(*place, Some(index), "the place of {name:?}");
        assert_eq!(*size, None, "a member does not carry the size of the set");
    }
    assert_eq!(places[0].0, Some("General"));
    assert_eq!(places[6].0, Some("About"));
}

#[test]
fn every_item_of_the_page_of_settings_has_a_place_on_the_screen() {
    // Narrator's focus rectangle and Magnifier's tracking follow the node that has the
    // keyboard: a node with no place sends them to the corner of the screen.
    let (state, update) = settings_update_with_places();
    let first = settings_node(0).0;
    let count = state.settings.as_ref().expect("a page").items.len() as u64;
    let mut seen = 0;
    for (id, node) in &update.nodes {
        if id.0 >= first && id.0 < first + count {
            seen += 1;
            let bounds = node
                .bounds()
                .unwrap_or_else(|| panic!("{:?} {:?} has no place", node.role(), node.label()));
            assert!(
                bounds.width() > 0.0 && bounds.height() > 0.0,
                "{:?} {:?} has an empty place",
                node.role(),
                node.label()
            );
        }
    }
    assert_eq!(seen, count);
    // The item that has the keyboard has the place that the survey found for it.
    let keyboard = state
        .settings
        .as_ref()
        .and_then(|settings| settings.keyboard)
        .expect("an item has the keyboard");
    let (_, focused) = update
        .nodes
        .iter()
        .find(|(id, _)| *id == settings_node(keyboard))
        .expect("the node");
    assert_eq!(
        focused.bounds().map(|rect| rect.y0),
        Some(100.0 + 30.0 * keyboard as f64)
    );
}

/// "Details" of a search engine offers the one of Expand and Collapse that changes it (issue
/// #2689).
#[test]
fn details_of_an_engine_offers_to_expand_or_to_collapse() {
    use crate::settings::describe::describe;
    use crate::settings::page::{Facts, OpenAt, Page, Stop};
    use crate::settings::profile::Profile;
    use crate::settings::tree::Cat;
    use crate::settings::window;
    let context = window::context();
    let mut page = Page::open(
        context.clone(),
        window::keymap(),
        Profile::new(&context),
        Facts::default(),
        OpenAt::Menu,
    );
    page.show_category(Cat::Search);
    page.click(Stop::Details("brave"));
    let mut state = settings_state();
    state.settings = Some(SettingsTree {
        items: describe(&page),
        keyboard: None,
    });
    let update = build(&state, &Layout::default());
    let offers = |name: &str| {
        let (_, node) = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(name))
            .expect(name);
        (
            node.supports_action(Action::Expand),
            node.supports_action(Action::Collapse),
        )
    };
    assert_eq!(offers("Details of Brave Search"), (false, true));
    assert_eq!(offers("Details of Mojeek"), (true, false));
}
