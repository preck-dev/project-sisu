// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The window's wiring of cookies of embedded sites (issue #2390): what the panel of the site
//! button says and does, and what the engine is told. The engine can be started once in a
//! process, so the test that needs it is this test program again. It needs no display.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::{Duration, Instant};

use servo::prefs;

use super::*;
use crate::panel::{Control, Row};
use crate::settings::store::Store;
use crate::settings::window as settings_window;
use crate::site_state::Seen;

const TEST: &str = "app::embedded_tests::the_engine_is_told_of_embedded_sites";
const RUN: &str = "PRECK_WINDOW_EMBEDDED_RUN";
const FOLDER: &str = "PRECK_WINDOW_EMBEDDED_FOLDER";

fn window(kind: WindowKind) -> App {
    let system = look::System {
        dark: false,
        contrast: None,
    };
    let options = Options {
        no_profile: true,
        ..Options::default()
    };
    App::without_engine_as(options, system, kind).0
}

fn show(app: &mut App, address: &str) {
    let tab = app.tabs.active_mut();
    tab.content = Content::Web;
    tab.page.url = Some(address.to_owned());
}

/// The words of the section "Embedded sites", and of its button.
fn section(app: &App) -> Option<(Vec<String>, Option<String>)> {
    let panel = app.site_panel()?;
    let section = panel
        .sections
        .iter()
        .find(|section| section.name == strings::SECTION_EMBEDDED)?;
    let words = section
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    let button = section.rows.iter().find_map(|row| match row {
        Row::Button { control, name, .. } => {
            assert_eq!(*control, Control::Embedded);
            Some(name.clone())
        },
        _ => None,
    });
    Some((words, button))
}

fn excepted(app: &App) -> Vec<String> {
    app.loaded.borrow().profile.lists.excepted.clone()
}

#[test]
fn the_panel_makes_an_exception_for_the_site_and_takes_it_back() {
    let mut app = window(WindowKind::Ordinary);
    show(&mut app, "https://shop.example.org/basket");
    let _ = app.toggle_site_panel();
    // Nothing of another site: nothing is said.
    assert_eq!(section(&app), None);
    app.site.see(Seen::AnotherSite(None));
    let (words, button) = section(&app).expect("the section");
    assert_eq!(words[0], strings::EMBEDDED_REFUSED);
    assert_eq!(button.as_deref(), Some(strings::EMBEDDED_ALLOW));

    let _ = app.panel_press(Control::Embedded);
    assert_eq!(excepted(&app), ["example.org"]);
    let (words, button) = section(&app).expect("the section");
    assert_eq!(words[0], strings::EMBEDDED_ALLOWED);
    assert_eq!(button.as_deref(), Some(strings::EMBEDDED_REFUSE));

    let _ = app.panel_press(Control::Embedded);
    assert!(excepted(&app).is_empty());
    assert_eq!(
        section(&app).expect("the section").1.as_deref(),
        Some(strings::EMBEDDED_ALLOW)
    );
}

/// The section and the focus on its button stay while the page is loaded again, both ways
/// (issue #2442).
#[test]
fn the_focus_stays_on_the_button_while_the_page_is_loaded_again() {
    let mut app = window(WindowKind::Ordinary);
    show(&mut app, "https://example.org/");
    let _ = app.toggle_site_panel();
    app.site.see(Seen::NewDocument((1, 1)));
    app.site.see(Seen::AnotherSite(Some((1, 1))));
    let stays = |app: &App, words: &str| {
        let button = section(app).and_then(|(_, button)| button);
        assert_eq!(button.as_deref(), Some(words));
        assert_eq!(app.access_state().focus, Focus::Panel(Control::Embedded));
    };
    for (document, words) in [
        ((1, 2), strings::EMBEDDED_REFUSE),
        ((1, 3), strings::EMBEDDED_ALLOW),
    ] {
        let _ = app.panel_press(Control::Embedded);
        stays(&app, words);
        // The new document is announced before it has asked anything.
        app.site.see(Seen::NewDocument(document));
        stays(&app, words);
    }
    // What was kept is kept for the one load: the page after it says for itself.
    app.site.see(Seen::NewDocument((1, 4)));
    assert_eq!(section(&app), None);
}

/// "Refuse again" on a page that was allowed and has sent for nothing yet (issue #2442).
#[test]
fn refuse_again_leaves_the_button_before_the_page_has_asked() {
    let mut app = window(WindowKind::Ordinary);
    show(&mut app, "https://example.org/");
    app.loaded.borrow_mut().profile.lists.excepted = vec!["example.org".to_owned()];
    let _ = app.toggle_site_panel();
    let _ = app.panel_press(Control::Embedded);
    assert_eq!(
        section(&app).and_then(|(_, button)| button).as_deref(),
        Some(strings::EMBEDDED_ALLOW)
    );
    assert_eq!(app.access_state().focus, Focus::Panel(Control::Embedded));
}

/// Another page can come instead of the reload, after Stop or another address: it has asked no
/// other site, and nothing says that it has (issue #2442).
#[test]
fn a_page_of_another_site_in_place_of_the_reload_says_nothing() {
    let mut app = window(WindowKind::Ordinary);
    show(&mut app, "https://example.org/");
    let _ = app.toggle_site_panel();
    app.site.see(Seen::NewDocument((1, 1)));
    app.site.see(Seen::AnotherSite(Some((1, 1))));
    let _ = app.panel_press(Control::Embedded);

    show(&mut app, "https://example.net/");
    app.site.see(Seen::NewDocument((1, 2)));
    assert_eq!(section(&app), None);
}

#[test]
fn a_private_window_offers_no_exception_and_keeps_none() {
    let mut app = window(WindowKind::Private);
    show(&mut app, "https://example.org/");
    let _ = app.toggle_site_panel();
    app.site.see(Seen::AnotherSite(None));
    let (words, button) = section(&app).expect("the section");
    assert_eq!(
        words,
        [strings::EMBEDDED_REFUSED, strings::EMBEDDED_PRIVATE]
    );
    assert_eq!(button, None);
    let _ = app.panel_press(Control::Embedded);
    assert!(excepted(&app).is_empty());
}

#[test]
fn a_private_window_refuses_whatever_was_allowed_in_an_ordinary_one() {
    use crate::broken::report::{Cookies, Kind};
    let mut app = window(WindowKind::Private);
    show(&mut app, "https://example.org/");
    let _ = app.toggle_site_panel();
    app.site.see(Seen::AnotherSite(None));
    {
        let mut loaded = app.loaded.borrow_mut();
        loaded.profile.lists.excepted = vec!["example.org".to_owned()];
        loaded
            .profile
            .own
            .insert("cookies.third_party".to_owned(), "allowed".to_owned());
    }
    let (words, button) = section(&app).expect("the section");
    assert_eq!(
        words,
        [strings::EMBEDDED_REFUSED, strings::EMBEDDED_PRIVATE]
    );
    assert_eq!(button, None);
    assert_eq!(app.report_facts(Kind::Site).cookies, Cookies::Blocked);
}

#[test]
fn nothing_is_said_while_embedded_sites_are_allowed_everywhere() {
    let mut app = window(WindowKind::Ordinary);
    show(&mut app, "https://example.org/");
    let _ = app.toggle_site_panel();
    app.site.see(Seen::AnotherSite(None));
    app.loaded
        .borrow_mut()
        .profile
        .own
        .insert("cookies.third_party".to_owned(), "allowed".to_owned());
    assert_eq!(section(&app), None);
}

#[test]
fn a_report_says_whether_cookies_of_embedded_sites_are_refused() {
    use crate::broken::report::{Cookies, Kind};
    let mut app = window(WindowKind::Ordinary);
    show(&mut app, "https://example.org/");
    assert_eq!(app.report_facts(Kind::Site).cookies, Cookies::Blocked);
    let _ = app.panel_press(Control::Embedded);
    assert_eq!(app.report_facts(Kind::Site).cookies, Cookies::Allowed);
}

/// The address of a page of one site that takes a picture from an address of its own, which
/// redirects to another: both are servers of this test on this computer.
fn page_with_another_site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut asked = [0; 4096];
                let length = stream.read(&mut asked).unwrap_or(0);
                if asked[..length].starts_with(b"GET /moved ") {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/picture\r\n\
                         Content-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    return;
                }
                let body = "<img src=\"/moved\">";
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    format!("http://127.0.0.1:{port}/")
}

fn one_run(folder: &Path) {
    // What an earlier run kept: the engine has it before the first page.
    let context = settings_window::context();
    let mut profile = Store::new(folder).open(&context).profile;
    profile.lists.excepted = vec!["kept.example".to_owned()];
    profile.lists.popups = vec!["kept.example".to_owned()];
    Store::new(folder).write(&profile).expect("written");
    let (mut app, _) = App::boot(Options {
        profile: Some(folder.to_owned()),
        address: Some(page_with_another_site()),
        ..Options::default()
    });
    assert!(app.engine.is_some(), "{:?}", app.problem);
    let told = || {
        let prefs = prefs::get();
        (
            prefs.network_cookies_third_party_blocked,
            prefs.network_cookies_third_party_allowed_sites.clone(),
        )
    };
    assert_eq!(told(), (true, vec!["kept.example".to_owned()]));
    // The panel is opened before the first page is there (issue #2800).
    let _ = app.toggle_site_panel();
    // What the engine asks for reaches the panel.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !app.site.asked_another_site() || app.tabs.active().page.url.is_none() {
        assert!(Instant::now() < deadline, "nothing said of another site");
        let _ = app.pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    // The first page is of the site the panel was opened on: it stays, and offers the button.
    assert!(!app.panel_closed_by_page);
    assert_eq!(
        section(&app).and_then(|(_, button)| button).as_deref(),
        Some(strings::EMBEDDED_ALLOW)
    );
    // A page of another site in place of the one it is about closes it (rule SP3). Here the
    // panel is about a page of example.net, and the engine's own page takes its place.
    show(&mut app, "https://example.net/");
    let _ = app.pump();
    assert!(!app.site.is_open());
    assert!(app.panel_closed_by_page);
    // So does a page of a site in place of a page that is no site's, and in place of a page of
    // the window's own: only the tab's first page leaves the panel open (issue #2914).
    for (content, url) in [
        (Content::Web, Some("data:text/html,no%20site")),
        (Content::Start(StartPage::NewTab), None),
    ] {
        let tab = app.tabs.active_mut();
        tab.content = content;
        tab.page.url = url.map(str::to_owned);
        app.panel_closed_by_page = false;
        let _ = app.toggle_site_panel();
        assert!(app.site.is_open());
        let _ = app.pump();
        assert!(!app.site.is_open(), "{url:?}");
        assert!(app.panel_closed_by_page, "{url:?}");
    }
    // The panel.
    show(&mut app, "https://example.org/");
    let _ = app.panel_press(Control::Embedded);
    assert_eq!(
        told(),
        (
            true,
            vec!["example.org".to_owned(), "kept.example".to_owned()]
        )
    );
    // The settings page.
    let mut profile = app.loaded.borrow().profile.clone();
    profile.lists.excepted.clear();
    profile
        .own
        .insert("cookies.third_party".to_owned(), "allowed".to_owned());
    app.apply_profile(&profile);
    assert_eq!(told(), (false, Vec::new()));
    // The sites that may open tabs (issue #2511): the engine has what was kept, and a site
    // that is taken off the list on the settings page is taken from it at once.
    let popups = |app: &App| app.engine.as_ref().expect("an engine").popup_sites();
    assert_eq!(popups(&app), ["kept.example"]);
    let _ = app.open_settings(crate::settings::page::OpenAt::Menu);
    let page = app.settings.as_mut().expect("the page");
    page.profile.lists.popups.clear();
    let _ = app.settings_changed();
    assert!(popups(&app).is_empty());
}

#[test]
fn the_engine_is_told_of_embedded_sites() {
    if std::env::var_os(RUN).is_some() {
        let folder = std::env::var(FOLDER).expect("the folder");
        one_run(Path::new(&folder));
        return;
    }
    let folder = tempfile::tempdir().expect("a folder");
    let status = Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", TEST, "--nocapture"])
        .env(RUN, "1")
        .env(FOLDER, folder.path())
        .status()
        .expect("run");
    assert!(status.success());
}

/// The question about the site's data starts on "Cancel", and the keyboard comes back to the
/// button it came from (rules SD3 and SD5 of `docs/design/ux/site-button.md`).
#[test]
fn the_keyboard_goes_to_cancel_and_back_from_the_question_about_the_sites_data() {
    let mut app = window(WindowKind::Ordinary);
    show(&mut app, "https://www.example.org/");
    let _ = app.toggle_site_panel();
    for answer in [Control::ClearCancel, Control::ClearConfirm] {
        let _ = app.panel_press(Control::ClearData);
        assert_eq!(app.access_state().focus, Focus::Panel(Control::ClearCancel));
        let _ = app.panel_press(answer);
        assert_eq!(app.access_state().focus, Focus::Panel(Control::ClearData));
        assert!(app.site.is_open());
    }
}

/// A question about a site's data does not wait in a tab that is left for the page that the tab
/// shows when the person comes back (rules SP3 and SD4).
#[test]
fn the_question_about_the_sites_data_is_gone_when_its_tab_is_shown_again() {
    let mut app = window(WindowKind::Ordinary);
    show(&mut app, "https://www.example.org/");
    let first = app.tabs.active().id;
    // This window has no engine, so `open_tab` would open nothing.
    app.tabs.open(Tab::default());
    let _ = app.toggle_site_panel();
    let _ = app.panel_press(Control::ClearData);
    let _ = app.show_tab(1);
    // The page of the first tab goes to another site while it is behind.
    app.parked
        .get_mut(&first)
        .expect("the first tab")
        .site
        .see(Seen::NewDocument((1, 2)));
    app.tabs.get_mut(0).expect("the first tab").page.url =
        Some("https://other.example.net/".to_owned());
    let _ = app.show_tab(0);
    assert_eq!(app.page_address(), "https://other.example.net/");
    assert!(!app.site.is_open());
    assert!(app.site_panel().is_none());
    assert_ne!(app.access_state().focus, Focus::Panel(Control::ClearCancel));
}
