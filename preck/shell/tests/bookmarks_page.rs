// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bookmarks across a restart (issue #345, `docs/design/ux/bookmarks.md`, section 4): a page is
//! kept, found on the bookmarks page and through the suggestions of the address field, its name is
//! edited, it is moved into a folder, deleted and taken back, and after each stage the browser is
//! started again on the same profile folder and what was kept is read. The test needs neither the
//! window nor the engine: it drives the page with the keys and clicks the window passes to it, and
//! reads the file and the folder as the window does at its start (`bookmarks::open`).

use std::path::Path;

use preck_shell::bookmarks::describe::{Item, Kind, describe};
use preck_shell::bookmarks::model::Item as Kept;
use preck_shell::bookmarks::page::{Kept as Outcome, Key, OpenAt, Page, Stop};
use preck_shell::bookmarks::store::{FILE, Store};
use preck_shell::bookmarks::suggest::suggest;
use preck_shell::bookmarks::{open, transfer, write_changes};

const GUIDE: &str = "https://example.org/guide/start";

/// Starts the browser on a profile folder: reads it as the window does.
fn start(folder: &Path) -> (Store, Page) {
    let store = Store::new(folder);
    let page = open(Some(&store));
    (store, page)
}

fn type_into(page: &mut Page, text: &str) {
    for letter in text.chars() {
        page.text(&letter.to_string());
    }
}

fn clear_field(page: &mut Page) {
    for _ in 0..80 {
        page.backspace();
    }
}

fn names(items: &[Item]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

#[test]
fn a_page_is_kept_found_edited_moved_deleted_and_taken_back_across_restarts() {
    let folder = tempfile::tempdir().expect("a folder");

    // The first start: nothing is kept, and the page says how to keep a page. The star's press
    // (`keep`) keeps the page that is on screen.
    let (store, mut page) = start(folder.path());
    assert!(page.bookmarks.borrow().is_empty());
    assert_eq!(
        describe(&page).last().map(|item| item.name.as_str()),
        Some(
            "Nothing is kept yet. Press Ctrl+D, or the star in the address field, on a page you want to keep."
        )
    );
    assert_eq!(
        page.keep(Some("Example Domain: the guide"), GUIDE, 100),
        Outcome::New(vec![0])
    );
    assert_eq!(
        page.line.as_deref(),
        Some("Bookmark kept: Example Domain: the guide")
    );
    write_changes(&mut page, Some(&store)).expect("written");
    assert!(folder.path().join(FILE).exists());
    drop(page);

    // The second start: it is kept. It is found on the bookmarks page, by two words that are in
    // its name and its address, and through the suggestions of the address field.
    let (store, mut page) = start(folder.path());
    assert_eq!(
        page.kept_at("https://example.org/guide/start#top"),
        Some(vec![0])
    );
    page.open(OpenAt::Top);
    type_into(&mut page, "GUIDE example.org");
    assert_eq!(page.rows().len(), 1);
    let items = describe(&page);
    assert!(names(&items).contains(&"Example Domain: the guide"));
    let rows = suggest(&page.bookmarks.borrow(), "exam gui");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].url, GUIDE);
    assert_eq!(rows[0].shown, "example.org/guide/start");
    assert_eq!(
        rows[0].name(),
        "Example Domain: the guide, example.org/guide/start, bookmark"
    );
    assert!(suggest(&page.bookmarks.borrow(), "exam python").is_empty());

    // A press on its name opens the page.
    page.press(Key::Down);
    assert_eq!(page.focus, Stop::Open(vec![0]));
    page.press(Key::Enter);
    assert_eq!(page.take_open().as_deref(), Some(GUIDE));

    // Its name is edited with the keys a person uses: Tab to Edit, Enter, the field is ready.
    page.focus = Stop::Search;
    page.press(Key::Escape);
    assert_eq!(page.search, "");
    choose(&mut page, Stop::Edit(vec![0]));
    clear_field(&mut page);
    type_into(&mut page, "The guide");
    page.press(Key::Enter);
    assert_eq!(page.focus, Stop::More(vec![0]));
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);

    // The third start: the new name is kept, and the old one finds nothing.
    let (store, mut page) = start(folder.path());
    assert_eq!(
        page.bookmarks.borrow().get(&[0]).map(Kept::name),
        Some("The guide")
    );
    assert_eq!(suggest(&page.bookmarks.borrow(), "the guide").len(), 1);
    // The address still has the word "guide"; the old name's other words are gone.
    assert!(suggest(&page.bookmarks.borrow(), "domain").is_empty());

    // A folder is made and the page goes into it.
    page.open(OpenAt::Top);
    page.click(Stop::NewFolder);
    clear_field(&mut page);
    type_into(&mut page, "Reading");
    page.press(Key::Enter);
    assert_eq!(
        page.bookmarks.borrow().get(&[1]).map(Kept::name),
        Some("Reading")
    );
    choose(&mut page, Stop::Edit(vec![0]));
    while page.focus != Stop::Folder {
        assert!(page.press(Key::Tab));
    }
    // The button goes from "Other bookmarks" to the bookmarks bar, and then to the folder.
    page.press(Key::Enter);
    page.press(Key::Enter);
    page.press(Key::Tab);
    assert_eq!(page.focus, Stop::Save);
    page.press(Key::Enter);
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);

    // The fourth start: it is in the folder, and a search says so.
    let (store, mut page) = start(folder.path());
    assert_eq!(page.bookmarks.borrow().items.len(), 1);
    assert_eq!(page.bookmarks.borrow().count(), 1);
    page.open(OpenAt::Top);
    type_into(&mut page, "guide");
    let found = page.rows();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].in_folders, ["Reading"]);

    // It is deleted, and the deletion is taken back, and deleted again, and that is kept.
    page.open(OpenAt::Top);
    choose(&mut page, Stop::Delete(vec![0, 0]));
    assert_eq!(page.bookmarks.borrow().count(), 0);
    page.click(Stop::Undo);
    assert_eq!(page.bookmarks.borrow().count(), 1);
    choose(&mut page, Stop::Delete(vec![0, 0]));
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);
    let (_store, page) = start(folder.path());
    assert_eq!(page.bookmarks.borrow().count(), 0);
    assert_eq!(
        page.bookmarks.borrow().items.len(),
        1,
        "the empty folder is kept"
    );
}

#[test]
fn the_star_of_a_kept_page_opens_the_page_with_that_bookmark_to_edit() {
    let folder = tempfile::tempdir().expect("a folder");
    let (store, mut page) = start(folder.path());
    assert_eq!(page.keep(None, GUIDE, 1), Outcome::New(vec![0]));
    // Pressed again, the page is not kept twice, and says where it is.
    let Outcome::Already(path) = page.keep(None, GUIDE, 2) else {
        panic!("a second press adds nothing");
    };
    assert_eq!(page.bookmarks.borrow().count(), 1);
    // A page with no title is named by its address.
    assert_eq!(
        page.bookmarks.borrow().get(&path).map(Kept::name),
        Some(GUIDE)
    );
    page.open(OpenAt::Edit(path));
    assert_eq!(page.focus, Stop::Name);
    let items = describe(&page);
    assert!(
        items
            .iter()
            .any(|item| item.kind == Kind::Field && item.value == GUIDE)
    );
    write_changes(&mut page, Some(&store)).expect("written");
}

#[test]
fn only_pages_of_the_web_are_kept_and_a_damaged_file_is_left_alone() {
    let folder = tempfile::tempdir().expect("a folder");
    let (_store, mut page) = start(folder.path());
    for address in [
        "about:bookmarks",
        "about:blank",
        "javascript:1",
        "data:text/html,a",
        "mailto:a@b.c",
    ] {
        assert_eq!(
            page.keep(Some("x"), address, 1),
            Outcome::Refused,
            "{address}"
        );
    }
    assert!(page.bookmarks.borrow().is_empty());

    // A damaged file is not read, the page says so, and nothing is written over it.
    std::fs::write(folder.path().join(FILE), "{ damaged").expect("a file");
    let (store, mut page) = start(folder.path());
    assert!(page.unreadable.is_some());
    assert!(names(&describe(&page)).contains(&"The file of bookmarks could not be read. It was left as it is, and nothing will be kept until it is mended or taken away."));
    page.keep(Some("A page"), GUIDE, 1);
    write_changes(&mut page, Some(&store)).expect("nothing to write is not an error");
    assert_eq!(
        std::fs::read_to_string(folder.path().join(FILE)).unwrap(),
        "{ damaged"
    );
}

// ---------- import and export as an HTML file (issue #83, section 5 of the design note) ----------

const FIREFOX_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/bookmarks-firefox.html"
);
const CHROME_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/bookmarks-chrome.html"
);

/// "Edit" and "Delete" are in the menu of the row's dots.
fn choose(page: &mut Page, stop: Stop) {
    if let Stop::Edit(path) | Stop::Delete(path) = &stop {
        page.click(Stop::More(path.clone()));
    }
    page.click(stop);
}

/// What a person does: presses the button, types the place of the file, presses Enter. The
/// window does what the page asked for after each key, as `transfer::run` does here.
fn through_the_form(page: &mut Page, button: Stop, file: &str) {
    page.click(button);
    assert_eq!(page.focus, Stop::File);
    for _ in 0..400 {
        page.backspace();
    }
    type_into(page, file);
    assert!(page.press(Key::Enter));
    transfer::run(page, 1_800_000_000);
}

fn folder_names(page: &Page, path: &[usize]) -> Vec<String> {
    match page.bookmarks.borrow().get(path) {
        Some(Kept::Folder(folder)) => folder
            .items
            .iter()
            .map(|item| item.name().to_owned())
            .collect(),
        other => panic!("{path:?} is not a folder: {other:?}"),
    }
}

#[test]
fn a_file_from_firefox_and_one_from_chrome_import_with_their_folders_and_our_export_reads_back() {
    let folder = tempfile::tempdir().expect("a folder");
    let (store, mut page) = start(folder.path());
    assert_eq!(page.keep(Some("Mine"), GUIDE, 1), Outcome::New(vec![0]));
    page.open(OpenAt::Top);

    // Firefox's file: every folder arrives, in one new folder, beside what was kept.
    through_the_form(&mut page, Stop::Import, FIREFOX_FILE);
    assert!(page.transfer.is_none(), "{:?}", page.transfer);
    assert_eq!(
        page.line.as_deref(),
        Some(
            "Imported 5 bookmarks into the folder Imported from bookmarks-firefox.html. 2 entries were left out: they are not pages of the web or files."
        )
    );
    assert_eq!(page.bookmarks.borrow().items.len(), 2);
    assert_eq!(
        page.bookmarks.borrow().get(&[0]).map(Kept::name),
        Some("Mine")
    );
    assert_eq!(
        page.bookmarks.borrow().get(&[1]).map(Kept::name),
        Some("Imported from bookmarks-firefox.html")
    );
    assert_eq!(
        folder_names(&page, &[1]),
        ["Mozilla Firefox", "Bookmarks Toolbar", "Other Bookmarks"]
    );
    assert_eq!(
        folder_names(&page, &[1, 1]),
        ["Tom & Jerry: the \"A\" page", "Reading"]
    );
    let bookmarks = page.bookmarks.borrow().clone();
    let Some(Kept::Link(link)) = bookmarks.get(&[1, 1, 0]) else {
        panic!("a page");
    };
    assert_eq!(link.url, "https://example.org/a?x=1&y=2");
    assert_eq!(link.added, 1_700_000_200);
    assert_eq!(folder_names(&page, &[1, 1, 1]), ["The Rust Book"]);
    assert_eq!(folder_names(&page, &[1, 2]), ["Un été en ligne"]);
    assert_eq!(page.focus, Stop::More(vec![1]));
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);

    // After a restart it is all there, and the page finds a page of it with the folders it is in.
    let (store, mut page) = start(folder.path());
    assert_eq!(page.bookmarks.borrow().count(), 6);
    page.open(OpenAt::Top);
    type_into(&mut page, "rust");
    let found = page.rows();
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].in_folders,
        [
            "Imported from bookmarks-firefox.html",
            "Bookmarks Toolbar",
            "Reading"
        ]
    );

    // Chrome's file, as Chrome writes it: lines end with CR LF (the copy in the repository has
    // LF, so the test makes the other), the items of "Other bookmarks" come loose after the
    // bar folder with no heading, and an address holds a raw &. The empty folder stays empty.
    let chrome_text = std::fs::read_to_string(CHROME_FILE).expect("the Chrome file");
    assert!(!chrome_text.contains('\r'));
    let crlf_folder = folder.path().join("crlf");
    std::fs::create_dir(&crlf_folder).expect("a folder");
    let crlf_file = crlf_folder.join("bookmarks-chrome.html");
    std::fs::write(&crlf_file, chrome_text.replace('\n', "\r\n")).expect("a file");
    page.open(OpenAt::Top);
    through_the_form(&mut page, Stop::Import, &crlf_file.display().to_string());
    assert_eq!(
        page.line.as_deref(),
        Some("Imported 4 bookmarks into the folder Imported from bookmarks-chrome.html.")
    );
    assert_eq!(page.bookmarks.borrow().items.len(), 3);
    assert_eq!(
        folder_names(&page, &[2]),
        ["Bookmarks bar", "A page of Other bookmarks", "Empty folder"]
    );
    assert_eq!(folder_names(&page, &[2, 0]), ["Example Domain", "News"]);
    assert_eq!(folder_names(&page, &[2, 0, 1]), ["News & weather", "Local"]);
    assert_eq!(
        folder_names(&page, &[2, 0, 1, 1]),
        ["A page on this computer"]
    );
    let bookmarks = page.bookmarks.borrow().clone();
    let Some(Kept::Link(loose)) = bookmarks.get(&[2, 1]) else {
        panic!("a page");
    };
    assert_eq!(loose.url, "https://other.example.net/?a=1&b=2");
    let bookmarks = page.bookmarks.borrow().clone();
    let Some(Kept::Link(raw)) = bookmarks.get(&[2, 0, 1, 0]) else {
        panic!("a page");
    };
    assert_eq!(raw.url, "https://news.example.org/world?edition=uk&ref=bar");
    assert_eq!(folder_names(&page, &[2, 2]), Vec::<String>::new());
    write_changes(&mut page, Some(&store)).expect("written");
    drop(page);

    // Export: the file is written once, is never replaced, and imports as what was exported.
    let (_store, mut page) = start(folder.path());
    assert_eq!(page.bookmarks.borrow().count(), 10);
    let out = folder.path().join("out.html");
    through_the_form(&mut page, Stop::Export, &out.display().to_string());
    assert!(page.transfer.is_none());
    assert_eq!(
        page.line
            .as_deref()
            .map(|line| line.starts_with("Exported 10 bookmarks to ")),
        Some(true)
    );
    let text = std::fs::read_to_string(&out).expect("the exported file");
    assert!(text.starts_with("<!DOCTYPE NETSCAPE-Bookmark-file-1>"));
    assert!(text.contains("<DT><H3 ADD_DATE=\"1700000001\">News</H3>"));
    assert!(text.contains("Tom &amp; Jerry: the &quot;A&quot; page"));
    let again = transfer::read(&out).expect("our file is read");
    assert_eq!(again.items, page.bookmarks.borrow().items);
    assert_eq!((again.links, again.skipped), (10, 0));
    through_the_form(&mut page, Stop::Export, &out.display().to_string());
    assert_eq!(
        page.transfer.as_ref().and_then(|t| t.error.as_deref()),
        Some("A file is there already, and it is not replaced. Type another name.")
    );
    assert_eq!(std::fs::read_to_string(&out).unwrap(), text);

    // The import of a whole import is taken back with one Delete and Undo.
    page.press(Key::Escape);
    assert_eq!(page.focus, Stop::Export);
    choose(&mut page, Stop::Delete(vec![2]));
    assert_eq!(page.bookmarks.borrow().count(), 6);
    page.click(Stop::Undo);
    assert_eq!(page.bookmarks.borrow().count(), 10);
}

#[test]
fn the_form_of_import_is_reached_by_tab_leaves_with_escape_and_says_why_it_refuses() {
    let folder = tempfile::tempdir().expect("a folder");
    let (store, mut page) = start(folder.path());
    // Export with nothing kept says so and opens no form.
    page.click(Stop::Export);
    assert!(page.transfer.is_none());
    assert_eq!(
        page.line.as_deref(),
        Some("Nothing is kept yet, so there is nothing to export.")
    );
    // Tab goes from the search field to the buttons, in order.
    page.focus = Stop::Search;
    for stop in [Stop::NewFolder, Stop::Import, Stop::Export] {
        page.press(Key::Tab);
        assert_eq!(page.focus, stop);
    }
    page.press(Key::ShiftTab);
    assert!(page.press(Key::Enter));
    assert_eq!(page.focus, Stop::File);
    let names_now: Vec<String> = describe(&page).iter().map(|i| i.name.clone()).collect();
    assert!(names_now.contains(&"Import bookmarks from a file".to_owned()));
    assert!(names_now.contains(&"Import file".to_owned()));
    assert!(names_now.contains(&"Choose a file".to_owned()));
    // The form's stops come straight after the buttons, in the order of Tab: the field, the
    // button that opens the system's file window (W2), the button that imports, and Cancel.
    page.press(Key::Tab);
    assert_eq!(page.focus, Stop::Choose);
    page.press(Key::Tab);
    assert_eq!(page.focus, Stop::Go);
    page.press(Key::Tab);
    assert_eq!(page.focus, Stop::Leave);
    // Nothing typed, nothing read; the reason is in the form.
    page.press(Key::ShiftTab);
    page.press(Key::Enter);
    transfer::run(&mut page, 1);
    assert_eq!(
        page.transfer.as_ref().and_then(|t| t.error.as_deref()),
        Some("Type where the file is.")
    );
    // Escape leaves the form and the keyboard goes back to the button.
    assert!(page.press(Key::Escape));
    assert!(page.transfer.is_none());
    assert_eq!(page.focus, Stop::Import);

    // A file of something else is refused, and nothing was changed or written.
    let text = folder.path().join("notes.txt");
    std::fs::write(&text, "Shopping: milk.").expect("a file");
    through_the_form(&mut page, Stop::Import, &text.display().to_string());
    assert_eq!(
        page.transfer.as_ref().and_then(|t| t.error.as_deref()),
        Some(
            "That is not a file of bookmarks. Browsers save one as an HTML file when asked to export their bookmarks."
        )
    );
    assert!(page.bookmarks.borrow().is_empty());
    write_changes(&mut page, Some(&store)).expect("nothing to write");
    assert!(!folder.path().join(FILE).exists());

    // Opened from the welcome page, the page has the form of import open at once.
    page.open(OpenAt::Import);
    assert_eq!(page.focus, Stop::File);
    assert!(page.transfer.is_some());

    // While the file in the profile cannot be read, nothing is imported, and the page says so.
    std::fs::write(folder.path().join(FILE), "{ damaged").expect("a file");
    let (_store, mut page) = start(folder.path());
    page.open(OpenAt::Import);
    assert!(page.transfer.is_none());
    assert_eq!(
        page.line.as_deref(),
        Some("Nothing can be imported while the file of bookmarks cannot be read.")
    );
}

/// W2 (issue #472): the form of import has a button that opens the system's file window. The
/// window itself belongs to the system and is not driven here; what the page does is: ask for it
/// once, put the chosen place in the field, and leave the typed place alone when none is chosen.
#[test]
fn the_button_that_chooses_a_file_asks_for_the_file_window_and_puts_the_place_in_the_field() {
    let folder = tempfile::tempdir().expect("a folder");
    let (_store, mut page) = start(folder.path());

    // The form of export has no such button; the form of import has it, between the field and
    // the button that imports.
    assert_eq!(page.keep(Some("Mine"), GUIDE, 1), Outcome::New(vec![0]));
    page.open(OpenAt::Top);
    page.click(Stop::Export);
    assert!(page.transfer.is_some());
    assert!(!page.stops().contains(&Stop::Choose));
    page.click(Stop::Import);
    assert_eq!(page.focus, Stop::File);
    let stops = page.stops();
    let at = |stop: Stop| {
        stops
            .iter()
            .position(|other| *other == stop)
            .expect("a stop")
    };
    assert_eq!(at(Stop::Choose), at(Stop::File) + 1);
    assert_eq!(at(Stop::Go), at(Stop::Choose) + 1);
    let button = describe(&page)
        .into_iter()
        .find(|item| item.stop == Some(Stop::Choose))
        .expect("the button is in what the window draws");
    assert_eq!(
        (button.kind, button.name.as_str()),
        (Kind::Button, "Choose a file")
    );

    // Pressing it asks for the window, once, and a second press while it is open asks for
    // nothing more.
    type_into(&mut page, "typed.html");
    assert!(!page.take_choose());
    page.click(Stop::Choose);
    assert!(page.choosing);
    page.click(Stop::Choose);
    assert!(page.take_choose());
    assert!(!page.take_choose());

    // The person closed the window without a file: what was typed is still there.
    page.chosen(None);
    assert!(!page.choosing);
    assert_eq!(
        page.transfer.as_ref().map(|t| t.file.as_str()),
        Some("typed.html")
    );

    // With a file: its place replaces the field, the error of a try before is gone, the keyboard
    // is on "Import file", and Enter reads it.
    page.transfer_failed("There is no file there.");
    page.click(Stop::Choose);
    assert!(page.take_choose());
    page.chosen(Some(FIREFOX_FILE));
    let transfer = page.transfer.as_ref().expect("the form is open");
    assert_eq!(transfer.file, FIREFOX_FILE);
    assert_eq!(transfer.error, None);
    assert_eq!(page.focus, Stop::Go);
    assert!(page.press(Key::Enter));
    transfer::run(&mut page, 1_800_000_000);
    assert!(page.transfer.is_none(), "{:?}", page.transfer);
    assert_eq!(page.bookmarks.borrow().count(), 6);

    // Typing the place still works after the button was there.
    page.open(OpenAt::Top);
    through_the_form(&mut page, Stop::Import, CHROME_FILE);
    assert!(page.transfer.is_none(), "{:?}", page.transfer);

    // An answer that comes after the form was left changes nothing.
    page.click(Stop::Import);
    page.click(Stop::Choose);
    assert!(page.take_choose());
    page.press(Key::Escape);
    assert!(page.transfer.is_none());
    page.chosen(Some(FIREFOX_FILE));
    assert!(page.transfer.is_none());
    assert!(!page.choosing);
}
