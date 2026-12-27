// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of controls in the accessibility tree.

use super::*;

#[test]
fn every_control_of_the_table_has_a_node_with_its_role() {
    let found = everything(&state());
    for control in strings::CONTROLS {
        let role = role_of(control.role);
        // A tab is named for the words on it, and the table names the kind.
        if control.role == strings::Role::Tab {
            assert!(
                found.iter().any(|(r, n, _)| *r == role && n.is_some()),
                "no node of role {role:?} for {control:?}"
            );
        } else {
            assert!(
                named(&found, role, control.name),
                "no node named {:?} of role {role:?} for {control:?}\n{}",
                control.name,
                outline(&build(&state(), &layout()))
            );
        }
    }
    let update = build(&state(), &layout());
    assert_eq!(
        missing_controls(&update),
        Vec::<&str>::new(),
        "{}",
        outline(&update)
    );
}

#[test]
fn a_tree_that_lacks_a_control_is_noticed() {
    let mut state = state();
    state.tabs.clear();
    assert_eq!(missing_controls(&build(&state, &layout())), [strings::TAB]);
    // Whatever the layout, the controls are there: the places are only for magnifiers.
    let update = build(&State::default(), &Layout::default());
    assert_eq!(missing_controls(&update), [strings::TAB]);
}

#[test]
fn every_button_has_the_name_of_its_command() {
    let found = everything(&state());
    for command in BUTTONS {
        assert!(
            named(&found, Role::Button, command.label()),
            "no button named {:?}",
            command.label()
        );
    }
}

#[test]
fn every_command_has_a_button_or_says_it_has_none() {
    // The commands with no button of the toolbar are the keys, the address field's own Enter,
    // and the two of the site button, which has a node of its own.
    let without: Vec<Command> = Command::ALL
        .into_iter()
        .filter(|command| button_node(*command).is_none())
        .collect();
    assert_eq!(
        without,
        [
            Command::GoToAddress,
            Command::FocusAddress,
            Command::Cancel,
            Command::NextControl,
            Command::PreviousControl,
            Command::SwitchPane,
            Command::PressFocused,
            Command::ShowSiteInformation,
            Command::ToggleBlocking,
            Command::OpenSettings,
            Command::BookmarkPage,
            Command::ShowBookmarks,
            Command::ShowHistory,
            Command::ClearBrowsingData,
            Command::CloseTab,
            Command::NextTab,
            Command::PreviousTab,
            Command::ReopenTab,
            Command::MoveTabLeft,
            Command::MoveTabRight,
            Command::GoToTab(1),
            Command::GoToTab(2),
            Command::GoToTab(3),
            Command::GoToTab(4),
            Command::GoToTab(5),
            Command::GoToTab(6),
            Command::GoToTab(7),
            Command::GoToTab(8),
            Command::GoToLastTab,
            Command::Find,
            Command::ZoomIn,
            Command::ZoomOut,
            Command::OpenDownloads,
            Command::NewWindow,
            Command::CloseWindow,
            Command::NewPrivateWindow
        ]
    );
    for command in Command::ALL {
        assert_eq!(
            button_node(command).is_some(),
            BUTTONS.contains(&command) ||
                [
                    Command::NewTab,
                    Command::FindPrevious,
                    Command::FindNext,
                    Command::FindClose,
                    Command::ZoomReset
                ]
                .contains(&command),
            "{command:?}"
        );
    }
}

#[test]
fn a_node_finds_its_command_and_only_a_button_does() {
    for command in BUTTONS {
        let node = button_node(command).expect("a button");
        assert_eq!(command_of(node), Some(command));
    }
    for command in [
        Command::FindPrevious,
        Command::FindNext,
        Command::FindClose,
        Command::ZoomReset,
    ] {
        let node = button_node(command).expect("a button");
        assert_eq!(command_of(node), Some(command));
        assert_eq!(focus_of(node, 1), Some(Focus::Button(command)));
    }
    assert_eq!(focus_of(FIND_FIELD, 1), Some(Focus::Find));
    assert_eq!(node_of(Focus::Find), FIND_FIELD);
    assert_eq!(command_of(ADDRESS), None);
    assert_eq!(command_of(PAGE), None);
}

#[test]
fn a_button_that_cannot_be_used_is_disabled_and_the_others_can_be_pressed() {
    let tree = read(&state(), &layout());
    let tree_state = tree.state();
    let node = |id| {
        tree_state
            .node_by_tree_local_id(id, TreeId::ROOT)
            .expect("a button")
    };
    assert!(!node(BACK).is_disabled());
    assert!(node(BACK).data().supports_action(Action::Click));
    assert!(node(FORWARD).is_disabled());
    assert!(!node(FORWARD).data().supports_action(Action::Click));
    assert!(node(RELOAD).data().supports_action(Action::Click));
}

#[test]
fn the_status_is_a_live_region_with_its_text() {
    let mut state = state();
    let tree = read(&state, &layout());
    let tree_state = tree.state();
    let status = tree_state
        .node_by_tree_local_id(STATUS, TreeId::ROOT)
        .expect("the status line");
    assert_eq!(status.role(), Role::Status);
    assert_eq!(status.label().as_deref(), Some("Status"));
    assert_eq!(status.live(), Live::Polite);
    assert!(named(&everything(&state), Role::Label, "Loading..."));

    // With nothing to say, the line is still there, and says nothing.
    state.status = None;
    let found = everything(&state);
    assert!(named(&found, Role::Status, "Status"));
    assert!(!named(&found, Role::Label, "Loading..."));
}

#[test]
fn every_tab_is_named_for_its_words_and_the_active_one_is_selected() {
    let mut state = state();
    state.tabs = vec!["Page one".to_owned(), "New tab".to_owned()];
    state.active_tab = 1;
    let tree = read(&state, &layout());
    let tree_state = tree.state();
    let first = tree_state
        .node_by_tree_local_id(NodeId(TAB_FIRST), TreeId::ROOT)
        .expect("the first tab");
    let second = tree_state
        .node_by_tree_local_id(NodeId(TAB_FIRST + 1), TreeId::ROOT)
        .expect("the second tab");
    assert_eq!(first.role(), Role::Tab);
    assert_eq!(first.label().as_deref(), Some("Page one"));
    assert_eq!(first.is_selected(), Some(false));
    assert_eq!(second.label().as_deref(), Some("New tab"));
    assert_eq!(second.is_selected(), Some(true));
}

#[test]
fn the_row_of_tabs_is_where_its_tabs_are() {
    let mut state = state();
    state.tabs = vec!["Page one".to_owned(), "New tab".to_owned()];
    let mut layout = layout();
    layout.scale = 1.0;
    layout.parts.insert(
        Part::Tab(1),
        Rect {
            x0: 126.0,
            y0: 6.0,
            x1: 200.0,
            y1: 30.0,
        },
    );
    let tree = read(&state, &layout);
    let tree_state = tree.state();
    let row = tree_state
        .node_by_tree_local_id(TAB_LIST, TreeId::ROOT)
        .expect("the row of tabs");
    assert_eq!(
        row.bounding_box(),
        Some(Rect {
            x0: 6.0,
            y0: 6.0,
            x1: 200.0,
            y1: 30.0
        })
    );
}

#[test]
fn every_node_that_a_person_meets_has_a_name() {
    // The words of the window, in a tree with every optional part present.
    let tree = read(&state(), &layout());
    fn check(node: NodeRef) {
        // The title bar is a box round the system menu and the three buttons, which have the
        // names; Windows' own title bar has none either.
        let needs_a_name = !matches!(
            node.role(),
            Role::TextRun | Role::Label | Role::GenericContainer | Role::TitleBar
        );
        if needs_a_name {
            let name = node.label().unwrap_or_default();
            assert!(!name.is_empty(), "a {:?} has no name", node.role());
        }
        for child in node.children() {
            check(child);
        }
    }
    check(tree.state().root());
}

#[test]
fn the_window_has_its_title_and_the_controls_are_in_the_order_they_are_drawn() {
    let tree = read(&state(), &layout());
    let root = tree.state().root();
    assert_eq!(root.role(), Role::Window);
    assert_eq!(root.label().as_deref(), Some("Page one - Preck"));
    let roles: Vec<Role> = root.children().map(|child| child.role()).collect();
    assert_eq!(
        roles,
        [
            Role::TabList,
            Role::TitleBar,
            Role::Toolbar,
            Role::Group,
            Role::Status
        ]
    );
    let toolbar = root.children().nth(2).expect("the toolbar");
    let toolbar_roles: Vec<Role> = toolbar.children().map(|child| child.role()).collect();
    assert_eq!(
        toolbar_roles,
        [
            Role::Button,
            Role::Button,
            Role::Button,
            Role::Button,
            Role::TextInput,
            Role::Button,
            // The menu button.
            Role::Button
        ]
    );
}

#[test]
fn a_control_is_where_the_window_draws_it() {
    let tree = read(&state(), &layout());
    let tree_state = tree.state();
    let back = tree_state
        .node_by_tree_local_id(BACK, TreeId::ROOT)
        .expect("the Back button");
    // Logical (6, 40) to (60, 72), at one and a half physical pixels to a logical one.
    assert_eq!(
        back.bounding_box(),
        Some(Rect {
            x0: 9.0,
            y0: 60.0,
            x1: 90.0,
            y1: 108.0
        })
    );
}

#[test]
fn a_second_tree_is_accepted_after_a_change() {
    let mut state = state();
    let mut tree = read(&state, &layout());
    state.address = "https://example.com/two".to_owned();
    state.status = None;
    state.can_go_forward = true;
    tree.update_and_process_changes(build(&state, &layout()), &mut NoChanges);
    let mut found = Vec::new();
    walk(tree.state().root(), &mut found);
    assert!(found.iter().any(|(role, _, value)| {
        *role == Role::TextInput && value.as_deref() == Some("https://example.com/two")
    }));
}

#[test]
fn no_node_of_the_new_parts_collides_with_another() {
    let mut state = page_of_ours(
        &failure(
            crate::page::LoadFailureKind::Certificate,
            "https://expired.example/",
            "invalid peer certificate: Expired",
        ),
        false,
        true,
    );
    state.line = Some(row(&[line::Button::Copy, line::Button::Close], true));
    open_panel(&mut state, View::Main, 3);
    let update = build(&state, &layout());
    let mut ids: Vec<NodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
    let count = ids.len();
    ids.sort_by_key(|id| id.0);
    ids.dedup();
    assert_eq!(ids.len(), count, "{}", outline(&update));
    // A node of the page's own tree is not mistaken for one of the window's controls.
    assert_eq!(line_button_of(NodeId(OURS_BUTTON)), None);
    assert_eq!(ours_button_of(NodeId(LINE_BUTTON)), None);
    assert_eq!(ours_button_of(NodeId(OURS_TEXT)), None);
}

/// NG1: while a page loads, the reload button's node is a button named "Stop".
#[test]
fn the_reload_button_is_named_stop_while_a_page_loads() {
    for (stop, name) in [(true, "Stop"), (false, "Reload")] {
        let state = State { stop, ..state() };
        let update = build(&state, &Layout::default());
        let (_, node) = update
            .nodes
            .iter()
            .find(|(id, _)| *id == RELOAD)
            .expect("the button");
        assert_eq!(node.label(), Some(name));
        assert_eq!(node.role(), Role::Button);
        assert!(node.supports_action(Action::Click));
    }
}
