// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The search field, "Customise this page" and the background, on a window with no engine.

use super::*;
use crate::settings::profile::change;
use crate::window_kind::WindowKind;

/// A window of this kind on its new tab page, with one closed page.
fn window(kind: WindowKind) -> App {
    let system = look::System {
        dark: false,
        contrast: None,
    };
    let (mut app, _) = App::without_engine_as(Options::default(), system, kind);
    app.tabs.active_mut().content = Content::Start(StartPage::NewTab);
    let closed = app.tabs.open(crate::tab::Tab {
        content: Content::Web,
        address: "https://closed.example/".to_owned(),
        ..crate::tab::Tab::default()
    });
    app.tabs.close(closed).expect("a tab");
    app.tabs.select(0);
    app
}

fn set(app: &mut App, id: &str, value: &str) {
    let changed = change(&app.context, &app.loaded.borrow().profile, id, value);
    app.apply_profile(&changed.after);
}

fn escape() -> Shortcut {
    Shortcut {
        ctrl: false,
        alt: false,
        shift: false,
        key: Key::Escape,
    }
}

#[test]
fn typing_in_the_search_field_is_typing_the_address_of_the_tab() {
    let mut app = window(WindowKind::Ordinary);
    let search = app.stop_of(Stop::Search).expect("a search field");
    let _ = app.type_search("closed".to_owned());
    assert_eq!(app.tabs.active().address, "closed");
    assert!(app.tabs.active().address_edited);
    assert_eq!(app.focus, Focus::Stop(search));
    // The suggestions are those of the address field, and stand under the field typed in.
    assert!(app.suggestions.is_some());
    assert!(app.hung_suggestions().is_none());
    assert!(app.suggestions_under_search(app.paint).is_some());
    // An assistive tool that gives the field the keyboard it has already does not close them.
    let _ = app.set_focus(Focus::Stop(search));
    assert!(app.suggestions.is_some());
    // In the address field they hang under that one again.
    let _ = app.set_focus(Focus::Address);
    let _ = app.type_address("closed.".to_owned());
    assert!(app.hung_suggestions().is_some());
    assert!(app.suggestions_under_search(app.paint).is_none());
}

#[test]
fn the_keyboard_that_leaves_the_search_field_closes_its_suggestions() {
    let mut app = window(WindowKind::Ordinary);
    let _ = app.type_search("closed".to_owned());
    let _ = app.set_focus(Focus::Page);
    assert!(app.suggestions.is_none());
    // A click elsewhere on the page: the window moves the keyboard before the field says so.
    let _ = app.type_search("closed".to_owned());
    app.focus = Focus::Page;
    app.search_focused(false);
    assert!(app.suggestions.is_none());
}

#[test]
fn each_switch_takes_its_part_off_the_page() {
    let mut app = window(WindowKind::Ordinary);
    assert_eq!(
        app.page_stops(),
        vec![
            Stop::Tiles(crate::sites::edit::Control::Add),
            Stop::Search,
            Stop::Closed(0),
            Stop::Customise
        ]
    );
    set(&mut app, "new_tab.sites", "off");
    assert_eq!(
        app.page_stops(),
        vec![Stop::Search, Stop::Closed(0), Stop::Customise]
    );
    set(&mut app, "new_tab.search", "off");
    assert_eq!(app.page_stops(), vec![Stop::Closed(0), Stop::Customise]);
    set(&mut app, "new_tab.cards", "off");
    assert_eq!(app.page_stops(), vec![Stop::Customise]);
    assert_eq!(app.blocked_card(), None);
    assert!(app.closed_names().is_empty());
}

#[test]
fn a_press_in_the_panel_is_kept_and_the_keyboard_stays_on_it() {
    let mut app = window(WindowKind::Ordinary);
    let _ = app.toggle_customise();
    assert!(app.customising());
    assert_eq!(app.stop_of(Stop::Customise), Some(app_focus(&app)));
    // Turning the sites off takes stops away before the panel. The keyboard is on the switch,
    // as when it is pressed with Space.
    let sites = app
        .stop_of(Stop::Panel(PanelItem::Sites))
        .expect("a switch");
    let _ = app.set_focus(Focus::Stop(sites));
    let _ = app.press_panel(PanelItem::Sites);
    assert!(!app.new_tab_shows().sites);
    assert_eq!(
        app.stop_of(Stop::Panel(PanelItem::Sites)),
        Some(app_focus(&app))
    );
    let dusk = PanelItem::Background(crate::backdrop::Backdrop::Dusk);
    let _ = app.press_panel(dusk);
    assert_eq!(
        app.new_tab_shows().background,
        crate::backdrop::Backdrop::Dusk
    );
    let tree = app.access_state().start.expect("the page");
    assert_eq!(tree.panel.len(), PanelItem::ALL.len());
    assert_eq!(tree.count(), app.page_stops().len());
    let _ = app.new_tab_key(escape()).expect("Escape closes it");
    assert!(!app.customising());
    assert_eq!(app.stop_of(Stop::Customise), Some(app_focus(&app)));
    assert!(app.new_tab_key(escape()).is_none());
}

fn app_focus(app: &App) -> usize {
    match app.focus {
        Focus::Stop(index) => index,
        other => panic!("the keyboard is not on a stop: {other:?}"),
    }
}

#[test]
fn a_private_new_tab_page_has_no_search_field_and_no_panel() {
    let mut app = window(WindowKind::Private);
    assert!(app.page_stops().is_empty());
    let _ = app.toggle_customise();
    assert!(!app.customising());
    let _ = app.type_search("closed".to_owned());
    assert_eq!(app.tabs.active().address, "");
}

#[test]
fn the_background_is_drawn_again_for_a_new_size_only_once_it_has_rested() {
    let mut app = window(WindowKind::Ordinary);
    app.window_width = 300.0;
    app.window_height = 300.0;
    let night = crate::backdrop::Backdrop::Night;
    let first = app.backdrop(night).expect("a picture");
    assert_eq!(app.backdrop(night).expect("kept").id(), first.id());
    let _ = app.background_resized();
    app.window_width = 320.0;
    assert_eq!(app.backdrop(night).expect("stretched").id(), first.id());
    // An earlier wait that ends says nothing.
    let _ = app.background_resized();
    app.size_rested(1);
    assert_eq!(app.backdrop(night).expect("stretched").id(), first.id());
    app.size_rested(2);
    let second = app.backdrop(night).expect("drawn again");
    assert_ne!(second.id(), first.id());
    // Another background is drawn at once.
    let _ = app.background_resized();
    let dusk = app
        .backdrop(crate::backdrop::Backdrop::Dusk)
        .expect("a picture");
    assert_ne!(dusk.id(), second.id());
}
