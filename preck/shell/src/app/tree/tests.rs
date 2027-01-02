// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The looks at the window whose answers come late or out of order (issue #1994), on a window
//! that has no engine. No look is run: the test answers for it.

use super::*;
use crate::sites::edit::Control;
use crate::start_page::{StartPage, Stop};

/// An ordinary or a private window on the new tab page, with one tile and one closed page.
fn new_tab_window(kind: WindowKind) -> App {
    let system = look::System {
        dark: false,
        contrast: appearance::contrast(),
    };
    let (mut app, _) = App::without_engine_as(Options::default(), system, kind);
    app.tabs.active_mut().content = Content::Start(StartPage::NewTab);
    app.tiles = vec![crate::sites::Tile {
        name: "Example".to_owned(),
        address: "https://example.org/".to_owned(),
        pinned: true,
        icon: None,
    }];
    let closed = app.tabs.open(crate::tab::Tab {
        content: Content::Web,
        address: "https://closed.example/".to_owned(),
        ..crate::tab::Tab::default()
    });
    app.tabs.close(closed).expect("a tab");
    app.tabs.select(0);
    app
}

/// Blocking is on, and one request of today was stopped.
fn count_one_blocked(app: &mut App) {
    app.site.set_blocker(crate::switch::Blocker::On);
    app.blocked_days.borrow_mut().see(
        &crate::site_state::Seen::Answered {
            document: None,
            cause: preck_blocker::policy::Cause::Page,
            answer: preck_blocker::Answer::Stop,
            kind: preck_blocker::RequestKind::Script,
            address: "https://ads.tracker.example/banner.js".to_owned(),
        },
        crate::blocked_days::today(),
    );
}

#[test]
fn the_new_tab_page_has_a_stop_and_a_node_for_each_tile_and_closed_page() {
    let app = new_tab_window(WindowKind::Ordinary);
    assert_eq!(
        app.page_stops(),
        vec![
            Stop::Tiles(Control::Tile(0)),
            Stop::Tiles(Control::Add),
            Stop::Search,
            Stop::Closed(0),
            Stop::Customise
        ]
    );
    let start = app.access_state().start.expect("the page");
    assert_eq!(start.tiles, 1);
    assert_eq!(start.stops[0].0, "Example");
    assert_eq!(start.closed.len(), 1);
}

#[test]
fn a_private_new_tab_page_offers_no_closed_page_and_counts_nothing() {
    // The same count is a number in an ordinary window, so there is something to leave out.
    let mut ordinary = new_tab_window(WindowKind::Ordinary);
    count_one_blocked(&mut ordinary);
    assert_eq!(ordinary.blocked_card(), Some(1));

    let mut app = new_tab_window(WindowKind::Private);
    count_one_blocked(&mut app);
    assert_eq!(app.closed_names(), Vec::<String>::new());
    assert_eq!(app.blocked_card(), None);
    assert_eq!(app.access_state().start, None);
}

/// A window that shows the settings page, with an assistive tool listening.
fn window() -> App {
    let system = look::System {
        dark: false,
        contrast: appearance::contrast(),
    };
    let (mut app, _) = App::without_engine(Options::default(), system);
    app.access.attached = true;
    app.show_settings(crate::settings::page::OpenAt::Menu);
    let _ = app.update(Message::Input);
    app
}

/// The answer to the last look that was asked for, with a place for every item of the page.
fn answer(app: &App) -> Surveyed {
    let place = Rect {
        x0: 1.0,
        y0: 2.0,
        x1: 3.0,
        y1: 4.0,
    };
    Surveyed {
        parts: (0..app.settings_items.len())
            .map(|index| (Part::Settings(index), place))
            .collect(),
        caret: None,
        of: Some(Box::new(app.surveyable_state())),
        look: app.access.looks,
    }
}

fn send(app: &mut App, answer: Surveyed) {
    let _ = app.update(Message::Surveyed(answer));
}

/// Changes what the window shows: the address field holds one more letter.
fn change(app: &mut App) {
    app.tabs.active_mut().address.push('x');
    let _ = app.update(Message::Input);
}

/// How many items of the settings page have their own place in the tree.
fn placed(app: &App) -> usize {
    let (_, layout) = app.access.published.as_ref().expect("a tree");
    layout
        .parts
        .keys()
        .filter(|part| matches!(part, Part::Settings(_)))
        .count()
}

#[test]
fn an_older_answer_that_comes_last_leads_to_a_new_look() {
    let mut app = window();
    let older = answer(&app);
    change(&mut app);
    let newer = answer(&app);
    assert!(newer.look > older.look);
    let items = app.settings_items.len();
    assert!(items > 0);
    send(&mut app, newer);
    assert_eq!(placed(&app), items);

    let looks = app.access.looks;
    send(&mut app, older);
    assert_eq!(app.access.looks, looks + 1, "no new look");
    let last = answer(&app);
    send(&mut app, last);
    assert_eq!(placed(&app), items);
    assert_eq!(app.access.looks, looks + 1);
}

#[test]
fn a_page_that_changes_adds_no_looks_of_its_own() {
    let mut app = window();
    let mut waiting = vec![answer(&app)];
    for _ in 0..3 {
        change(&mut app);
        waiting.push(answer(&app));
    }
    let looks = app.access.looks;
    let last = waiting.pop().expect("four answers");
    // Each of these is for an old state, and a newer look is still out.
    for older in waiting {
        send(&mut app, older);
        assert_eq!(app.access.looks, looks);
    }
    send(&mut app, last);
    assert_eq!(app.access.looks, looks);
    assert_eq!(placed(&app), app.settings_items.len());
}
