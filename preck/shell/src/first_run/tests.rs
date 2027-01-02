// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The runs of section 10.3 and the order of section 10.2 of `docs/design/first-run.md`, what is
//! written, and what a screen reader is given.

use Key::{Enter, Escape, Next, ShiftTab, Space, Tab};

use super::*;
use crate::cli::PrivateCheck;

/// Feeds the keys to a screen just opened, until it ends.
fn run(keys: &[Key]) -> (Screen, Outcome) {
    let mut screen = Screen::default();
    for (at, key) in keys.iter().enumerate() {
        let outcome = screen.key(*key);
        if outcome != Outcome::Stay {
            assert_eq!(at, keys.len() - 1, "it ended early");
            return (screen, outcome);
        }
    }
    (screen, Outcome::Stay)
}

#[test]
fn neither_enter_nor_escape_does_anything_as_the_screen_opens() {
    for key in [Enter, Space, Escape] {
        assert_eq!(run(&[key]), (Screen::default(), Outcome::Stay), "{key:?}");
    }
}

#[test]
fn the_runs_from_the_keyboard_end_as_the_table_says() {
    let accept = [Tab, Tab, Tab, Tab, Enter];
    let with = |more: &[Key]| [&accept[..], more].concat();
    // Rows 3, 5 and 6: quit.
    assert_eq!(run(&[Tab, Tab, Tab, Enter]).1, Outcome::Quit);
    assert_eq!(
        run(&[Tab, Tab, Enter, Tab, Escape, Tab, Enter]).1,
        Outcome::Quit
    );
    assert_eq!(run(&with(&[Tab, Tab, Tab, Enter])).1, Outcome::Quit);
    // Row 8: nothing chosen.
    let (screen, outcome) = run(&with(&[ShiftTab, Enter]));
    assert_eq!(outcome, Outcome::Stay);
    assert_eq!(screen.line.as_deref(), Some(words::NO_CHOICE));
    assert_eq!(screen.focus, Stop::Modes);
    // Rows 9, 10 and 11.
    assert_eq!(
        run(&with(&[Tab, Space, Tab, Tab, Tab, Tab, Enter])).1,
        Outcome::Finish(Some(Mode::UserFriendly))
    );
    assert_eq!(
        run(&with(&[Tab, Next, ShiftTab, Enter])).1,
        Outcome::Finish(Some(Mode::PrivacyFirst))
    );
    let again = with(&[Tab, Next, Tab, Tab, Tab, Enter]);
    assert_eq!(run(&again).0.view, View::Terms1);
    assert_eq!(
        run(&[&again[..], &accept, &[ShiftTab, Enter]].concat()).1,
        Outcome::Finish(Some(Mode::PrivacyFirst)),
        "Back keeps the choice"
    );
}

#[test]
fn a_view_opened_from_a_step_gives_the_keyboard_back_where_it_was() {
    let mut screen = Screen::default();
    for (stop, view) in [
        (Stop::ShowPrivacy, View::FullPrivacy),
        (Stop::ShowTerms, View::FullTerms),
    ] {
        screen.press(stop);
        assert_eq!((screen.view, screen.focus), (view, Stop::Heading));
        screen.key(Escape);
        assert_eq!((screen.view, screen.focus), (View::Terms1, stop));
    }
    screen.press(Stop::Accept);
    screen.press(Stop::Compare);
    screen.press(Stop::Back);
    assert_eq!(
        (screen.view, screen.focus),
        (View::Protection, Stop::Compare)
    );
}

#[test]
fn up_and_down_scroll_a_text_and_the_comparison_and_move_between_the_modes_on_a_step() {
    let mut screen = Screen::default();
    for view in [View::FullPrivacy, View::FullTerms, View::Comparison] {
        screen.view = view;
        assert_eq!(screen.arrow(true), Arrow::Scroll(1), "{view:?}");
        assert_eq!(screen.arrow(false), Arrow::Scroll(-1), "{view:?}");
    }
    for view in [View::Terms1, View::Protection] {
        screen.view = view;
        assert_eq!(screen.arrow(true), Arrow::Key(Next), "{view:?}");
        assert_eq!(screen.arrow(false), Arrow::Key(Key::Previous), "{view:?}");
    }
}

#[test]
fn a_control_of_another_view_cannot_be_pressed() {
    let mut screen = Screen::default();
    assert_eq!(screen.press(Stop::Start), Outcome::Stay);
    screen.press_mode(Mode::PrivacyFirst);
    assert_eq!(screen, Screen::default());
}

#[test]
fn a_finished_screen_writes_the_mode_and_the_record_and_nothing_before() {
    let directory = tempfile::tempdir().expect("a folder");
    let folder = directory.path().join("profile");
    assert!(!is_finished(&folder));
    assert!(!folder.exists(), "looking writes nothing");
    let context = settings_window::context();
    for mode in Mode::ALL {
        finish(&folder, Some(mode), None, &context, "2026-12-10").expect("written");
        assert!(is_finished(&folder));
        assert_eq!(Store::new(&folder).open(&context).profile.mode, mode);
        let record = std::fs::read_to_string(folder.join(RECORD_FILE)).expect("there");
        let record: Value = serde_json::from_str(&record).expect("JSON");
        assert_eq!(record["mode"], mode.id());
        assert_eq!(record["entries"][0]["terms"], legal::TERMS_ID);
        assert_eq!(record["entries"][0]["privacy"], legal::PRIVACY_ID);
        assert_eq!(record["entries"][0]["date"], "2026-12-10");
    }
}

#[test]
fn a_record_without_an_entry_and_a_broken_one_are_none() {
    let directory = tempfile::tempdir().expect("a folder");
    for text in ["", "{", "{\"entries\": []}", "[1]"] {
        std::fs::write(directory.path().join(RECORD_FILE), text).expect("written");
        assert!(!is_finished(directory.path()), "{text:?}");
    }
    // The record that the checks of the window put into their profiles.
    std::fs::write(
        directory.path().join(RECORD_FILE),
        include_str!("../../tests/data/first-run.json"),
    )
    .expect("written");
    assert!(is_finished(directory.path()));
}

#[test]
fn the_exit_code_says_the_mode_and_only_a_finished_screen_has_one() {
    for mode in Mode::ALL {
        assert_eq!(mode_of_exit(i32::from(exit_code(mode))), Some(mode));
    }
    for code in [0, 1, 2, 101] {
        assert_eq!(mode_of_exit(code), None);
    }
}

#[test]
fn a_sentence_on_pages_without_encryption_is_said_only_where_it_is_true() {
    assert!(!https_only_is_built(), "say the sentences once it is built");
    for mode in Mode::ALL {
        assert!(!description(mode, false).contains("encryption"));
        assert!(description(mode, true).contains("encryption"));
    }
    assert_eq!(comparison(false).len() + 1, comparison(true).len());
}

fn named(update: &TreeUpdate, role: Role) -> Vec<(String, Option<Toggled>)> {
    update
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == role)
        .map(|(_, node)| (node.label().unwrap_or_default().to_owned(), node.toggled()))
        .collect()
}

#[test]
fn a_screen_reader_is_given_each_control_by_name_and_where_the_keyboard_is() {
    let mut screen = Screen::default();
    let update = tree(&screen, false);
    let names: Vec<String> = named(&update, Role::Button)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names,
        [
            words::SHOW_PRIVACY_NAME,
            words::SHOW_TERMS_NAME,
            words::QUIT,
            words::ACCEPT
        ]
    );
    assert_eq!(update.focus, HEADING);
    screen.press(Stop::Accept);
    let update = tree(&screen, false);
    assert_eq!(
        named(&update, Role::RadioButton),
        [
            ("User-friendly".to_owned(), Some(Toggled::False)),
            ("Privacy first".to_owned(), Some(Toggled::False))
        ],
        "neither is chosen in advance"
    );
    assert!(named(&update, Role::Alert).is_empty());
    screen.press(Stop::Start);
    let update = tree(&screen, false);
    assert_eq!(named(&update, Role::Alert).len(), 1);
    assert_eq!(update.focus, MODE[0]);
    assert_eq!(
        target_of(&screen, MODE[1]),
        Some(Target::Mode(Mode::PrivacyFirst))
    );
    screen.press_mode(Mode::PrivacyFirst);
    assert_eq!(tree(&screen, false).focus, MODE[1]);
    // Every node that is named as a child is there, and each id once.
    for view in [
        View::Terms1,
        View::FullPrivacy,
        View::FullTerms,
        View::Protection,
        View::Comparison,
    ] {
        screen.view = view;
        screen.focus = Stop::Heading;
        let update = tree(&screen, true);
        let ids: Vec<NodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
        let mut once = ids.clone();
        once.sort_by_key(|id| id.0);
        once.dedup();
        assert_eq!(once.len(), ids.len(), "{view:?}");
        for (_, node) in &update.nodes {
            assert!(node.children().iter().all(|child| ids.contains(child)));
        }
    }
}

const ALONE: Due = Due {
    legal: false,
    search: true,
};
const ALL_THREE: Due = Due {
    legal: true,
    search: true,
};

/// The place of the default engine in the list.
fn default_engine() -> usize {
    ENGINES
        .iter()
        .position(|e| e.id == search_engines::DEFAULT)
        .expect("listed")
}

/// The list, "Details" of each engine, and the buttons.
fn with_details(buttons: &[Stop]) -> Vec<Stop> {
    let mut order = vec![Stop::Engines];
    order.extend((0..ENGINES.len()).map(Stop::Details));
    order.push(Stop::How);
    order.extend(buttons);
    order
}

#[test]
fn details_opens_one_engine_at_a_time_and_chooses_nothing() {
    let mut screen = Screen::new(ALONE);
    screen.key(Tab);
    screen.key(Tab);
    assert_eq!(screen.focus, Stop::Details(0));
    assert_eq!(screen.arrow(true), Arrow::Scroll(1), "no list here");
    screen.key(Enter);
    assert_eq!(screen.open, Some(0));
    screen.key(Tab);
    screen.key(Space);
    assert_eq!(screen.open, Some(1), "the first has closed");
    screen.key(Space);
    assert_eq!(screen.open, None);
    assert_eq!(screen.engine, default_engine());
    assert_eq!(screen.press(Stop::Details(ENGINES.len())), Outcome::Stay);
    assert_eq!(screen.open, None);
}

#[test]
fn expand_and_collapse_of_an_assistive_tool_do_what_they_say() {
    let mut screen = Screen::new(ALONE);
    for (open, now) in [
        (false, None),
        (true, Some(2)),
        (true, Some(2)),
        (false, None),
    ] {
        screen.expand(Stop::Details(2), open);
        assert_eq!(screen.open, now, "{open}");
    }
    for open in [false, true, true, false] {
        screen.expand(Stop::How, open);
        assert_eq!(screen.how, open);
    }
}

#[test]
fn the_step_of_the_search_engine_alone_goes_on_with_one_press() {
    let mut screen = Screen::new(ALONE);
    assert_eq!((screen.view, screen.focus), (View::Search, Stop::Heading));
    assert_eq!(screen.engine, default_engine());
    assert_eq!(screen.engine_id(), Some(search_engines::DEFAULT));
    assert_eq!(screen.step(), None);
    assert_eq!(screen.order(), with_details(&[Stop::Start]));
    assert_eq!(screen.press(Stop::Quit), Outcome::Stay);
    assert_eq!(screen.press(Stop::Back), Outcome::Stay);
    assert_eq!(screen.key(Escape), Outcome::Stay);
    assert_eq!(screen.press(Stop::Start), Outcome::Finish(None));
}

#[test]
fn the_arrows_choose_an_engine_while_the_list_has_the_keyboard_and_else_scroll() {
    let mut screen = Screen::new(ALONE);
    assert_eq!(screen.arrow(true), Arrow::Scroll(1));
    assert!(screen.pages());
    screen.key(Tab);
    assert_eq!(screen.focus, Stop::Engines);
    assert_eq!(screen.arrow(true), Arrow::Key(Next));
    screen.key(Next);
    assert_eq!(screen.engine, default_engine() + 1);
    screen.key(Key::Previous);
    screen.key(Space);
    assert_eq!(screen.engine, default_engine());
    // Round both ends of the list.
    screen.engine = 0;
    screen.key(Key::Previous);
    assert_eq!(screen.engine, ENGINES.len() - 1);
    screen.key(Next);
    assert_eq!(screen.engine, 0);
    screen.press_engine(ENGINES.len());
    assert_eq!(screen.engine, 0);
}

#[test]
fn the_search_engine_is_the_third_step_after_the_two() {
    let mut screen = Screen::new(ALL_THREE);
    assert_eq!(screen.step(), Some(words::STEP_1_OF_3));
    screen.press_engine(ENGINES.len() - 1);
    assert_eq!(screen.engine, default_engine(), "not on this step");
    screen.press(Stop::Accept);
    assert_eq!(screen.step(), Some(words::STEP_2_OF_3));
    assert_eq!(screen.start_words(), words::CONTINUE);
    screen.press_mode(Mode::PrivacyFirst);
    assert_eq!(screen.press(Stop::Start), Outcome::Stay);
    assert_eq!((screen.view, screen.focus), (View::Search, Stop::Heading));
    assert_eq!(screen.step(), Some(words::STEP_3_OF_3));
    assert_eq!(screen.start_words(), words::START);
    assert_eq!(
        screen.order(),
        with_details(&[Stop::Quit, Stop::Back, Stop::Start])
    );
    screen.press(Stop::Back);
    assert_eq!(screen.view, View::Protection);
    screen.press(Stop::Start);
    assert_eq!(
        screen.press(Stop::Start),
        Outcome::Finish(Some(Mode::PrivacyFirst))
    );
}

#[test]
fn the_engine_alone_is_written_without_a_record_of_any_acceptance() {
    let directory = tempfile::tempdir().expect("a folder");
    let folder = directory.path().join("profile");
    let context = settings_window::context();
    assert!(is_new_profile(&folder));
    finish(&folder, None, Some("mojeek"), &context, "2027-01-01").expect("written");
    assert!(!is_new_profile(&folder));
    assert!(!is_finished(&folder));
    assert!(!folder.join(RECORD_FILE).exists());
    let profile = Store::new(&folder).open(&context).profile;
    assert_eq!(profile.in_force(&context, "search.engine"), "mojeek");
}

#[test]
fn the_engine_is_asked_only_of_a_new_profile_at_a_start_of_a_person() {
    let directory = tempfile::tempdir().expect("a folder");
    let new = directory.path().join("new");
    let empty = directory.path().join("empty");
    std::fs::create_dir(&empty).expect("made");
    let older = directory.path().join("older");
    std::fs::create_dir(&older).expect("made");
    std::fs::write(older.join("lock"), "").expect("written");

    let person = Options {
        address: Some("https://example.org/".to_owned()),
        ..Options::default()
    };
    assert_eq!(due(&person, Some(&new), false), Some(ALONE));
    assert_eq!(due(&person, Some(&empty), false), Some(ALONE));
    assert_eq!(due(&person, Some(&older), false), None);
    assert_eq!(due(&person, None, false), None);
    assert_eq!(due(&person, Some(&new), true), None, "the engine is fixed");

    let not_asked: [fn(&mut Options); 7] = [
        |o| o.profile = Some("folder".into()),
        |o| o.no_profile = true,
        |o| o.screenshot = Some("picture.png".into()),
        |o| o.check = true,
        |o| o.welcome = true,
        |o| o.check_location = true,
        |o| o.check_private = Some(PrivateCheck::Look),
    ];
    for (at, set) in not_asked.into_iter().enumerate() {
        let mut options = person.clone();
        set(&mut options);
        assert_eq!(due(&options, Some(&new), false), None, "{at}");
    }

    // With the two steps before it, also in a named folder, but never for an older profile.
    let first_run = Options {
        first_run: true,
        profile: Some(new.clone()),
        ..Options::default()
    };
    assert_eq!(due(&first_run, Some(&new), false), Some(ALL_THREE));
    let two = Due {
        legal: true,
        search: false,
    };
    assert_eq!(due(&first_run, Some(&older), false), Some(two));
}

#[test]
fn a_screen_reader_is_given_the_engines_as_in_the_settings() {
    let mut screen = Screen::new(ALONE);
    screen.press(Stop::Details(1));
    screen.focus = Stop::Heading;
    let update = tree(&screen, false);
    let radios = named(&update, Role::RadioButton);
    assert_eq!(radios.len(), ENGINES.len());
    for (radio, engine) in radios.iter().zip(&ENGINES) {
        let chosen = if engine.id == search_engines::DEFAULT {
            Toggled::True
        } else {
            Toggled::False
        };
        assert_eq!(radio, &(engine.name.to_owned(), Some(chosen)));
    }
    let node = |name: &str, role: Role| {
        let found = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == role && node.label() == Some(name));
        &found.expect("named").1
    };
    for (at, engine) in ENGINES.iter().enumerate() {
        let mut says = format!("{} {}", engine.level_line(), engine.short);
        if at == 1 {
            says = format!("{says} {}", engine.details().join(" "));
        }
        let radio = node(engine.name, Role::RadioButton);
        assert_eq!(radio.description(), Some(says.as_str()), "{}", engine.name);
        let details = node(&format!("Details of {}", engine.name), Role::Button);
        assert_eq!(details.is_expanded(), Some(at == 1), "{}", engine.name);
    }
    // Why one is marked, in words that recommend none.
    let default = search_engines::engine(search_engines::DEFAULT).name;
    let why = format!("{default} is set unless you choose another.");
    assert!(
        update
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some(why.as_str()))
    );
    // The nine "Details", "How we decide" and the one button that goes on: none to a policy.
    let buttons = named(&update, Role::Button);
    assert_eq!(buttons.len(), ENGINES.len() + 2);
    let how = node(search_engines::HOW_HEADING, Role::Button);
    assert_eq!(how.is_expanded(), Some(false));
    let read = |update: &TreeUpdate| {
        update
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some(search_engines::HOW_LEVELS))
    };
    assert!(!read(&update), "folded up");
    screen.press(Stop::How);
    assert!(read(&tree(&screen, false)), "one press opens it");
    screen.focus = Stop::Heading;
    assert_eq!(buttons.last().expect("there").0, words::START);
    assert!(
        update
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some(search_engines::SHORT_SOURCE))
    );
    screen.key(Tab);
    let update = tree(&screen, false);
    assert_eq!(
        target_of(&screen, update.focus),
        Some(Target::Engine(default_engine()))
    );
    screen.key(Tab);
    let update = tree(&screen, false);
    assert_eq!(
        target_of(&screen, update.focus),
        Some(Target::Stop(Stop::Details(0)))
    );
    let ids: Vec<NodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
    let mut once = ids.clone();
    once.sort_by_key(|id| id.0);
    once.dedup();
    assert_eq!(once.len(), ids.len());
}

#[test]
fn twenty_addresses_of_later_starts_are_kept_in_their_order() {
    let mut kept = Vec::new();
    keep(&mut kept, String::new());
    assert!(kept.is_empty(), "a start with no address");
    for number in 0..25 {
        keep(&mut kept, format!("https://example.org/{number}"));
    }
    assert_eq!(kept.len(), 20);
    assert_eq!(kept[0], "https://example.org/0");
    assert_eq!(kept[19], "https://example.org/19");
}

#[test]
fn the_kept_addresses_go_through_one_line() {
    let kept = vec!["two\nwords \"and\" more".to_owned(), "data:,a".to_owned()];
    let line = kept_line(&kept);
    assert!(!line.contains('\n'));
    assert_eq!(kept_of_line(&line), Some(kept));
    assert_eq!(kept_of_line("preck-shell: first-run: finished"), None);
}
