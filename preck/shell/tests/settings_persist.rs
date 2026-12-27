// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The settings page across a restart (issue #285, rule EN3 and test ET6 of
//! `docs/design/ux/settings.md`): a setting is changed on the page, the browser is started again
//! on the same profile folder, and the setting is found kept, with its mark and its "Put back".
//! A setting that the file beside the program fixes cannot be changed, and the page says why. A
//! word of a setting's sentence finds it. The test needs neither the window nor the engine: it
//! drives the page with the keys and clicks the window passes to it, and it reads the file and the
//! folder as the window does at its start (`settings::window::load`).

use std::collections::BTreeSet;
use std::path::Path;

use preck_shell::settings::describe::{Item, Kind, describe};
use preck_shell::settings::page::{Key, OpenAt, Page, Stop};
use preck_shell::settings::tree::Cat;
use preck_shell::settings::window::{self, Loaded};
use preck_shell::tab::saved::SavedTabs;

/// Starts the browser on a profile folder: reads it as the window does, and opens the page.
fn start(profile: &Path, fixed: Option<&Path>, at: OpenAt) -> (Loaded, Page) {
    let loaded = window::load(Some(profile), fixed, &BTreeSet::new());
    let page = Page::open(
        window::context(),
        window::keymap(),
        loaded.profile.clone(),
        loaded.facts(),
        at,
    );
    (loaded, page)
}

fn names(items: &[Item]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

fn item<'a>(items: &'a [Item], name: &str) -> &'a Item {
    items
        .iter()
        .find(|item| item.name == name)
        .unwrap_or_else(|| panic!("no item named {name:?} in {:?}", names(items)))
}

#[test]
fn a_changed_setting_is_kept_when_the_browser_is_started_again_and_put_back_restores_the_usual_value()
 {
    let folder = tempfile::tempdir().expect("a folder");

    // The first start: the text size is changed with the keys a person uses. Tab goes to the
    // setting, Enter opens the list, Down moves in it, Enter chooses.
    let (mut loaded, mut page) = start(folder.path(), None, OpenAt::Menu);
    page.show_category(Cat::Appearance);
    assert_eq!(page.value("appearance.text_size"), "100");
    let mut presses = 0;
    while page.focus != Stop::Thing("appearance.text_size") {
        assert!(page.press(Key::Tab));
        presses += 1;
        assert!(
            presses < 20,
            "Tab never reached the text size: {:?}",
            page.focus
        );
    }
    page.press(Key::Enter);
    page.press(Key::Down);
    page.press(Key::Enter);
    assert_eq!(page.value("appearance.text_size"), "125");
    loaded.keep(&page.profile);
    drop(page);

    // The second start, on the same folder: it is found as it was left, with its mark.
    let (mut loaded, mut page) = start(folder.path(), None, OpenAt::Menu);
    assert_eq!(page.value("appearance.text_size"), "125");
    assert!((window::text_scale(&loaded.profile, &window::context()) - 1.25).abs() < f32::EPSILON);
    page.show_category(Cat::Appearance);
    let items = describe(&page);
    assert!(item(&items, "Text size of the browser's own windows").changed);
    assert!(names(&items).contains(&"Changed by you"));
    assert!(
        names(&items).contains(&"Put back: Text size of the browser's own windows"),
        "{:?}",
        names(&items)
    );

    // "Put back" restores the usual value, and that is kept too.
    page.click(Stop::PutBack("appearance.text_size"));
    assert_eq!(page.value("appearance.text_size"), "100");
    loaded.keep(&page.profile);
    drop(page);
    let (_loaded, page) = start(folder.path(), None, OpenAt::Menu);
    assert_eq!(page.value("appearance.text_size"), "100");
    assert!(!names(&describe(&page)).contains(&"Changed by you"));
}

#[test]
fn the_mode_the_keys_and_the_list_of_sites_are_kept_too() {
    let folder = tempfile::tempdir().expect("a folder");
    let (mut loaded, mut page) = start(folder.path(), None, OpenAt::Menu);
    // A key for Settings of the person's own choosing.
    let given = page
        .keymap
        .give_key(&page.profile, "settings.open", "Ctrl+Alt+J", false);
    assert!(given.ok, "{:?}", given.line);
    page.profile = given.profile;
    loaded.keep(&page.profile);
    drop(page);
    let (loaded, page) = start(folder.path(), None, OpenAt::Menu);
    assert_eq!(
        page.keymap.keys_of(&page.profile, "settings.open"),
        ["Ctrl+,".to_owned(), "Ctrl+Alt+J".to_owned()]
    );
    assert_eq!(
        window::command_for_keys(&loaded.profile, "Ctrl+Alt+J").map(|command| command.name()),
        Some("settings.open")
    );
}

#[test]
fn a_setting_that_the_file_fixes_cannot_be_changed_and_says_why() {
    let folder = tempfile::tempdir().expect("a folder");
    let fixed = folder.path().join("fixed-settings.json");
    std::fs::write(&fixed, "{\"blocking.update_lists\": \"off\"}").expect("the file");
    let profile = folder.path().join("profile");
    let (_loaded, mut page) = start(&profile, Some(&fixed), OpenAt::Menu);
    page.show_category(Cat::Privacy);
    assert!(page.is_fixed("blocking.update_lists"));
    assert_eq!(page.value("blocking.update_lists"), "off");
    let before = page.profile.clone();
    // A press on the switch, as a click does it.
    page.click(Stop::Thing("blocking.update_lists"));
    assert_eq!(
        page.value("blocking.update_lists"),
        "off",
        "a fixed switch turned over"
    );
    assert_eq!(page.profile.own, before.own);
    assert!(
        page.said.iter().any(|line| line.contains("fixed")),
        "the page said nothing of why: {:?}",
        page.said
    );
}

#[test]
fn a_file_that_is_not_read_is_listed_and_the_rest_of_it_still_counts() {
    let folder = tempfile::tempdir().expect("a folder");
    let fixed = folder.path().join("fixed-settings.json");
    std::fs::write(
        &fixed,
        "{\"blocking.update_lists\": \"off\", \"search.engine\": \"x\"}",
    )
    .expect("the file");
    let (_loaded, mut page) = start(&folder.path().join("profile"), Some(&fixed), OpenAt::Menu);
    page.show_category(Cat::About);
    let items = describe(&page);
    assert!(
        items
            .iter()
            .any(|item| item.name.contains("search.engine") && item.name.contains("not used")),
        "{:?}",
        names(&items)
    );
    assert!(page.is_fixed("blocking.update_lists"));
}

#[test]
fn a_word_of_the_sentence_of_a_setting_finds_it() {
    let folder = tempfile::tempdir().expect("a folder");
    let (_loaded, mut page) = start(folder.path(), None, OpenAt::Menu);
    // "smaller" is in the sentence of the zoom, and in no name of the page.
    page.type_search("smaller");
    let items = describe(&page);
    assert!(
        names(&items).contains(&"Zoom for web pages"),
        "{:?}",
        names(&items)
    );
    assert!(
        items
            .iter()
            .any(|item| item.kind == Kind::Choice { open: false } &&
                item.name == "Zoom for web pages")
    );
    // A word that no setting has finds none, and says so.
    page.type_search("donate");
    let items = describe(&page);
    assert!(!names(&items).contains(&"Zoom for web pages"));
}

#[test]
fn a_file_that_cannot_be_read_is_left_as_it_is_and_the_page_says_so() {
    let folder = tempfile::tempdir().expect("a folder");
    std::fs::write(folder.path().join("settings.json"), "{ not json").expect("a file");
    let (mut loaded, mut page) = start(folder.path(), None, OpenAt::Menu);
    assert!(loaded.unreadable.is_some());
    assert!(
        names(&describe(&page))
            .iter()
            .any(|name| name.contains("could not be read")),
        "{:?}",
        names(&describe(&page))
    );
    page.show_category(Cat::Appearance);
    page.choose("appearance.text_size", "150");
    loaded.keep(&page.profile);
    assert_eq!(
        std::fs::read_to_string(folder.path().join("settings.json")).expect("the file"),
        "{ not json"
    );
}

#[test]
fn the_address_of_the_page_is_written_to_disk_only_while_the_setting_asks_for_the_tabs() {
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("last-tabs.txt");
    let (mut loaded, mut page) = start(folder.path(), None, OpenAt::Menu);

    // The usual setting, "A new tab": a page was opened, and nothing of it is on disk.
    loaded.remember_tabs(&[SavedTabs::read("https://example.org/two.html")]);
    assert!(
        !file.exists(),
        "an address was written with nobody having asked for it"
    );

    // "The tabs of last time": the address is kept, and read back at the next start.
    page.choose("startup.open", "last_tabs");
    loaded.keep(&page.profile);
    loaded.remember_tabs(&[SavedTabs::read("https://example.org/two.html")]);
    assert_eq!(
        std::fs::read_to_string(&file).expect("the file").trim(),
        "https://example.org/two.html"
    );
    let (mut loaded, mut page) = start(folder.path(), None, OpenAt::Menu);
    assert_eq!(
        loaded.store.as_ref().expect("a store").last_tabs(),
        [SavedTabs::read("https://example.org/two.html")]
    );

    // Back to "A new tab", by hand: the file goes, and the next page does not bring it back.
    page.choose("startup.open", "new_tab");
    loaded.keep(&page.profile);
    loaded.forget_tabs();
    assert!(
        !file.exists(),
        "the file stayed after the setting was changed back"
    );
    loaded.remember_tabs(&[SavedTabs::read("https://example.org/three.html")]);
    assert!(!file.exists());
}

#[test]
fn a_line_that_promises_what_this_build_does_not_do_is_not_on_the_page() {
    let folder = tempfile::tempdir().expect("a folder");
    let (_loaded, mut page) = start(folder.path(), None, OpenAt::Menu);

    // Rule EG2: nothing brings the tabs back after an update or a crash in this build.
    let items = describe(&page);
    assert!(
        !names(&items)
            .iter()
            .any(|name| name.contains("your tabs come back")),
        "{:?}",
        names(&items)
    );
    page.type_search("crash");
    assert!(
        !describe(&page)
            .iter()
            .any(|item| item.name == "When the browser starts, open"),
        "a search for a crash found the setting of the start"
    );
    page.type_search("");

    // Rule EA4: "Check now" is not on the page, so the line under the switch for updates
    // does not point at it, and the version is said once.
    page.show_category(Cat::About);
    let items = describe(&page);
    let lines = names(&items);
    assert!(
        !lines.iter().any(|name| name.contains("Check now")),
        "{lines:?}"
    );
    assert!(
        lines.contains(&"This copy does not check for updates."),
        "{lines:?}"
    );
    assert_eq!(
        lines.iter().filter(|name| **name == "This version").count(),
        1,
        "{lines:?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|name| name.starts_with("Version "))
            .count(),
        1,
        "{lines:?}"
    );
}
