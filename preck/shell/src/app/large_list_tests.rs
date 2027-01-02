// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What an assistive tool can do on a page of the window's own with thousands of rows (issue
//! #2783).

use std::collections::HashSet;

use accesskit::{ActionRequest, Role, TreeId};

use super::*;
use crate::bookmarks::page::OpenAt;

#[test]
fn a_press_on_the_last_of_six_thousand_bookmarks_opens_it() {
    let system = look::System {
        dark: false,
        contrast: appearance::contrast(),
    };
    let (mut app, _) = App::without_engine(Options::default(), system);
    {
        let mut bookmarks = app.bookmarks.bookmarks.borrow_mut();
        for number in 1..=6_000 {
            let address = format!("https://example.org/{number}");
            bookmarks
                .add_link(&[], &format!("Page {number}"), &address, 0)
                .expect("the top takes a link");
        }
    }
    app.show_bookmarks(OpenAt::Top);

    let update = access::build(&app.access_state(), &access::Layout::default());
    // A node that is there twice makes the whole update be left out.
    let mut seen = HashSet::new();
    for (id, _) in &update.nodes {
        assert!(seen.insert(*id), "{id:?} is there twice");
    }
    let (last, _) = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Button && node.label() == Some("Page 6000"))
        .expect("the button of the last row");

    let _ = app.access_action(ActionRequest {
        action: AccessAction::Click,
        target_tree: TreeId::ROOT,
        target_node: *last,
        data: None,
    });
    assert_eq!(app.tabs.active().address, "https://example.org/6000");
    assert_eq!(app.tabs.active().content, Content::Web);
}
