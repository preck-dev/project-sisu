// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The site button's panel names a site only while a page of it is shown (issue #2914). No
//! engine and no display are needed.

use super::*;
use crate::page::{LoadFailure, LoadFailureKind};
use crate::panel::Control;
use crate::site_state::Seen;

const PAGE: &str = "https://shop.example.org/basket";

/// An ordinary window whose tab has `PAGE` in the address field and reports `url`, with the
/// panel open, and a page that sent for another site and asked for a tab.
fn window(url: Option<&str>) -> App {
    let system = look::System {
        dark: false,
        contrast: None,
    };
    let options = Options {
        no_profile: true,
        ..Options::default()
    };
    let mut app = App::without_engine_as(options, system, WindowKind::Ordinary).0;
    // Without a blocker there is no switch to look for.
    app.site.set_blocker(crate::switch::Blocker::On);
    let tab = app.tabs.active_mut();
    tab.content = Content::Web;
    tab.address = PAGE.to_owned();
    tab.page.url = url.map(str::to_owned);
    let _ = app.toggle_site_panel();
    app.site.see(Seen::AnotherSite(None));
    app.site.see(Seen::TabBlocked);
    app
}

fn controls(app: &App) -> Vec<Control> {
    app.site_panel().expect("a panel").controls()
}

/// The controls that keep or remove something for a site.
const OF_A_SITE: [Control; 4] = [
    Control::Switch,
    Control::Embedded,
    Control::NewTabs,
    Control::ClearData,
];

fn names_the_site(app: &mut App) {
    let _ = app.settle(Task::none());
    let words = app.site_panel().expect("a panel").every_word();
    assert!(words.iter().any(|word| word.contains("example.org")));
    for control in OF_A_SITE {
        assert!(controls(app).contains(&control), "{control:?}");
    }
}

fn names_no_site(app: &mut App) {
    let _ = app.settle(Task::none());
    let words = app.site_panel().expect("a panel").every_word();
    assert!(
        !words.iter().any(|word| word.contains("example")),
        "{words:?}"
    );
    for control in OF_A_SITE {
        assert!(!controls(app).contains(&control), "{control:?}");
    }
    // Neither does a press that comes all the same, or the command for the switch.
    let _ = app.panel_press(Control::Embedded);
    let _ = app.panel_press(Control::NewTabs);
    let _ = app.run(Command::ToggleBlocking);
    let _ = app.panel_press(Control::ClearData);
    let _ = app.panel_press(Control::ClearConfirm);
    assert!(app.loaded.borrow().profile.lists.excepted.is_empty());
    assert!(app.loaded.borrow().profile.lists.popups.is_empty());
    assert!(app.site.off_sites().is_empty());
    assert_eq!(app.cleared_site, None);
}

fn failure() -> LoadFailure {
    LoadFailure {
        kind: LoadFailureKind::Error,
        reason: "Connection refused".to_owned(),
        address: PAGE.to_owned(),
    }
}

#[test]
fn a_page_that_is_shown_is_named() {
    names_the_site(&mut window(Some(PAGE)));
}

#[test]
fn the_first_empty_page_names_no_site() {
    for url in [None, Some("about:blank")] {
        names_no_site(&mut window(url));
    }
}

#[test]
fn a_load_that_failed_names_no_site() {
    let mut app = window(Some(PAGE));
    app.tabs.active_mut().page.failure = Some(failure());
    names_no_site(&mut app);
}

#[test]
fn a_page_that_crashed_names_no_site() {
    let mut app = window(Some(PAGE));
    app.tabs.active_mut().page.crashed = Some("gone".to_owned());
    names_no_site(&mut app);
}

#[test]
fn the_question_about_the_data_clears_nothing_once_the_page_has_crashed() {
    let mut app = window(Some(PAGE));
    let _ = app.panel_press(Control::ClearData);
    app.tabs.active_mut().page.crashed = Some("gone".to_owned());
    let _ = app.settle(Task::none());
    assert!(!controls(&app).contains(&Control::ClearConfirm));
    assert_ne!(app.access_state().focus, Focus::Panel(Control::ClearCancel));
    let _ = app.panel_press(Control::ClearConfirm);
    assert_eq!(app.cleared_site, None);
    assert!(!app.site.is_open());
}

#[test]
fn the_question_about_the_data_is_not_there_again_after_a_reload() {
    let mut app = window(Some(PAGE));
    let _ = app.panel_press(Control::ClearData);
    assert!(controls(&app).contains(&Control::ClearConfirm));
    app.tabs.active_mut().page.crashed = Some("gone".to_owned());
    let _ = app.settle(Task::none());
    app.tabs.active_mut().page.crashed = None;
    names_the_site(&mut app);
    assert!(!controls(&app).contains(&Control::ClearConfirm));
}

#[test]
fn an_open_panel_follows_the_site_that_the_engine_reports() {
    let mut app = window(None);
    assert_eq!(app.reported_site(), None);
    app.tabs.active_mut().page.url = Some(PAGE.to_owned());
    assert_eq!(app.reported_site().as_deref(), Some("example.org"));
    // The crash of a page leaves its panel open.
    app.tabs.active_mut().page.crashed = Some("gone".to_owned());
    assert_eq!(app.reported_site().as_deref(), Some("example.org"));
}
