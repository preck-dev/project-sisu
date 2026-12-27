// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the tabs (issue #344, `docs/design/ux/tabs.md`): three tabs on three pages
//! from a server of its own on the loopback address, each a page of its own in the engine. The
//! tabs are switched, one is closed and opened again in its place, what the site button counted
//! belongs to the tab it was counted in, and the addresses of the tabs are written for the next
//! start and read again, as the window does at its start with "the tabs from last time" (rule
//! TB11). It needs no display.
//!
//! The window's own start with those tabs, in a real window, is `preck-shell --check-tabs` and
//! `--check-tabs-again` (`docs/checks.md`); this test does the same with the engine and the same
//! code for the list of tabs, the files and the site button, without the window, and so runs
//! wherever `cargo test` does. The engine starts once in a process, so the restart itself is the
//! second of those runs; here it is the file that is read again.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_blocker::Blocker;
use preck_blocker::hook::Hook;
use preck_shell::engine::Engine;
use preck_shell::settings::profile::change;
use preck_shell::settings::window::{self, opens_last_tabs};
use preck_shell::site_state::{PageSite, SiteState};
use preck_shell::switch::Blocker as SwitchBlocker;
use preck_shell::tab::saved::SavedTabs;
use preck_shell::tab::{Content, Tab, Tabs};
use url::Url;

/// A picture of one red pixel, the icon that the first page names.
const RED_ICON: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A picture of one blue pixel, the icon of the page on the other site.
const BLUE_ICON: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0xf8, 0xff,
    0x1f, 0x00, 0x03, 0x02, 0x01, 0xff, 0xe6, 0x77, 0x0b, 0xae, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn serve(listener: TcpListener) {
    for stream in listener.incoming().flatten() {
        thread::spawn(move || answer(stream));
    }
}

fn answer(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_owned();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    // The second page has a tracker on it, so that what the site button counts can be told to
    // belong to one tab.
    let icon = match path.as_str() {
        "/red.png" => Some(RED_ICON),
        "/blue.png" => {
            // A slow icon: the page has loaded before it is there.
            thread::sleep(Duration::from_secs(1));
            Some(BLUE_ICON)
        },
        _ => None,
    };
    if let Some(icon) = icon {
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            icon.len()
        );
        let _ = stream.write_all(icon);
        return;
    }
    let (status, kind, body) = match path.as_str() {
        "/one" => (
            "200 OK",
            "text/html",
            page("tab one", "<link rel=\"icon\" href=\"/red.png\">"),
        ),
        "/two" => (
            "200 OK",
            "text/html",
            page("tab two", "<script src=\"/tracker.js\"></script>"),
        ),
        "/three" => ("200 OK", "text/html", page("tab three", "")),
        "/blue" => (
            "200 OK",
            "text/html",
            page("tab blue", "<link rel=\"icon\" href=\"/blue.png\">"),
        ),
        "/tracker.js" => ("200 OK", "text/javascript", "void 0;".to_owned()),
        _ => ("404 Not Found", "text/plain", String::new()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn page(title: &str, head: &str) -> String {
    format!(
        "<!doctype html><html><head><title>{title}</title>{head}</head>\
         <body><p>{title}</p></body></html>"
    )
}

/// What the engine says the title of each page is, in the order of the tabs.
fn titles(engine: &Engine) -> Vec<Option<String>> {
    (0..engine.tab_count())
        .map(|index| engine.page_of(index).and_then(|page| page.title))
        .collect()
}

/// The pixels of the icon of the tab's page, if it has one.
fn pixels(engine: &Engine, index: usize) -> Option<Vec<u8>> {
    let icon = engine.page_of(index).and_then(|page| page.icon);
    icon.map(|icon| icon.0.rgba.clone())
}

/// Lets the engine work until the icon of the tab is the wanted one, and says what it is then.
/// The engine tells the icon apart from the title and the end of the load, so it may come later.
fn awaited_pixels(engine: &Engine, index: usize, want: &Option<Vec<u8>>) -> Option<Vec<u8>> {
    let started = Instant::now();
    while pixels(engine, index) != *want && started.elapsed() < Duration::from_secs(90) {
        engine.spin();
        thread::sleep(Duration::from_millis(10));
    }
    pixels(engine, index)
}

/// Lets the engine work until every page has loaded and has the title that is wanted, handing
/// what each page tells the site button to the tab that it is about. `parked` has the pages'
/// own states for the tabs that are not shown.
fn load(
    engine: &Engine,
    shown: usize,
    site: &mut SiteState,
    parked: &mut [PageSite],
    want: &[&str],
) {
    let started = Instant::now();
    let mut done_at = None;
    while started.elapsed() < Duration::from_secs(90) {
        engine.spin();
        // The index names the tab to the engine as well as the parked state.
        #[allow(clippy::needless_range_loop)]
        for index in 0..engine.tab_count() {
            for seen in engine.take_seen_of(index) {
                if index == shown {
                    site.see(seen);
                } else {
                    parked[index].see(seen);
                }
            }
            let page = engine.page_of(index).expect("a page for each tab");
            assert!(page.crashed.is_none(), "{:?}", page.crashed);
        }
        let now = titles(engine);
        let ready = now.len() == want.len() &&
            now.iter()
                .zip(want)
                .all(|(title, want)| title.as_deref() == Some(*want)) &&
            (0..engine.tab_count())
                .all(|index| engine.page_of(index).is_some_and(|page| page.loaded));
        if ready && done_at.is_none() {
            done_at = Some(Instant::now());
        }
        // A little longer, for the requests that a page makes last.
        if done_at.is_some_and(|at| at.elapsed() > Duration::from_secs(3)) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("the pages did not load: {:?}", titles(engine));
}

#[test]
fn three_tabs_switch_close_reopen_and_are_there_after_a_restart() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let address = |name: &str| format!("http://127.0.0.1:{port}/{name}");

    let folder = tempfile::tempdir().expect("a folder for the profile");
    let mut loaded = window::load(Some(folder.path()), None, &BTreeSet::new());
    let asked = change(
        &window::context(),
        &loaded.profile,
        "startup.open",
        "last_tabs",
    )
    .after;
    loaded.keep(&asked);
    assert!(opens_last_tabs(&loaded.profile, &window::context()));

    let hook = Hook::new(Blocker::from_list_texts(&["/tracker.js\n"]));
    let mut site = SiteState::new(SwitchBlocker::On, None);

    // 1. Three tabs on three pages: the first is the one the engine starts with, the others are
    // opened after it, as Ctrl+T and the address field do.
    let mut tabs = Tabs::default();
    {
        let first = tabs.active_mut();
        first.content = Content::Web;
        first.address = address("one");
    }
    processes::as_asked();
    let mut engine = Engine::with_blocker(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse(&address("one")).unwrap(),
        Some(hook),
        None,
        false,
    )
    .expect("the engine starts");
    for name in ["two", "three"] {
        engine.open_tab(Url::parse(&address(name)).unwrap());
        tabs.open(Tab {
            content: Content::Web,
            address: address(name),
            ..Tab::default()
        });
    }
    assert_eq!((engine.tab_count(), tabs.len()), (3, 3));
    let mut parked = vec![
        PageSite::default(),
        PageSite::default(),
        PageSite::default(),
    ];
    load(
        &engine,
        0,
        &mut site,
        &mut parked,
        &["tab one", "tab two", "tab three"],
    );

    // Each tab has the icon of its own page and of no other (issue #546), with its colours in
    // the order that the window draws them.
    let red = Some(vec![255, 0, 0, 255]);
    assert_eq!(awaited_pixels(&engine, 0, &red), red);
    assert_eq!(pixels(&engine, 2), None);

    // 2. Each tab has the page of its own: switching shows another, and the first is where it was.
    for (place, title) in [
        (1, "tab two"),
        (2, "tab three"),
        (0, "tab one"),
        (2, "tab three"),
    ] {
        engine.select_tab(place);
        assert!(tabs.select(place));
        assert_eq!(engine.page().title.as_deref(), Some(title), "tab {place}");
    }
    engine.select_tab(0);
    tabs.select(0);

    // 3. What the site button counted belongs to the tab it was counted in: the tracker was on
    // the second page only.
    assert_eq!(site.count(), 0, "the first tab counted nothing");
    let first = site.swap_page(std::mem::take(&mut parked[1]));
    assert!(
        site.count() >= 1,
        "the tracker of the second tab is the second tab's"
    );
    parked[1] = site.swap_page(first);
    assert_eq!(site.count(), 0, "and the first tab has its own count again");

    // 4. Close the second tab: the list and the engine agree, and the third is where it was.
    let place = 1;
    let closed_tab = tabs.close(place).expect("a tab that can be closed");
    assert_eq!(closed_tab.address, address("two"));
    assert!(engine.close_tab(place, 0), "the first tab stays shown");
    parked.remove(place);
    assert_eq!(tabs.len(), 2);
    assert_eq!(
        titles(&engine),
        [Some("tab one".to_owned()), Some("tab three".to_owned())]
    );

    // 5. Open it again: it comes back at the address it had, in the place it had.
    let reopened = tabs.take_closed().expect("the tab that was closed last");
    assert_eq!(
        (reopened.address.as_str(), reopened.place),
        (address("two").as_str(), 1)
    );
    engine.open_tab(Url::parse(&reopened.address).unwrap());
    let last = tabs.open(Tab {
        content: Content::Web,
        address: reopened.address.clone(),
        ..Tab::default()
    });
    parked.push(PageSite::default());
    assert!(tabs.move_tab(last, reopened.place));
    engine.move_tab(last, reopened.place);
    let moved = parked.pop().unwrap();
    parked.insert(reopened.place, moved);
    load(
        &engine,
        0,
        &mut site,
        &mut parked,
        &["tab one", "tab two", "tab three"],
    );
    assert_eq!(tabs.active_index(), 0, "the tab that was shown still is");

    // The tab moves to another site (`localhost`, not `127.0.0.1`), whose icon is slow: that
    // page has its own icon, and the old one still has its own after going back (issue #1627).
    let blue = Some(vec![0, 0, 255, 255]);
    engine.load(Url::parse(&format!("http://localhost:{port}/blue")).unwrap());
    load(
        &engine,
        0,
        &mut site,
        &mut parked,
        &["tab blue", "tab two", "tab three"],
    );
    assert_eq!(awaited_pixels(&engine, 0, &blue), blue);
    engine.go_back();
    load(
        &engine,
        0,
        &mut site,
        &mut parked,
        &["tab one", "tab two", "tab three"],
    );
    assert_eq!(awaited_pixels(&engine, 0, &red), red);

    // A new page of the same site that names no icon does not keep the old one.
    engine.load(Url::parse(&address("three")).unwrap());
    load(
        &engine,
        0,
        &mut site,
        &mut parked,
        &["tab three", "tab two", "tab three"],
    );
    assert_eq!(awaited_pixels(&engine, 0, &None), None);

    // 6. The addresses of the tabs are written for the next start, in the order of the row, with
    // their groups, and a start that reads the profile again finds all three and the group.
    let (group, _) = tabs.new_group(1).expect("a group");
    tabs.rename_group(group, "Research");
    let written = SavedTabs::of(&tabs);
    assert_eq!(
        written.addresses(),
        [address("one"), address("two"), address("three")]
    );
    loaded.remember_tabs(std::slice::from_ref(&written));

    // Closing the shown tab shows the tab that the list names and no other, also not for a
    // moment the neighbour, which may be in a folded group (rule GR9).
    // A page does not learn that it is out of sight (the engine only throttles it), so the
    // engine's count of changes is read: showing a page raises it, and nothing else does while
    // the engine is not spun.
    engine.select_tab(0);
    let changes = |engine: &Engine, index| engine.page_of(index).expect("a page").changes;
    let neighbour = changes(&engine, 1);
    let coming = changes(&engine, 2);
    assert!(engine.close_tab(0, 1), "the third tab comes");
    assert!(changes(&engine, 1) > coming, "the third tab is shown");
    assert_eq!(
        changes(&engine, 0),
        neighbour,
        "the neighbour was not shown"
    );
    // Showing it does raise the count.
    engine.select_tab(0);
    assert!(changes(&engine, 0) > neighbour);
    drop(engine);

    let again = window::load(Some(folder.path()), None, &BTreeSet::new());
    assert!(
        opens_last_tabs(&again.profile, &window::context()),
        "the setting is kept"
    );
    let store = again.store.expect("the profile has a folder");
    assert_eq!(
        store.last_tabs(),
        std::slice::from_ref(&written),
        "all three tabs and the group are there at the next start, as they were left"
    );

    // 7. With the setting off nothing of the tabs is kept.
    let mut off = window::load(Some(folder.path()), None, &BTreeSet::new());
    let not_asked = change(&window::context(), &off.profile, "startup.open", "new_tab").after;
    off.keep(&not_asked);
    off.remember_tabs(&[written]);
    assert!(
        store.last_tabs().is_empty(),
        "the file of the tabs is taken away while the setting does not ask for them"
    );
}
