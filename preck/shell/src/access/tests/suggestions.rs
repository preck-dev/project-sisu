// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of the panel under the address field in the accessibility tree.

use super::*;

const LINE: &str = "Enter: search with Brave Search for “tab”";
const SAID: &str = "Enter: search with Brave Search for “tab”. 1 suggestion";

fn open(announced: &str, rows: &[&str]) -> State {
    let mut state = state();
    state.suggestions = Some(SuggestionList {
        enter: LINE.to_owned(),
        announced: announced.to_owned(),
        rows: rows.iter().map(|row| (*row).to_owned()).collect(),
        highlighted: None,
    });
    state
}

/// What is said in the live region, if there is one and it says anything.
fn status(state: &State) -> Option<String> {
    let tree = read(state, &layout());
    let node = tree
        .state()
        .node_by_tree_local_id(ENTER_STATUS, TreeId::ROOT)
        .expect("the status of the Enter line");
    assert_eq!(node.role(), Role::Status);
    assert_eq!(node.data().live(), Some(Live::Polite));
    node.children().next().and_then(|said| said.value())
}

#[test]
fn the_enter_line_is_a_button_and_is_said_only_after_the_pause() {
    let row = "Tab one, example.org, history";
    let before = open("", &[row]);
    let found = everything(&before);
    assert!(named(&found, Role::Button, LINE), "{found:?}");
    assert!(named(&found, Role::ListBox, "Suggestions"), "{found:?}");
    assert!(named(&found, Role::ListBoxOption, row), "{found:?}");
    assert_eq!(status(&before), None);
    assert_eq!(status(&open(SAID, &[row])).as_deref(), Some(SAID));
}

#[test]
fn with_no_rows_there_is_the_enter_line_and_no_list() {
    let found = everything(&open("", &[]));
    assert!(named(&found, Role::Button, LINE), "{found:?}");
    assert!(
        !found.iter().any(|(role, _, _)| *role == Role::ListBox),
        "{found:?}"
    );
}
