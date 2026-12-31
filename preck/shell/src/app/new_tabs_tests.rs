// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with a page that closes its only tab (issue #2490, rule NT10): the engine
//! has taken the page away, and a tab that could not load anything must not stay.

use std::process::Command as Process;
use std::time::{Duration, Instant};

use accesskit::{ActionRequest, NodeId, TreeId};

use super::*;
use crate::permission::Feature;
use crate::start_page::StartPage;

const RUN: &str = "PRECK_SHELL_NEW_TABS_RUN";
const TEST: &str =
    "app::new_tabs_tests::a_page_that_closes_the_only_tab_leaves_a_new_one_that_loads";

fn wait_for(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let started = Instant::now();
    while !done(app) {
        assert!(started.elapsed() < Duration::from_secs(60), "{what}");
        let _ = app.update(Message::Wake);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn one_run() {
    let folder = tempfile::tempdir().expect("a folder");
    let page = "data:text/html,<title>gone</title><script>onload = () => close()</script>";
    let options = Options {
        profile: Some(folder.path().to_owned()),
        address: Some(page.to_owned()),
        ..Options::default()
    };
    let (mut app, _) = App::boot_as(options, WindowKind::Ordinary);
    assert!(app.engine.is_some(), "{:?}", app.problem);
    let first = app.tabs.active().id;
    wait_for(&mut app, "the new tab page", |app| {
        app.tabs.active().id != first
    });
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(app.engine.as_ref().expect("an engine").tab_count(), 1);
    assert!(matches!(
        app.tabs.active().content,
        Content::Start(StartPage::NewTab)
    ));

    // An address typed there is loaded.
    let next = "data:text/html,<title>next</title>";
    let _ = app.update(Message::AddressEdited(next.to_owned()));
    let _ = app.submit_address();
    wait_for(&mut app, "the typed address", |app| {
        app.tabs.active().page.title.as_deref() == Some("next")
    });

    // A press by an assistive tool is a click on the page: the page may then ask for a
    // permission (rule PG1).
    let _ = app.permissions.show(Some("https://example.org/a"));
    app.access.page_tree = Some(TreeId::ROOT);
    let _ = app.page_action(ActionRequest {
        action: AccessAction::Click,
        target_tree: TreeId::ROOT,
        target_node: NodeId(1),
        data: None,
    });
    let _ = app.permissions.request(Feature::Geolocation);
    assert!(app.permissions.question().is_some(), "no question");
}

/// The engine is one for each process, so the test runs in one of its own.
#[test]
fn a_page_that_closes_the_only_tab_leaves_a_new_one_that_loads() {
    if std::env::var_os(RUN).is_some() {
        one_run();
        return;
    }
    let status = Process::new(std::env::current_exe().expect("this program"))
        .args(["--exact", TEST, "--nocapture"])
        .env(RUN, "1")
        .status()
        .expect("started");
    assert!(status.success(), "the run failed");
}
