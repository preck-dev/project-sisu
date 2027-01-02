// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of site panel in the accessibility tree.

use super::*;

#[test]
fn the_site_button_has_its_name_and_its_description_and_nothing_beside_it() {
    // Rules SA1 and SA3: the name never changes; the words "Not secure" and the number are
    // part of the button, and in no node of their own.
    let state = state();
    let update = build(&state, &layout());
    let button = node_named(&update, Role::Button, "Site information");
    assert_eq!(
        button.description(),
        Some(
            "Not secure. The connection to this site is not encrypted. Blocking is on. 3 requests blocked on this page."
        )
    );
    assert_eq!(button.is_expanded(), Some(false));
    assert!(button.supports_action(Action::Click));
    assert!(button.supports_action(Action::Focus));
    for (_, node) in &update.nodes {
        assert!(
            node.value() != Some(strings::NOT_SECURE) && node.label() != Some("Not secure"),
            "the words are not an element of their own"
        );
    }
    // The toolbar's order: Back, Forward, Reload, the site button, the address field, the star,
    // and at the right end the menu button.
    let toolbar = update
        .nodes
        .iter()
        .find(|(id, _)| *id == TOOLBAR)
        .expect("the toolbar");
    assert_eq!(
        toolbar.1.children(),
        [
            BACK,
            FORWARD,
            RELOAD,
            SITE_BUTTON,
            ADDRESS,
            STAR,
            MENU_BUTTON
        ]
    );
    // Whatever the page, the tree is one AccessKit's reader accepts.
    read(&state, &layout());
}

#[test]
fn the_site_button_says_when_its_panel_is_open() {
    let mut state = state();
    open_panel(&mut state, View::Main, 11);
    let update = build(&state, &layout());
    assert_eq!(
        node_named(&update, Role::Button, "Site information").is_expanded(),
        Some(true)
    );
}

#[test]
fn the_panel_is_a_dialog_with_a_heading_groups_and_a_switch() {
    let mut state = state();
    open_panel(&mut state, View::Main, 11);
    state.focus = Focus::Heading;
    let update = build(&state, &layout());
    // Rule SA4: a dialog named "Site information", described by the first line about the
    // connection and the sentence about blocking.
    let dialog = node_named(&update, Role::Dialog, "Site information");
    assert_eq!(
        dialog.description(),
        Some("The connection is encrypted. Blocking is on. 11 requests blocked on this page.")
    );
    // The heading is the site name, has the keyboard, and the window's tree says so.
    assert_eq!(
        node_named(&update, Role::Heading, "example.org").label(),
        Some("example.org")
    );
    assert_eq!(update.focus, PANEL_HEADING);
    for group in [
        "Connection",
        "Blocking",
        "What this site may do",
        "Site not working?",
        "Settings",
    ] {
        node_named(&update, Role::Group, group);
    }
    // Rule SA8: the switch has its own type, a name that does not change, and a state.
    let switch = node_named(&update, Role::Switch, "Block ads and trackers on this site");
    assert_eq!(switch.toggled(), Some(Toggled::True));
    assert_eq!(
        switch.description(),
        Some("Changing this reloads the page.")
    );
    // Rule SA5: "Show" is named for the word that is drawn, and the sentence beside it is its
    // description.
    let show = node_named(&update, Role::Button, "Show what was blocked");
    assert_eq!(show.description(), Some("11 requests blocked on this page"));
    // The window's tree and the panel's are one tree that the reader accepts, with the
    // keyboard on each control in turn.
    for control in state.panel.as_ref().expect("a panel").controls() {
        state.focus = Focus::Panel(control);
        assert_eq!(build(&state, &layout()).focus, control_node(control));
        read(&state, &layout());
    }
}

#[test]
fn the_list_of_what_was_blocked_is_a_list_of_buttons_and_items() {
    use preck_blocker::policy::Cause;
    use preck_blocker::{Answer, RequestKind};

    use crate::counter::Counter;
    let mut counter = Counter::new();
    for _ in 0..3 {
        counter.answered(
            Cause::Page,
            Answer::Stop,
            RequestKind::Image,
            "https://tracker.example/pixel.gif?n=1",
        );
    }
    let list = counter.list();
    let open = [0];
    let page = Facts {
        address: "https://example.org/",
        connection: Connection::Encrypted,
        blocking: Some(Blocking::On),
        count: counter.count(),
        waiting: None,
        view: View::List,
        list: Some(&list),
        open: &open,
    };
    let mut state = state();
    state.panel = Some(Panel::new(&page));
    let update = build(&state, &layout());
    // Rule SA9.
    let list_node = node_named(&update, Role::List, "Blocked on this page");
    assert_eq!(
        list_node.description(),
        Some("3 requests to 1 site were blocked on this page.")
    );
    let site = node_named(&update, Role::Button, "tracker.example, 3 requests");
    assert_eq!(site.is_expanded(), Some(true));
    node_named(
        &update,
        Role::ListItem,
        "image, https://tracker.example/pixel.gif?n=1, 3 times",
    );
    read(&state, &layout());
}

#[test]
fn the_question_before_clearing_is_read_at_cancel() {
    // Rules SD3 and SA10.
    let mut state = state();
    state.panel = Some(Panel::new(&Facts {
        address: "https://www.example.org/",
        connection: Connection::Encrypted,
        blocking: Some(Blocking::On),
        count: 0,
        waiting: None,
        view: View::Clear,
        list: None,
        open: &[],
    }));
    state.focus = Focus::Panel(Control::ClearCancel);
    let update = build(&state, &layout());
    assert_eq!(update.focus, control_node(Control::ClearCancel));
    node_named(
        &update,
        Role::Heading,
        "Clear cookies and data for example.org?",
    );
    let cancel = node_named(&update, Role::Button, "Cancel");
    assert_eq!(
        cancel.description(),
        Some(
            "Clear cookies and data for example.org? You will be signed out of example.org, \
             and what it has stored on this computer will be removed. Open pages of \
             example.org will be reloaded."
        )
    );
    node_named(&update, Role::Button, "Clear");
    read(&state, &layout());
}

#[test]
fn a_control_of_the_panel_and_its_node_stand_for_each_other() {
    for control in [
        Control::Switch,
        Control::Show,
        Control::Reload,
        Control::StepOne,
        Control::Back,
        Control::CopyList,
        Control::UpdateList,
        Control::Site(0),
        Control::Site(7),
        Control::Embedded,
        Control::NewTabs,
        Control::Settings,
        Control::ClearData,
        Control::ClearCancel,
        Control::ClearConfirm,
    ] {
        assert_eq!(control_of(control_node(control)), Some(control));
        assert_eq!(
            focus_of(control_node(control), 1),
            Some(Focus::Panel(control))
        );
    }
    assert_eq!(focus_of(SITE_BUTTON, 1), Some(Focus::Site));
    assert_eq!(focus_of(PANEL_HEADING, 1), Some(Focus::Heading));
    // The dialog is not a control, and the nodes of the address field's text are not either.
    assert_eq!(control_of(PANEL), None);
    assert_eq!(control_of(NodeId(ADDRESS_TEXT)), None);
}

#[test]
fn the_label_after_a_blocked_request_is_a_button_beside_the_site_button() {
    // Rule PS6 and the table of section 12: a button named by its words, described "Opens
    // Site information.", between the site button and the address field.
    let state = State {
        blocked: Some("Location blocked".to_owned()),
        ..state()
    };
    let update = build(&state, &Layout::default());
    let text = uia_lines(&update);
    let names: Vec<&str> = text.lines().map(str::trim).collect();
    let site = names
        .iter()
        .position(|line| *line == "Button \"Site information\"")
        .expect("the site button");
    assert_eq!(names[site + 1], "Button \"Location blocked\"");
    assert!(names[site + 2].starts_with("Edit \"Address\""));
    let nodes: HashMap<NodeId, &Node> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    assert_eq!(
        nodes[&BLOCKED].description(),
        Some("Opens Site information.")
    );
}
