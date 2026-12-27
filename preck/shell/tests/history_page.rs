// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! History across a restart (issue #358, `docs/design/ux/history.md`, section 5): three pages are
//! visited, found on the history page and through the address field's suggestions, one is deleted
//! and taken back, a site is deleted, and after each stage the browser is started again on the
//! same profile folder and what was kept is read. With "Keep a list of the pages I visit" turned
//! off on the settings page, a visit writes nothing. The test needs neither the window nor the
//! engine: it drives the pages with the keys and clicks the window passes to them, and reads the
//! file and the folder as the window does at its start (`history::open`).

use std::collections::BTreeSet;
use std::path::Path;

use preck_shell::bookmarks::model::Bookmarks;
use preck_shell::history::clear::{Data, Range};
use preck_shell::history::describe::{Item, describe};
use preck_shell::history::page::{Key, Page, Stop};
use preck_shell::history::store::{FILE, Store};
use preck_shell::history::{open, write_changes};
use preck_shell::settings::page::{
    Key as SettingsKey, OpenAt, Page as SettingsPage, Stop as SettingsStop,
};
use preck_shell::settings::tree::Cat;
use preck_shell::settings::window::{self, keeps_history};
use preck_shell::suggest::{Kind, suggest};

const NOW: u64 = 1_800_000_000;
const BOOK: &str = "https://doc.rust-lang.org/book/";
const REVIEWS: &str = "https://example.org/reviews/rust";
const GUIDE: &str = "https://example.org/guide/start";

/// Starts the browser on a profile folder: reads it as the window does.
fn start(folder: &Path) -> (Store, Page) {
    let store = Store::new(folder);
    let mut page = open(Some(&store));
    page.now = NOW;
    (store, page)
}

fn type_into(page: &mut Page, text: &str) {
    for letter in text.chars() {
        page.text(&letter.to_string());
    }
}

fn names(items: &[Item]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

/// What the window does when a tab finishes loading a page: the visit goes to the list, and the
/// list is written if it changed.
fn visit(store: &Store, page: &mut Page, address: &str, title: &str, at: u64) {
    page.visit(address, Some(title), at);
    write_changes(page, Some(store)).expect("written");
}

#[test]
fn three_pages_are_visited_found_deleted_and_taken_back_across_restarts() {
    let folder = tempfile::tempdir().expect("a folder");

    // The first start: nothing was visited, and the page says so. Three pages are visited.
    let (store, mut page) = start(folder.path());
    assert!(page.history.borrow().is_empty());
    assert_eq!(
        describe(&page).last().map(|item| item.name.as_str()),
        Some("No page has been visited yet.")
    );
    assert!(!folder.path().join(FILE).exists());
    visit(&store, &mut page, BOOK, "The Rust Book", NOW - 7200);
    visit(&store, &mut page, REVIEWS, "Rust book reviews", NOW - 600);
    visit(
        &store,
        &mut page,
        GUIDE,
        "Example Domain: the guide",
        NOW - 60,
    );
    // A page of the browser's own and a page that is no page are not visits. (A reload, a failed
    // load, a crashed page and a later title are the unit tests of `Tab::take_visited`.)
    visit(&store, &mut page, "about:settings", "Settings", NOW);
    visit(&store, &mut page, "mailto:a@example.org", "x", NOW);
    assert!(folder.path().join(FILE).exists());
    assert_eq!(page.history.borrow().len(), 3);
    drop(page);

    // The second start: all three are kept, the one visited last first, each with its time.
    let (store, mut page) = start(folder.path());
    let items = describe(&page);
    let rows: Vec<&str> = items
        .iter()
        .filter(|item| item.kind == preck_shell::bookmarks::describe::Kind::Row)
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(
        rows,
        [
            "Example Domain: the guide, https://example.org/guide/start",
            "Rust book reviews, https://example.org/reviews/rust",
            "The Rust Book, https://doc.rust-lang.org/book/",
        ]
    );
    // The times are those of the zone of the page, here UTC.
    for entry in &page.rows() {
        assert!(names(&items).contains(&page.time_of(entry).as_str()));
    }

    // They are found on the page by search: every word must be in the title or the address.
    type_into(&mut page, "rust BOOK");
    let rows = page.rows();
    let found: Vec<&str> = rows.iter().map(|entry| entry.name()).collect();
    assert_eq!(found, ["Rust book reviews", "The Rust Book"]);
    type_into(&mut page, " reviews");
    let rows = page.rows();
    let found: Vec<&str> = rows.iter().map(|entry| entry.name()).collect();
    assert_eq!(found, ["Rust book reviews"]);

    // And through the address field, with the words "History" at the end of the row.
    let rows = suggest(
        &[],
        &Bookmarks::default(),
        &page.history.borrow(),
        "rust",
        NOW,
    );
    let titles: Vec<&str> = rows.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(titles.len(), 2);
    assert!(titles.contains(&"The Rust Book") && titles.contains(&"Rust book reviews"));
    assert!(rows.iter().all(|row| row.kind == Kind::History));
    assert!(
        rows.iter()
            .any(|row| row.name() == "The Rust Book, doc.rust-lang.org/book, history")
    );
    // Nothing typed, nothing suggested (rule G3).
    assert!(suggest(&[], &Bookmarks::default(), &page.history.borrow(), "", NOW).is_empty());

    // One page is deleted with the keys a person uses: Tab to its "Delete", Enter. The line says
    // so, and "Undo" is there.
    page.open();
    page.press(Key::Down);
    page.press(Key::Down);
    assert_eq!(page.focus, Stop::Open(REVIEWS.to_owned()));
    page.press(Key::Tab);
    page.press(Key::Tab);
    assert_eq!(page.focus, Stop::Delete(REVIEWS.to_owned()));
    page.press(Key::Enter);
    assert_eq!(page.line.as_deref(), Some("Deleted: Rust book reviews"));
    assert!(names(&describe(&page)).contains(&"Undo"));
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);

    // The third start: it is gone, and the other two are there.
    let (store, mut page) = start(folder.path());
    assert!(page.history.borrow().get(REVIEWS).is_none());
    assert_eq!(page.history.borrow().len(), 2);

    // A whole site goes with "Delete all from this site", and "Undo" gives it back, with both
    // visits of a page that was seen twice.
    visit(
        &store,
        &mut page,
        GUIDE,
        "Example Domain: the guide",
        NOW - 30,
    );
    visit(
        &store,
        &mut page,
        "https://www.example.org/other",
        "Other",
        NOW - 20,
    );
    assert_eq!(page.history.borrow().get(GUIDE).unwrap().visits.len(), 2);
    page.click(Stop::More(GUIDE.to_owned()));
    page.click(Stop::DeleteSite(GUIDE.to_owned()));
    assert_eq!(page.line.as_deref(), Some("Deleted 2 pages of example.org"));
    assert_eq!(page.history.borrow().len(), 1);
    page.click(Stop::Undo);
    assert_eq!(page.history.borrow().len(), 3);
    assert_eq!(page.history.borrow().get(GUIDE).unwrap().visits.len(), 2);
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);
    let (_store, page) = start(folder.path());
    assert_eq!(page.history.borrow().len(), 3);
    assert_eq!(page.history.borrow().get(GUIDE).unwrap().visits.len(), 2);

    // A row of the suggestions that is a page of the history is taken out with Shift+Delete
    // (`forget`), and stays out after a restart.
    let (store, mut page) = start(folder.path());
    assert!(page.forget(GUIDE));
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);
    let (_store, page) = start(folder.path());
    assert!(page.history.borrow().get(GUIDE).is_none());
    assert_eq!(page.history.borrow().len(), 2);
}

#[test]
fn a_page_that_is_a_bookmark_is_offered_once_and_as_the_bookmark() {
    let mut bookmarks = Bookmarks::default();
    bookmarks.add_link(&[], "Kept guide", GUIDE, 5);
    let folder = tempfile::tempdir().expect("a folder");
    let (store, mut page) = start(folder.path());
    visit(
        &store,
        &mut page,
        GUIDE,
        "Example Domain: the guide",
        NOW - 60,
    );
    visit(&store, &mut page, REVIEWS, "Example reviews", NOW - 30);
    let rows = suggest(&[], &bookmarks, &page.history.borrow(), "example", NOW);
    let kinds: Vec<(Kind, &str)> = rows
        .iter()
        .map(|row| (row.kind, row.url.as_str()))
        .collect();
    assert_eq!(kinds, [(Kind::Bookmark, GUIDE), (Kind::History, REVIEWS)]);
}

/// With the setting off on the page of settings, a visit writes nothing to the profile folder; the
/// list that was there is left as it is, and can still be read and deleted from.
#[test]
fn with_the_setting_off_nothing_is_written_on_a_visit() {
    let folder = tempfile::tempdir().expect("a folder");
    let (store, mut page) = start(folder.path());
    visit(&store, &mut page, BOOK, "The Rust Book", NOW - 7200);
    drop(page);
    let written = std::fs::read(folder.path().join(FILE)).expect("the file");

    // The person turns it off on the page of settings: Privacy, Tab to the switch, Enter.
    let mut loaded = window::load(Some(folder.path()), None, &BTreeSet::new());
    assert!(keeps_history(&loaded.profile, &window::context()));
    let mut settings = SettingsPage::open(
        window::context(),
        window::keymap(),
        loaded.profile.clone(),
        loaded.facts(),
        OpenAt::Menu,
    );
    settings.show_category(Cat::Privacy);
    let mut presses = 0;
    while settings.focus != SettingsStop::Thing("history.keep") {
        assert!(settings.press(SettingsKey::Tab));
        presses += 1;
        assert!(
            presses < 120,
            "Tab never reached the switch: {:?}",
            settings.focus
        );
    }
    settings.press(SettingsKey::Enter);
    assert_eq!(settings.value("history.keep"), "off");
    loaded.keep(&settings.profile);
    drop(settings);

    // The next start reads the setting, and a visit changes nothing in the folder.
    let loaded = window::load(Some(folder.path()), None, &BTreeSet::new());
    assert!(!keeps_history(&loaded.profile, &window::context()));
    let (store, mut page) = start(folder.path());
    page.keeping = keeps_history(&loaded.profile, &window::context());
    let before: Vec<_> = listing(folder.path());
    visit(&store, &mut page, REVIEWS, "Rust book reviews", NOW - 60);
    visit(
        &store,
        &mut page,
        GUIDE,
        "Example Domain: the guide",
        NOW - 30,
    );
    assert_eq!(listing(folder.path()), before);
    assert_eq!(std::fs::read(folder.path().join(FILE)).unwrap(), written);
    assert_eq!(page.history.borrow().len(), 1);
    // The page says why no page is being added.
    assert!(
        names(&describe(&page))
            .iter()
            .any(|name| name.starts_with("The list is off in the settings"))
    );
    // What was there can still be deleted.
    page.click(Stop::Delete(BOOK.to_owned()));
    write_changes(&mut page, Some(&store)).expect("written");
    let (_store, page) = start(folder.path());
    assert!(page.history.borrow().is_empty());
}

/// Presses Tab on the page until the keyboard is on the stop.
fn tab_to(page: &mut Page, stop: Stop) {
    for _ in 0..60 {
        if page.focus == stop {
            return;
        }
        assert!(page.press(Key::Tab));
    }
    panic!("Tab never reached {stop:?}: {:?}", page.focus);
}

/// The last hour is cleared with the keys of the form, the older pages are kept across a restart,
/// the history and the file are the same for "Everything", and a form with no box ticked changes
/// nothing (rules CL1 and CL2). What the window clears besides the history is the page test of the
/// engine (`clear_page`), and `Page::take_clear` is what it is handed.
#[test]
fn the_last_hour_is_cleared_with_the_keys_of_the_form_and_the_rest_is_kept_across_a_restart() {
    let folder = tempfile::tempdir().expect("a folder");
    let (store, mut page) = start(folder.path());
    visit(&store, &mut page, BOOK, "The Rust Book", NOW - 7200);
    visit(&store, &mut page, REVIEWS, "Rust book reviews", NOW - 600);
    visit(
        &store,
        &mut page,
        GUIDE,
        "Example Domain: the guide",
        NOW - 60,
    );
    assert_eq!(page.history.borrow().len(), 3);

    // The form opens with the last hour chosen and nothing ticked; "Clear" does nothing yet.
    page.open_clearing();
    assert_eq!(page.focus, Stop::Range(Range::LastHour));
    let items = describe(&page);
    let boxes: Vec<(&str, bool)> = items
        .iter()
        .filter(|item| item.kind == preck_shell::bookmarks::describe::Kind::Check)
        .map(|item| (item.name.as_str(), item.checked))
        .collect();
    assert_eq!(
        boxes,
        [
            ("History", false),
            ("Cookies and site data", false),
            ("Cached files", false),
            ("The list of downloads", false),
            ("Your answers to sites", false),
        ]
    );
    tab_to(&mut page, Stop::ClearYes);
    page.press(Key::Enter);
    assert_eq!(page.line.as_deref(), Some("Choose what to clear."));
    assert_eq!(page.history.borrow().len(), 3);
    assert!(page.take_clear().is_none());
    write_changes(&mut page, Some(&store)).expect("nothing to write");

    // Tick "History" with Space, and press "Clear".
    tab_to(&mut page, Stop::Box(Data::History));
    page.press(Key::Space);
    assert!(
        describe(&page)
            .iter()
            .any(|item| item.name == "History" && item.checked)
    );
    tab_to(&mut page, Stop::ClearYes);
    page.press(Key::Enter);
    assert_eq!(page.line.as_deref(), Some("Cleared: history."));
    assert_eq!(page.history.borrow().len(), 1);
    let request = page.take_clear().expect("the window is asked");
    assert_eq!(request.range, Range::LastHour);
    assert_eq!(request.since, Some(NOW - 3600));
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);

    // The restart reads what is kept: only the page from two hours ago.
    let (store, mut page) = start(folder.path());
    assert_eq!(page.history.borrow().len(), 1);
    assert!(page.history.borrow().get(BOOK).is_some());

    // "Everything" takes the rest, and the file with it.
    page.open_clearing();
    page.click(Stop::Range(Range::Everything));
    page.click(Stop::Box(Data::History));
    page.click(Stop::ClearYes);
    assert!(page.history.borrow().is_empty());
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);
    let (_store, page) = start(folder.path());
    assert!(page.history.borrow().is_empty());
}

/// The button "Clear browsing data" of Settings, Privacy and protection is pressed with the keys, and the
/// window is told which button it was (it opens the form on the history page).
#[test]
fn the_button_of_settings_asks_the_window_for_the_form() {
    let loaded = window::load(None, None, &BTreeSet::new());
    let mut settings = SettingsPage::open(
        window::context(),
        window::keymap(),
        loaded.profile.clone(),
        loaded.facts(),
        OpenAt::Menu,
    );
    settings.show_category(Cat::Privacy);
    let mut presses = 0;
    while settings.focus != SettingsStop::Thing(window::CLEAR_DATA) {
        assert!(settings.press(SettingsKey::Tab));
        presses += 1;
        assert!(
            presses < 160,
            "Tab never reached the button: {:?}",
            settings.focus
        );
    }
    assert!(settings.take_pressed().is_empty());
    settings.press(SettingsKey::Enter);
    assert_eq!(settings.take_pressed(), [window::CLEAR_DATA]);
}

/// A profile folder that has never had a visit has no history file, and one with no `--profile`
/// keeps the list in memory only.
#[test]
fn no_file_is_made_before_a_visit_and_no_profile_means_memory_only() {
    let folder = tempfile::tempdir().expect("a folder");
    let (_store, page) = start(folder.path());
    assert!(page.history.borrow().is_empty());
    assert!(listing(folder.path()).is_empty());

    let mut page = open(None);
    page.visit(BOOK, Some("The Rust Book"), NOW);
    write_changes(&mut page, None).expect("nothing to write");
    assert_eq!(page.history.borrow().len(), 1);
}

/// A file that cannot be read is left exactly as it is, and the page says so.
#[test]
fn a_file_that_cannot_be_read_is_left_as_it_is() {
    let folder = tempfile::tempdir().expect("a folder");
    std::fs::write(folder.path().join(FILE), "{ not json").expect("a file");
    let (store, mut page) = start(folder.path());
    assert!(page.unreadable.is_some());
    visit(&store, &mut page, BOOK, "The Rust Book", NOW);
    assert_eq!(
        std::fs::read_to_string(folder.path().join(FILE)).unwrap(),
        "{ not json"
    );
    assert!(names(&describe(&page)).contains(&"The file of the history could not be read. It was left as it is, and nothing will be kept until it is mended or taken away."));
}

fn listing(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("a folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}
