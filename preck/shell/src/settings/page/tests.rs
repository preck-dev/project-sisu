// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tests of the page of settings: its lines, its keys and what they change.

use super::*;
use crate::settings::fixed::{apply, read_file};

fn page(profile: Profile, at: OpenAt) -> Page {
    let context = Context::model();
    Page::open(context, Keymap::model(), profile, Facts::default(), at)
}

fn fresh() -> Profile {
    Profile::new(&Context::model())
}

fn keys(page: &mut Page, presses: &[&str]) {
    for press in presses {
        if let Some(text) = press.strip_prefix("type:") {
            page.type_search(text);
            continue;
        }
        let key = match *press {
            "Tab" => Key::Tab,
            "Shift+Tab" => Key::ShiftTab,
            "Up" => Key::Up,
            "Down" => Key::Down,
            "Space" => Key::Space,
            "Enter" => Key::Enter,
            "Escape" => Key::Escape,
            other => panic!("no such key: {other}"),
        };
        page.press(key);
    }
}

fn at(mut page: Page, stop: Stop) -> Page {
    page.set_focus(stop);
    page
}

fn said(page: &Page, line: &str) -> bool {
    page.said.iter().any(|said| said == line)
}

fn theme(page: &Page) -> String {
    page.value("appearance.theme")
}

#[test]
fn about_of_the_menu_opens_the_category_about_with_the_keyboard_on_the_list() {
    let p = page(fresh(), OpenAt::About);
    assert_eq!(p.cat, Cat::About);
    assert_eq!(p.focus, Stop::Categories);
}

/// The rows of the table of section 10.3, as runs of keys on the page.
#[test]
fn row_1_opened_from_the_menu_in_privacy_first() {
    let mut p = page(fresh().in_mode(Mode::PrivacyFirst), OpenAt::Menu);
    keys(&mut p, &["Tab", "Tab", "Down", "Tab"]);
    assert_eq!(p.focus, Stop::Thing("protection.mode"));
    assert_eq!(p.on.as_deref(), Some("privacy-first"));
    assert_eq!(p.cat, Cat::Privacy);
    assert_eq!(p.mode(), Mode::PrivacyFirst);
}

#[test]
fn rows_2_and_3_an_arrow_moves_to_the_other_mode_and_space_chooses_it() {
    let mut p = page(fresh().in_mode(Mode::PrivacyFirst), OpenAt::ChangeMode);
    keys(&mut p, &["Up"]);
    assert_eq!(p.focus, Stop::Thing("protection.mode"));
    assert_eq!(p.on.as_deref(), Some("user-friendly"));
    assert_eq!(p.mode(), Mode::PrivacyFirst);
    keys(&mut p, &["Space"]);
    assert_eq!(p.mode(), Mode::UserFriendly);
    assert_eq!(p.on.as_deref(), Some("user-friendly"));
    assert!(said(&p, words::MODE_UF_ON));
    assert!(p.question.is_none());
}

#[test]
fn rows_4_5_and_6_a_switch_to_privacy_first_asks_first() {
    let start = || page(fresh(), OpenAt::ChangeMode);
    let mut p = start();
    keys(&mut p, &["Down", "Space"]);
    assert_eq!(p.focus, Stop::Cancel);
    assert!(p.question.is_some());
    assert_eq!(p.mode(), Mode::UserFriendly);
    assert_eq!(
        p.question.as_ref().map(|q| q.heading.as_str()),
        Some("Switch to Privacy first?")
    );
    // Escape is "Cancel": nothing changed, and the keyboard is back on the mode that is on.
    let mut p = start();
    keys(&mut p, &["Down", "Space", "Escape"]);
    assert_eq!(p.focus, Stop::Thing("protection.mode"));
    assert_eq!(p.on.as_deref(), Some("user-friendly"));
    assert_eq!(p.mode(), Mode::UserFriendly);
    // The answer that switches.
    let mut p = start();
    keys(&mut p, &["Down", "Space", "Tab", "Enter"]);
    assert_eq!(p.focus, Stop::Thing("protection.mode"));
    assert_eq!(p.mode(), Mode::PrivacyFirst);
    assert!(said(&p, words::MODE_PF_ON));
}

#[test]
fn rows_7_and_8_a_setting_is_changed_where_the_search_shows_it() {
    let mut p = page(fresh(), OpenAt::Menu);
    keys(
        &mut p,
        &[
            "type:dark",
            "Tab",
            "Tab",
            "Tab",
            "Space",
            "Down",
            "Down",
            "Enter",
        ],
    );
    assert_eq!(p.focus, Stop::Thing("appearance.theme"));
    assert_eq!(p.on.as_deref(), Some("dark"));
    assert_eq!(theme(&p), "dark");
    assert_eq!(p.mode(), Mode::UserFriendly);
    // Escape clears the search, and focus goes to the field (rule EF9).
    let mut p = page(fresh(), OpenAt::Menu);
    keys(&mut p, &["type:dark", "Tab", "Tab", "Tab", "Escape"]);
    assert_eq!(p.focus, Stop::Search);
    assert_eq!(p.text, "");
    assert_eq!(p.mode(), Mode::UserFriendly);
}

#[test]
fn rows_9_to_12_putting_everything_back() {
    // Nothing has been changed: no question.
    let mut p = at(page(fresh(), OpenAt::Menu), Stop::PutAllBack);
    keys(&mut p, &["Enter"]);
    assert_eq!(p.focus, Stop::PutAllBack);
    assert!(said(&p, words::RESET_NOTHING));
    assert!(p.question.is_none());
    let changed =
        || fresh().with_own(&[("appearance.theme", "dark"), ("search.suggestions", "on")]);
    // A question, with focus on "Cancel".
    let mut p = at(page(changed(), OpenAt::Menu), Stop::PutAllBack);
    keys(&mut p, &["Enter"]);
    assert_eq!(p.focus, Stop::Cancel);
    assert!(p.question.is_some());
    assert_eq!(theme(&p), "dark");
    // Put back; the keyboard is where the question was asked.
    let mut p = at(page(changed(), OpenAt::Menu), Stop::PutAllBack);
    keys(&mut p, &["Enter", "Tab", "Enter"]);
    assert_eq!(p.focus, Stop::PutAllBack);
    assert_eq!(theme(&p), "system");
    assert!(said(&p, words::RESET_DONE));
    // "Undo" is the next stop, and gives back what was there.
    keys(&mut p, &["Tab", "Enter"]);
    assert_eq!(p.focus, Stop::PutAllBack);
    assert_eq!(theme(&p), "dark");
    assert!(said(&p, words::RESET_UNDONE));
    assert!(p.undo.is_none());
}

#[test]
fn rows_13_and_14_deleting_at_close_turned_on_by_hand_asks_first() {
    let start = || {
        at(
            page(fresh(), OpenAt::ChangeMode),
            Stop::Thing("site_data.clear_on_close"),
        )
    };
    let mut p = start();
    keys(&mut p, &["Space", "Down", "Enter"]);
    assert_eq!(p.focus, Stop::Cancel);
    assert!(p.question.is_some());
    assert_eq!(p.mode(), Mode::UserFriendly);
    assert_eq!(p.value("site_data.clear_on_close"), "off");
    assert_eq!(
        p.question.as_ref().map(|q| q.heading.as_str()),
        Some(words::Q_CLOSE_HEADING)
    );
    let mut p = start();
    keys(&mut p, &["Space", "Down", "Enter", "Tab", "Enter"]);
    assert_eq!(p.focus, Stop::Thing("site_data.clear_on_close"));
    assert_eq!(p.on.as_deref(), Some("on"));
    assert_eq!(p.value("site_data.clear_on_close"), "on");
    assert_eq!(p.mode(), Mode::UserFriendly);
    // The setting then carries the mark "Changed by you".
    assert!(p.is_changed(thing("site_data.clear_on_close")));
}

#[test]
fn row_15_a_fixed_switch_takes_the_keyboard_does_not_change_and_says_why() {
    let context = Context::model();
    let mut profile = fresh();
    apply(
        &mut profile,
        &read_file(Some(r#"{"blocking.update_lists": "off"}"#), false),
    );
    let mut p = Page::open(
        context,
        Keymap::model(),
        profile,
        Facts::default(),
        OpenAt::OpenSettings,
    );
    assert_eq!(p.focus, Stop::Thing("blocking.enabled"));
    keys(&mut p, &["Tab", "Tab", "Space"]);
    assert_eq!(p.focus, Stop::Thing("blocking.update_lists"));
    assert_eq!(p.value("blocking.update_lists"), "off");
    assert!(said(&p, words::FIXED_LINE));
}

#[test]
fn rows_16_and_17_escape_and_enter_on_cancel_put_nothing_back_and_leave_nothing_to_undo() {
    let changed =
        || fresh().with_own(&[("appearance.theme", "dark"), ("search.suggestions", "on")]);
    for presses in [["Enter", "Escape"], ["Enter", "Enter"]] {
        let mut p = at(page(changed(), OpenAt::Menu), Stop::PutAllBack);
        keys(&mut p, &presses);
        assert_eq!(p.focus, Stop::PutAllBack);
        assert_eq!(theme(&p), "dark");
        assert!(p.undo.is_none());
    }
}

#[test]
fn row_18_a_change_after_putting_back_takes_undo_away() {
    let changed = fresh().with_own(&[("appearance.theme", "dark"), ("search.suggestions", "on")]);
    let mut p = at(page(changed, OpenAt::Menu), Stop::PutAllBack);
    // The middle button's switch is two stops before "Put all settings back", which ends
    // General: the proxy's choice stands between them.
    keys(
        &mut p,
        &[
            "Enter",
            "Tab",
            "Enter",
            "Shift+Tab",
            "Shift+Tab",
            "Space",
            "Tab",
            "Tab",
            "Tab",
        ],
    );
    assert_eq!(p.focus, Stop::PutAllBack);
    assert_eq!(theme(&p), "system");
    assert!(p.undo.is_none());
    // The switch starts on for Windows and off elsewhere, and was turned once.
    let turned = if cfg!(windows) { "off" } else { "on" };
    assert_eq!(p.value("scrolling.middle_button"), turned);
}

#[test]
fn the_tab_order_of_general_is_that_of_section_10_2() {
    let p = page(fresh(), OpenAt::Menu);
    assert_eq!(
        p.stops(),
        [
            Stop::Search,
            Stop::Filter,
            Stop::Categories,
            Stop::Thing("startup.open"),
            Stop::Thing("default browser"),
            Stop::Thing("downloads.folder"),
            Stop::Thing("downloads.ask"),
            Stop::Thing("new_tab.blocked_count"),
            Stop::Thing("new_tab.sites"),
            Stop::Thing("new_tab.sites_often"),
            Stop::Thing("new_tab.search"),
            Stop::Thing("new_tab.cards"),
            Stop::Thing("new_tab.background"),
            Stop::Thing("pages.separate_processes"),
            Stop::Thing("scrolling.middle_button"),
            Stop::Thing("network.proxy"),
            Stop::PutAllBack,
        ]
    );
}

#[test]
fn a_question_holds_the_keyboard_and_tab_goes_round_inside_it() {
    let mut p = at(
        page(
            fresh().with_own(&[("accessibility.zoom", "150")]),
            OpenAt::Menu,
        ),
        Stop::PutAllBack,
    );
    keys(&mut p, &["Enter"]);
    // The question has a box (rule ER6): the box, "Cancel" where focus starts, the answer.
    assert_eq!(p.stops(), [Stop::Box, Stop::Cancel, Stop::Yes]);
    assert_eq!(p.focus, Stop::Cancel);
    keys(&mut p, &["Tab", "Tab"]);
    assert_eq!(p.focus, Stop::Box);
    keys(&mut p, &["Space"]);
    assert!(p.question.as_ref().is_some_and(|q| q.ticked));
    keys(&mut p, &["Tab", "Tab", "Enter"]);
    assert_eq!(p.focus, Stop::PutAllBack);
    assert_eq!(p.value("accessibility.zoom"), "100");
    assert!(said(&p, words::RESET_DONE));
}

#[test]
fn a_setting_that_differs_carries_the_mark_and_a_put_back_button_that_follows_it() {
    let mut p = page(
        fresh().with_own(&[("appearance.theme", "dark")]),
        OpenAt::Menu,
    );
    p.show_category(Cat::Appearance);
    assert!(p.stops().windows(2).any(|pair| pair ==
        [
            Stop::Thing("appearance.theme"),
            Stop::PutBack("appearance.theme")
        ]));
    p.click(Stop::PutBack("appearance.theme"));
    assert_eq!(theme(&p), "system");
    assert_eq!(p.focus, Stop::Thing("appearance.theme"));
    assert!(!p.stops().contains(&Stop::PutBack("appearance.theme")));
}

#[test]
fn a_downloads_folder_written_by_hand_is_put_back_by_its_button() {
    let mut p = page(
        fresh().with_own(&[("downloads.folder", "kept elsewhere")]),
        OpenAt::Menu,
    );
    p.click(Stop::PutBack("downloads.folder"));
    assert!(!p.profile.own.contains_key("downloads.folder"));
    assert_eq!(p.focus, Stop::Thing("downloads.folder"));
    assert!(!p.stops().contains(&Stop::PutBack("downloads.folder")));
}

#[test]
fn a_fixed_setting_has_neither_the_mark_nor_put_back_and_stays_a_stop() {
    let mut profile = fresh().with_own(&[("blocking.update_lists", "on")]);
    apply(
        &mut profile,
        &read_file(Some(r#"{"blocking.update_lists": "off"}"#), false),
    );
    let p = page(profile, OpenAt::OpenSettings);
    assert!(p.stops().contains(&Stop::Thing("blocking.update_lists")));
    assert!(!p.stops().contains(&Stop::PutBack("blocking.update_lists")));
    assert!(
        p.lines_of(thing("blocking.update_lists"))
            .contains(&words::FIXED_LINE.to_owned())
    );
}

#[test]
fn searching_finds_a_setting_by_a_word_of_its_description_and_the_page_says_how_many() {
    let mut p = page(fresh(), OpenAt::Menu);
    p.type_search("ip");
    assert_eq!(
        p.said.first().map(String::as_str),
        Some("5 settings match \"ip\".")
    );
    assert_eq!(p.shown().len(), 5);
    p.type_search("language");
    assert_eq!(
        p.said,
        [
            "No setting matches \"language\".",
            "This browser is in English only for now, so it has no language setting."
        ]
    );
}

#[test]
fn the_button_that_shows_what_can_send_something_shows_twenty_two() {
    let mut p = page(fresh(), OpenAt::Menu);
    p.set_focus(Stop::Filter);
    keys(&mut p, &["Enter"]);
    assert_eq!(p.shown().len(), 22);
    keys(&mut p, &["Enter"]);
    assert_ne!(p.shown().len(), 22);
}

#[test]
fn the_keyboard_stays_in_a_list_that_the_window_made_shorter() {
    let mut profile = fresh();
    profile.lists.off_sites = vec!["a.example".into(), "b.example".into()];
    let mut p = at(
        page(profile, OpenAt::OpenSettings),
        Stop::Thing("blocking.off_for_sites"),
    );
    // "Remove", "Remove", "Remove all": the keyboard is on the last.
    keys(&mut p, &["Down", "Down"]);
    let mut lists = p.profile.lists.clone();
    lists.off_sites.pop();
    assert!(p.take_window_lists(&lists));
    assert_eq!(p.inside, p.buttons_of("blocking.off_for_sites").len() - 1);
    // The same lists again change nothing.
    assert!(!p.take_window_lists(&lists));
}

#[test]
fn a_list_removes_a_row_at_once_and_asks_before_it_removes_all() {
    let mut profile = fresh();
    profile.lists.off_sites = vec!["example.net".into(), "example.org".into()];
    let mut p = at(
        page(profile, OpenAt::OpenSettings),
        Stop::Thing("blocking.off_for_sites"),
    );
    // Remove, row 1: nothing asked.
    keys(&mut p, &["Enter"]);
    assert_eq!(p.profile.lists.off_sites, ["example.org"]);
    assert!(p.question.is_none());
    let mut profile = fresh();
    profile.lists.off_sites = vec!["a.example".into(), "b.example".into()];
    let mut p = at(
        page(profile, OpenAt::OpenSettings),
        Stop::Thing("blocking.off_for_sites"),
    );
    // The buttons are "Remove", "Remove", "Remove all": Down twice, then Enter.
    keys(&mut p, &["Down", "Down", "Enter"]);
    assert_eq!(p.focus, Stop::Cancel);
    assert_eq!(
        p.question
            .as_ref()
            .map(|q| q.heading.clone())
            .unwrap_or_default(),
        "Remove all 2 sites from \"Sites where blocking is off\"?"
    );
    keys(&mut p, &["Tab", "Enter"]);
    assert!(p.profile.lists.off_sites.is_empty());
    assert_eq!(p.focus, Stop::Thing("blocking.off_for_sites"));
}

#[test]
fn a_site_is_added_by_its_name_or_its_address() {
    assert_eq!(site_name("example.org").as_deref(), Some("example.org"));
    assert_eq!(
        site_name("https://www.example.org/a?b").as_deref(),
        Some("example.org")
    );
    assert_eq!(
        site_name(" news.example.org "),
        Some("example.org".to_owned())
    );
    for bad in ["", "nonsense", "two words", "http://"] {
        assert_eq!(site_name(bad), None, "{bad:?}");
    }
    let mut p = at(
        page(fresh(), OpenAt::ChangeMode),
        Stop::Thing("site_data.keep_for_sites"),
    );
    keys(&mut p, &["Enter"]);
    assert!(p.adding.is_some());
    p.type_site("not a site");
    p.add_site();
    assert_eq!(
        p.adding.as_ref().and_then(|f| f.bad.clone()).as_deref(),
        Some("\"not a site\" is not the name of a site.")
    );
    p.type_site("https://shop.example.net/cart");
    p.add_site();
    assert_eq!(p.profile.lists.keep, ["example.net"]);
    assert!(p.adding.is_none());
}

#[test]
fn a_key_is_changed_by_pressing_it_and_no_other_key_does_anything_meanwhile() {
    let mut p = at(page(fresh(), OpenAt::Menu), Stop::Thing("keys.changed"));
    p.cat = Cat::Keyboard;
    // The first command has "Change" and "Remove" for its key, then "Add a key".
    keys(&mut p, &["Enter"]);
    assert!(p.is_waiting_for_keys());
    keys(&mut p, &["Tab", "Down", "Enter"]);
    assert!(p.is_waiting_for_keys());
    p.capture_keys("Ctrl+B");
    assert!(!p.is_waiting_for_keys());
    assert_eq!(p.keymap.keys_of(&p.profile, "navigation.back"), ["Ctrl+B"]);
    assert_eq!(p.profile.keys.len(), 1);
    // Escape leaves a row that waits.
    keys(&mut p, &["Enter"]);
    assert!(p.is_waiting_for_keys());
    keys(&mut p, &["Escape"]);
    assert!(!p.is_waiting_for_keys());
}

#[test]
fn keys_that_belong_to_another_command_are_taken_only_when_asked() {
    let mut p = at(page(fresh(), OpenAt::Menu), Stop::Thing("keys.changed"));
    p.cat = Cat::Keyboard;
    let new_tab = p
        .keymap
        .commands
        .iter()
        .position(|c| c.name == "tab.new")
        .unwrap();
    p.click_list_button("keys.changed", ListButton::KeyAdd(new_tab));
    p.capture_keys("Ctrl+L");
    assert!(p.is_waiting_for_keys());
    assert_eq!(
        p.waiting.as_ref().and_then(|w| w.line.clone()).as_deref(),
        Some("Ctrl+L is used by \"Go to the address\".")
    );
    assert_eq!(p.profile.keys.len(), 0);
    p.click_list_button("keys.changed", ListButton::KeyUse(new_tab));
    assert!(!p.is_waiting_for_keys());
    assert_eq!(
        p.keymap.keys_of(&p.profile, "tab.new"),
        ["Ctrl+T", "Ctrl+L"]
    );
    assert_eq!(p.keymap.keys_of(&p.profile, "address.focus"), ["Alt+D"]);
}

#[test]
fn the_two_new_settings_are_shown_once_with_both_switches_off_and_done_ends_the_view() {
    let context = Context::model();
    let profile = Profile::new(&context).older();
    let mut p = Page::open_two_new_settings(context, Keymap::model(), profile, Facts::default());
    assert_eq!(
        p.stops(),
        [
            Stop::Thing("updates.automatic"),
            Stop::Thing("blocking.update_lists"),
            Stop::Done
        ]
    );
    assert_eq!(p.value("updates.automatic"), "off");
    assert_eq!(p.value("blocking.update_lists"), "off");
    keys(&mut p, &["Tab", "Tab", "Enter"]);
    assert!(!p.new_view);
    assert_eq!(p.cat, Cat::General);
    assert!(p.profile.made.asked);
}

#[test]
fn settings_opened_by_the_site_button_land_on_the_place_of_rule_el7() {
    let p = page(fresh(), OpenAt::ChangeMode);
    assert_eq!(
        (p.cat, p.focus),
        (Cat::Privacy, Stop::Thing("protection.mode"))
    );
    let p = page(fresh(), OpenAt::OpenSettings);
    assert_eq!(
        (p.cat, p.focus),
        (Cat::Privacy, Stop::Thing("blocking.enabled"))
    );
    let p = page(fresh(), OpenAt::Menu);
    assert_eq!((p.cat, p.focus), (Cat::General, Stop::Search));
}

#[test]
fn a_build_that_does_not_show_a_thing_has_no_stop_for_it() {
    let mut context = Context::model();
    context.build = crate::settings::tree::Build::only(&["appearance.theme", "startup.open"]);
    let p = Page::open(
        context,
        Keymap::model(),
        fresh(),
        Facts::default(),
        OpenAt::Menu,
    );
    assert_eq!(
        p.stops(),
        [
            Stop::Search,
            Stop::Filter,
            Stop::Categories,
            Stop::Thing("startup.open"),
            Stop::PutAllBack
        ]
    );
    // And it is not found.
    let mut p = p;
    p.type_search("zoom");
    assert!(p.shown().is_empty());
}

/// `main-window.md`, section 7, "Words": the closed list is drawn with the design's shorter
/// words, and the full phrase is what a screen reader is told and what the open list offers.
#[test]
fn a_closed_list_is_drawn_shorter_and_told_in_full() {
    let mut p = page(fresh().in_mode(Mode::PrivacyFirst), OpenAt::Menu);
    p.show_category(Cat::Privacy);
    let items = crate::settings::describe::describe(&p);
    let list = items
        .iter()
        .find(|item| item.name == "Pages without encryption")
        .unwrap();
    assert_eq!(list.label, "Ask first");
    assert_eq!(
        list.value,
        "Tried with encryption first; opened without it only after you agree"
    );
}

#[test]
fn the_filter_button_is_described_by_its_long_sentence() {
    let p = page(fresh(), OpenAt::Menu);
    let items = crate::settings::describe::describe(&p);
    let filter = items
        .iter()
        .find(|item| item.stop == Some(Stop::Filter))
        .unwrap();
    assert_eq!(filter.name, "Only settings that can send something");
    assert_eq!(
        filter.description,
        ["Show the settings that can send something from this computer"]
    );
}

#[test]
fn put_all_settings_back_ends_general_and_nothing_else() {
    let general = || page(fresh(), OpenAt::Menu);
    assert!(general().stops().contains(&Stop::PutAllBack));
    assert!(
        !page(fresh(), OpenAt::ChangeMode)
            .stops()
            .contains(&Stop::PutAllBack)
    );
    let mut searching = general();
    searching.text = "zoom".to_owned();
    assert!(!searching.puts_all_back_here());
    let mut filtered = general();
    filtered.leaves = true;
    assert!(!filtered.puts_all_back_here());
}

/// The Appearance page, with the keyboard on the palettes.
fn on_the_palettes() -> Page {
    let mut p = page(fresh(), OpenAt::Menu);
    p.show_category(Cat::Appearance);
    p.focus_stop(Stop::Thing("appearance.palette"));
    p
}

fn said_on_the_page(p: &Page, line: &str) -> bool {
    crate::settings::describe::describe(p)
        .iter()
        .any(|item| item.name == line)
}

#[test]
fn an_arrow_moves_among_the_palettes_and_space_chooses() {
    let mut p = on_the_palettes();
    p.press(Key::Up);
    assert_eq!(
        p.value("appearance.palette"),
        "fjord",
        "looking changes nothing"
    );
    assert_eq!(p.on.as_deref(), Some("kaamos"), "round the end");
    p.press(Key::Down);
    p.press(Key::Down);
    p.press(Key::AltDown);
    assert!(!p.open, "there is no list to open");
    p.press(Key::Space);
    assert_eq!(p.value("appearance.palette"), "birch");
    assert_eq!(p.on.as_deref(), Some("birch"));
}

#[test]
fn light_or_dark_is_greyed_while_kaamos_is_chosen_and_the_page_says_why() {
    let mut p = on_the_palettes();
    p.choose("appearance.theme", "light");
    assert!(!p.is_greyed("appearance.theme"));
    assert!(!said_on_the_page(&p, words::THEME_KAAMOS));
    p.choose("appearance.palette", "kaamos");
    assert!(said_on_the_page(&p, words::THEME_KAAMOS));
    let greyed: Vec<bool> = crate::settings::describe::describe(&p)
        .iter()
        .filter(|item| item.name == words::THEME_NAME)
        .map(|item| item.disabled)
        .collect();
    assert_eq!(greyed, [true]);
    // Neither a click, nor a key, nor a choice from outside does anything.
    p.click(Stop::Thing("appearance.theme"));
    assert!(!p.open);
    p.press(Key::AltDown);
    assert!(!p.open);
    p.press(Key::Enter);
    assert!(!p.open);
    p.choose("appearance.theme", "dark");
    assert_eq!(p.value("appearance.theme"), "light", "the choice is kept");
    p.choose("appearance.palette", "fjord");
    p.click(Stop::Thing("appearance.theme"));
    assert!(p.open);
}

#[test]
fn a_contrast_theme_is_said_on_the_appearance_page() {
    let mut p = on_the_palettes();
    assert!(!said_on_the_page(&p, words::CONTRAST_THEME));
    p.facts.contrast_theme = true;
    assert!(said_on_the_page(&p, words::CONTRAST_THEME));
}

/// Rule DF10 of the data folder: the folder is stated with a button that asks the window to
/// open it, and where nothing is kept there is a sentence and no button.
#[test]
fn the_folder_is_stated_with_its_button_only_where_something_is_kept() {
    let button = |p: &Page| {
        crate::settings::describe::describe(p)
            .iter()
            .any(|item| item.name == crate::strings::settings::DATA_OPEN)
    };
    let stated = |p: &Page, words: &str| {
        crate::settings::describe::describe(p)
            .iter()
            .any(|item| item.name.ends_with(words))
    };
    for folder in [None, Some("/somewhere/web-browser".to_owned())] {
        let mut p = page(fresh(), OpenAt::Menu);
        p.facts.data_folder = folder.clone();
        p.show_category(Cat::Privacy);
        assert_eq!(button(&p), folder.is_some());
        assert!(stated(
            &p,
            folder
                .as_deref()
                .unwrap_or(crate::strings::settings::DATA_NOWHERE)
        ));
        p.click(Stop::Thing("data.folder"));
        let pressed = p.take_pressed();
        assert_eq!(pressed.contains(&"data.folder"), folder.is_some());
    }
}

const LESS_MOTION: &str = "accessibility.motion_pages";

#[test]
fn asking_websites_for_less_motion_is_off_until_the_person_turns_it_on() {
    let mut p = page(fresh(), OpenAt::Menu);
    let asks = |p: &Page| crate::settings::window::asks_less_motion(&p.profile, &p.context);
    assert!(!asks(&p));
    // The system asking for less motion does not turn it on.
    p.facts.system_less_motion = true;
    assert!(!asks(&p));
    p.choose(LESS_MOTION, "on");
    assert!(asks(&p));
    p.choose(LESS_MOTION, "off");
    assert!(!asks(&p));
}

#[test]
fn the_setting_says_that_the_system_asks_for_less_motion_while_it_is_off() {
    let mut p = page(fresh(), OpenAt::Menu);
    p.show_category(Cat::Accessibility);
    assert!(!said_on_the_page(&p, words::MOTION_SYSTEM));
    p.facts.system_less_motion = true;
    assert!(said_on_the_page(&p, words::MOTION_SYSTEM));
    p.choose(LESS_MOTION, "on");
    assert!(!said_on_the_page(&p, words::MOTION_SYSTEM));
    // Nowhere else.
    p.choose(LESS_MOTION, "off");
    for cat in Cat::ALL {
        p.show_category(cat);
        assert_eq!(
            said_on_the_page(&p, words::MOTION_SYSTEM),
            cat == Cat::Accessibility,
            "{cat:?}"
        );
    }
}

#[test]
fn motion_and_animation_find_the_setting_and_it_is_among_those_that_can_send_something() {
    for text in ["motion", "animation"] {
        let mut p = page(fresh(), OpenAt::Menu);
        p.type_search(text);
        assert!(said_on_the_page(&p, words::MOTION_PAGES_NAME), "{text}");
    }
    let mut p = page(fresh(), OpenAt::Menu);
    p.set_focus(Stop::Filter);
    keys(&mut p, &["Enter"]);
    assert!(said_on_the_page(&p, words::MOTION_PAGES_NAME));
}

/// There are no private windows yet. A page opened from one changes the one profile that every
/// window reads (rule EL8).
#[test]
fn a_private_window_has_the_same_setting() {
    let context = Context::model();
    let facts = Facts {
        private: true,
        ..Facts::default()
    };
    let profile = fresh().with_own(&[(LESS_MOTION, "on")]);
    let mut p = Page::open(context, Keymap::model(), profile, facts, OpenAt::Menu);
    assert_eq!(p.value(LESS_MOTION), "on");
    p.choose(LESS_MOTION, "off");
    assert!(!crate::settings::window::asks_less_motion(
        &p.profile, &p.context
    ));
}

#[test]
fn a_server_typed_with_its_port_fills_both_fields() {
    let profile = fresh().with_own(&[
        (proxy::CHOICE, proxy::MANUAL),
        (proxy::SERVER, "http://old.example:80"),
    ]);
    let mut p = page(profile, OpenAt::Proxy);
    p.focus = Stop::Field(ServerField::Host);
    p.type_server("proxy.example:3128");
    p.take_draft();
    assert_eq!(p.server_text(ServerField::Host), "proxy.example");
    assert_eq!(p.server_text(ServerField::Port), "3128");
    // A server typed alone leaves the port as it is.
    p.type_server("other.example");
    p.take_draft();
    assert_eq!(p.server_text(ServerField::Host), "other.example");
    assert_eq!(p.server_text(ServerField::Port), "3128");
}

#[test]
fn with_one_kind_of_address_served_the_system_s_proxy_says_which() {
    for (only, other) in [("http:", "https:"), ("https:", "http:")] {
        let mut context = Context::model();
        context.system.named = Some(proxy::Named {
            servers: vec!["proxy.example:3128".to_owned()],
            unusable: true,
            star: false,
            only: Some(only),
        });
        let profile = fresh().with_own(&[(proxy::CHOICE, proxy::SYSTEM)]);
        let p = Page::open(
            context,
            Keymap::model(),
            profile,
            Facts::default(),
            OpenAt::Proxy,
        );
        let lines = p.lines_of(thing(proxy::CHOICE));
        let says = format!(
            "Your system's proxy proxy.example:3128 can be used only for {only} addresses. \
             Nothing is sent to {other} addresses, so those pages will not load."
        );
        assert!(lines.contains(&says), "{lines:?}");
        assert!(!lines.iter().any(|line| line == words::SYSTEM_UNREADABLE));
    }
}

/// The two states in which the value of the proxy in force is not one of the list: a settings
/// file that could not be read, and on Windows a stored "the system's" with no variable.
fn proxy_not_in_the_list() -> [Page; 2] {
    let unreadable = fresh().with_own(&[(proxy::CHOICE, proxy::UNCHOSEN)]);
    let mut context = Context::model();
    context.system.windows = true;
    context.system.named = None;
    let system = fresh().with_own(&[(proxy::CHOICE, proxy::SYSTEM)]);
    [
        page(unreadable, OpenAt::Proxy),
        Page::open(
            context,
            Keymap::model(),
            system,
            Facts::default(),
            OpenAt::Proxy,
        ),
    ]
}

#[test]
fn a_proxy_that_is_not_in_the_list_is_not_chosen_by_opening_and_closing_the_list() {
    for by_click in [false, true] {
        for mut p in proxy_not_in_the_list() {
            let before = p.profile.clone();
            for open in [true, false] {
                if by_click {
                    p.click(Stop::Thing(proxy::CHOICE));
                } else {
                    keys(&mut p, &["Enter"]);
                }
                assert_eq!(p.open, open, "by click: {by_click}");
            }
            assert_eq!(p.profile, before, "by click: {by_click}");
        }
    }
}

#[test]
fn from_a_proxy_that_is_not_in_the_list_down_goes_to_the_first_value_and_up_to_the_last() {
    for (arrow, value) in [("Down", proxy::NONE), ("Up", proxy::MANUAL)] {
        for mut p in proxy_not_in_the_list() {
            keys(&mut p, &["Enter", arrow]);
            assert_eq!(p.on.as_deref(), Some(value), "{arrow}");
            let before = p.value(proxy::CHOICE);
            keys(&mut p, &["Enter"]);
            // "No proxy" asks first; "Tab" goes from "Cancel" to the answer.
            if value == proxy::NONE {
                assert!(p.question.is_some());
                assert_eq!(p.value(proxy::CHOICE), before);
                keys(&mut p, &["Tab", "Enter"]);
            }
            assert_eq!(p.value(proxy::CHOICE), value, "{arrow}");
        }
    }
}

#[test]
fn the_mode_cards_promise_nothing_of_embedded_sites() {
    let mut p = page(fresh(), OpenAt::Menu);
    p.show_category(Cat::Privacy);
    let items = crate::settings::describe::describe(&p);
    for mode in Mode::ALL {
        let card = items.iter().find(|item| item.name == mode.name()).unwrap();
        let says = card.description.join(" ");
        assert!(!says.contains("inside another site"), "{says}");
    }
}

#[test]
fn an_exception_for_embedded_sites_is_listed_and_can_be_removed() {
    let mut p = page(fresh(), OpenAt::Menu);
    let mut lists = p.profile.lists.clone();
    lists.excepted = vec!["a.example".to_owned(), "b.example".to_owned()];
    assert!(p.take_window_lists(&lists));
    let id = "cookies.third_party_sites";
    assert_eq!(p.rows_of(id), ["a.example", "b.example"]);
    p.set_focus(Stop::Thing(id));
    keys(&mut p, &["Enter"]);
    assert_eq!(p.profile.lists.excepted, ["b.example"]);
}

#[test]
fn a_site_that_may_open_tabs_is_listed_and_can_be_removed() {
    let mut p = page(fresh(), OpenAt::Menu);
    let mut lists = p.profile.lists.clone();
    lists.popups = vec!["a.example".to_owned(), "b.example".to_owned()];
    assert!(p.take_window_lists(&lists));
    let id = "windows.popup_sites";
    assert_eq!(p.rows_of(id), ["a.example", "b.example"]);
    p.show_category(Cat::Privacy);
    let items = crate::settings::describe::describe(&p);
    assert!(items.iter().any(|item| item.name == "Remove a.example"));
    // A site name that is searched for finds the list (rule EF3).
    p.type_search("b.example");
    let items = crate::settings::describe::describe(&p);
    assert!(items.iter().any(|item| item.name == "Remove b.example"));
    p.type_search("");
    p.show_category(Cat::Privacy);
    p.set_focus(Stop::Thing(id));
    keys(&mut p, &["Enter"]);
    assert_eq!(p.profile.lists.popups, ["b.example"]);
    // "Remove all" asks first, and then empties the list.
    keys(&mut p, &["Down", "Enter"]);
    p.click(Stop::Yes);
    assert!(p.profile.lists.popups.is_empty());
    let items = crate::settings::describe::describe(&p);
    assert!(
        items
            .iter()
            .any(|item| item.name == "No site may open tabs without a click.")
    );
}
