// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of report in the accessibility tree.

use super::*;

fn report_state(page: &crate::report_page::ReportPage) -> State {
    let screen = page.screen();
    State {
        title: format!("{} - Preck", screen.heading),
        tabs: vec![screen.heading.to_owned()],
        private: false,
        private_page: false,
        page_stops: screen.stops.len(),
        focus: Focus::Stop(0),
        report: Some(screen),
        status: None,
        page_tree: page_tree(true, false),
        ..state()
    }
}

/// Rules NA1 to NA4 of the report page: a document named by its heading, with the choices as
/// radio buttons in a group that says which is chosen, the description as a field, the ticks as
/// check boxes in a group, the report as a field that is read and not written, and each
/// button as a button; "Copied. Nothing was sent." is a status that appears after Copy.
#[test]
fn the_report_page_is_a_document_of_groups_fields_ticks_and_buttons() {
    use crate::broken::report::{Facts, Problem, Tick};
    use crate::report_page::ReportPage;

    let facts = Facts::site(
        "example.org",
        "https://example.org/a",
        "1.4.2",
        "linux-x86_64",
    );
    let mut page = ReportPage::new(facts);
    page.choose(Problem::of(crate::broken::report::Kind::Site)[1]);
    page.toggle(Tick::Page);
    page.describe("The page stays blank.");
    let state = report_state(&page);
    let tree = read(&state, &layout());
    let tree_state = tree.state();
    let document = tree_state
        .node_by_tree_local_id(REPORT, TreeId::ROOT)
        .expect("the report page");
    assert_eq!(document.role(), Role::Document);
    assert_eq!(
        document.label().as_deref(),
        Some("Report a site that does not work")
    );
    let below: Vec<(Role, Option<String>)> = document
        .children()
        .map(|child| {
            let name = if child.label_comes_from_value() {
                child.value()
            } else {
                child.label()
            };
            (child.role(), name)
        })
        .collect();
    let roles: Vec<Role> = below.iter().map(|(role, _)| *role).collect();
    assert!(roles.contains(&Role::RadioGroup), "{below:?}");
    assert!(roles.contains(&Role::TextInput), "{below:?}");
    assert!(roles.contains(&Role::MultilineTextInput), "{below:?}");
    assert!(roles.contains(&Role::Group), "{below:?}");
    assert!(roles.contains(&Role::Button), "{below:?}");
    // The group of choices says which is chosen, and the field holds what was written.
    let group = tree_state
        .node_by_tree_local_id(ours_button_node(0), TreeId::ROOT)
        .expect("the group");
    let toggled: Vec<bool> = group
        .children()
        .map(|radio| radio.toggled() == Some(Toggled::True))
        .collect();
    assert_eq!(
        toggled.iter().filter(|chosen| **chosen).count(),
        1,
        "{toggled:?}"
    );
    assert!(toggled[1]);
    let described = tree_state
        .node_by_tree_local_id(ours_button_node(1), TreeId::ROOT)
        .expect("the description");
    assert_eq!(described.value().as_deref(), Some("The page stays blank."));
    // The report is read and not written, and is the text of the page.
    let at = page
        .screen()
        .stops
        .iter()
        .position(|s| *s == ReportStop::Text)
        .unwrap();
    let text = tree_state
        .node_by_tree_local_id(ours_button_node(at), TreeId::ROOT)
        .expect("the report");
    assert!(text.is_read_only());
    assert_eq!(text.value(), Some(page.text()));
    // After Copy, a status says so, once.
    assert!(
        tree_state
            .node_by_tree_local_id(REPORT_COPIED, TreeId::ROOT)
            .is_none()
    );
    let copy = page
        .screen()
        .stops
        .iter()
        .position(|s| *s == ReportStop::Copy)
        .unwrap();
    page.press(copy);
    let tree = read(&report_state(&page), &layout());
    let status = tree
        .state()
        .node_by_tree_local_id(REPORT_COPIED, TreeId::ROOT)
        .expect("the status");
    assert_eq!(status.role(), Role::Status);
}
