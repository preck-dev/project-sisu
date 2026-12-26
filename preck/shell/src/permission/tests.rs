// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tables of `docs/design/ux/permission-prompts.md` that a throwaway model worked (sections
//! 4.3, 5.2 and 6.2, rule PT1), as tests of the rules: the tabs, the clicks, the answers and the
//! days of each row are set, and what the rules decide is what the row says. The rows of section
//! 11.3 and the tables of sections 3.3, 12 and 13 are in `question.rs`, `kind.rs` and
//! `strings/permission.rs`.

use super::world::CLIPBOARD_GESTURE_MS;
use super::*;

const LOCATION: &[Kind] = &[Kind::Location];

fn day(text: &str) -> Date {
    Date::parse(text).expect("a day")
}

fn world() -> World {
    World::new(&Kind::ALL, day("2026-12-10"))
}

fn click_and_ask(world: &mut World, id: TabId, kinds: &[Kind]) -> Outcome {
    world.click(id);
    world.wait(1000);
    world.request(id, kinds)
}

/// What the panel of that tab shows for the location: "no row", or the state and the button.
fn location_row(world: &World, id: TabId) -> String {
    world
        .rows(id)
        .into_iter()
        .find(|row| row.kind == Kind::Location)
        .map_or_else(
            || "no row".to_owned(),
            |row| format!("{} [{}]", row.texts(world.weeks()).1, row.button()),
        )
}

fn is_question(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Question(_))
}

/// A tab that goes to another window keeps what it was allowed for "this time", under its number
/// there, and leaves nothing behind (rule PA4, WN5 of `docs/design/ux/windows.md`).
#[test]
fn a_tab_takes_what_it_was_allowed_to_another_window() {
    let (mut first, mut second) = (world(), world());
    first.open_tab(1, Page::https("example.org"), true);
    assert!(is_question(&click_and_ask(&mut first, 1, LOCATION)));
    first.answer(1, Answer::Once).expect("a question was open");
    let allowed = location_row(&first, 1);

    let moved = first.take_tab(1).expect("the tab");
    second.put_tab(5, moved);
    assert_eq!(location_row(&second, 5), allowed);
    // It comes behind, and nothing of it is left to another tab of that number here.
    assert!(!second.is_front(5));
    first.open_tab(1, Page::https("example.org"), true);
    assert_eq!(location_row(&first, 1), "no row");
}

/// Section 4.3: one site, `example.org`, asks for the location in several tabs, over a few days.
#[test]
fn the_twenty_one_steps_of_section_4_3() {
    let mut world = world();
    let org = || Page::https("example.org");
    let mut number = 0;
    let mut step = |world: &World, id: TabId, expected: &str| {
        number += 1;
        assert_eq!(
            location_row(world, id),
            expected,
            "section 4.3, row {number}"
        );
    };

    world.open_tab(1, org(), true);
    let asked = click_and_ask(&mut world, 1, LOCATION);
    assert!(is_question(&asked), "row 1: {asked:?}");
    step(&world, 1, "no row");

    world.answer(1, Answer::Once).expect("a question was open");
    step(&world, 1, "allowed this time, in this tab [Remove]");

    world.wait(600_000);
    assert_eq!(world.request(1, LOCATION), Outcome::Allowed, "row 3");
    step(&world, 1, "allowed this time, in this tab [Remove]");

    world.open_tab(2, org(), true);
    let asked = click_and_ask(&mut world, 2, LOCATION);
    assert!(is_question(&asked), "row 4: {asked:?}");
    step(&world, 2, "no row");

    world.dismiss(2).expect("a question was open");
    step(&world, 2, "asked, not answered [Show the question]");

    assert_eq!(
        click_and_ask(&mut world, 2, LOCATION),
        Outcome::ClosedHere,
        "row 6"
    );
    step(&world, 2, "asked, not answered [Show the question]");

    world.bring_to_front(1);
    world.reload(1);
    assert_eq!(world.request(1, LOCATION), Outcome::Allowed, "row 7");
    step(&world, 1, "allowed this time, in this tab [Remove]");

    world.navigate(1, Page::https("example.net"));
    world.navigate(1, org());
    let asked = click_and_ask(&mut world, 1, LOCATION);
    assert!(is_question(&asked), "row 8: {asked:?}");
    step(&world, 1, "no row");

    world
        .answer(1, Answer::Always)
        .expect("a question was open");
    step(&world, 1, "always allowed [Remove]");

    world.bring_to_front(2);
    world.reload(2);
    assert_eq!(world.request(2, LOCATION), Outcome::Allowed, "row 10");
    step(&world, 2, "always allowed [Remove]");

    world.restart();
    world.open_tab(3, org(), true);
    assert_eq!(world.request(3, LOCATION), Outcome::Allowed, "row 11");
    step(&world, 3, "always allowed [Remove]");

    world.open_tab(4, org().in_private_window(), true);
    assert_eq!(world.request(4, LOCATION), Outcome::NoGesture, "row 12");
    step(&world, 4, "asked, not answered [Show the question]");

    let asked = click_and_ask(&mut world, 4, LOCATION);
    assert!(is_question(&asked), "row 13: {asked:?}");
    step(&world, 4, "no row");

    world.answer(4, Answer::Block).expect("a question was open");
    step(&world, 4, "blocked [Remove]");

    assert_eq!(world.request(3, LOCATION), Outcome::Allowed, "row 15");
    step(&world, 3, "always allowed [Remove]");

    world.close_tab(4);
    world.open_tab(5, org().in_private_window(), true);
    let asked = click_and_ask(&mut world, 5, LOCATION);
    assert!(is_question(&asked), "row 16: {asked:?}");
    step(&world, 5, "no row");

    world.remove(3, Kind::Location);
    step(&world, 3, "no row");

    assert_eq!(world.request(3, LOCATION), Outcome::NoGesture, "row 18");
    step(&world, 3, "asked, not answered [Show the question]");

    let asked = click_and_ask(&mut world, 3, LOCATION);
    assert!(is_question(&asked), "row 19: {asked:?}");
    step(&world, 3, "no row");

    world.answer(3, Answer::Block).expect("a question was open");
    step(&world, 3, "blocked [Remove]");

    // Next week the person clicks "Find a shop near me" again.
    world.set_today(day("2026-12-17"));
    world.reload(3);
    let blocked = click_and_ask(&mut world, 3, LOCATION);
    assert_eq!(
        blocked,
        Outcome::Blocked {
            label: Some("Location blocked".to_owned())
        },
        "row 21"
    );
    step(&world, 3, "blocked [Remove]");
}

fn fresh(page: Page) -> World {
    let mut world = world();
    world.open_tab(1, page, true);
    world
}

/// Section 5.2: eighteen requests, each from a new profile with one tab in front.
#[test]
fn the_eighteen_requests_of_section_5_2() {
    // 1: a click, and a second later the page asks.
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    w.wait(1000);
    assert_eq!(
        w.request(1, LOCATION),
        Outcome::Question(vec![Kind::Location]),
        "row 1"
    );
    assert_eq!(
        w.question(1).expect("a question").sentence(),
        "example.org wants to know your location."
    );

    // 2: nobody clicked.
    let mut w = fresh(Page::https("example.org"));
    let outcome = w.request(1, LOCATION);
    assert_eq!(outcome, Outcome::NoGesture, "row 2");
    assert!(outcome.is_quiet());
    assert_eq!(
        location_row(&w, 1),
        "asked, not answered [Show the question]"
    );

    // 3: the click is six seconds old.
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    w.wait(6000);
    assert_eq!(
        w.request(1, &[Kind::Notifications]),
        Outcome::NoGesture,
        "row 3"
    );

    // 4: a key press in a field, two seconds before.
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    w.wait(2000);
    assert_eq!(
        w.request(1, &[Kind::Microphone]),
        Outcome::Question(vec![Kind::Microphone]),
        "row 4"
    );

    // 5: the page is behind another tab.
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    w.open_tab(2, Page::https("example.com"), true);
    w.wait(1000);
    assert_eq!(w.request(1, LOCATION), Outcome::Background, "row 5");

    // 6: the camera and the microphone, in one request.
    let mut w = fresh(Page::https("meet.example.net"));
    w.click(1);
    w.wait(500);
    let outcome = w.request(1, &[Kind::Camera, Kind::Microphone]);
    assert_eq!(
        outcome,
        Outcome::Question(vec![Kind::Camera, Kind::Microphone]),
        "row 6"
    );
    assert_eq!(
        w.question(1).expect("a question").label,
        "Use your camera and microphone?"
    );

    // 7: a question for the location is open; the page also asks for notifications.
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    w.wait(500);
    assert!(is_question(&w.request(1, LOCATION)));
    assert_eq!(
        w.request(1, &[Kind::Notifications]),
        Outcome::Waits,
        "row 7"
    );
    let closed = w.answer(1, Answer::Once).expect("a question was open");
    assert_eq!(closed.next, Some(vec![Kind::Notifications]));
    assert_eq!(w.open_kinds(1), Some(&[Kind::Notifications][..]));

    // 8: no encryption.
    let mut w = fresh(Page::at("http://example.com/login"));
    w.click(1);
    assert_eq!(w.request(1, LOCATION), Outcome::NotSecure, "row 8");

    // 9: a page from this computer may ask.
    let mut w = fresh(Page::at("http://localhost:3000/"));
    w.click(1);
    assert_eq!(
        w.request(1, &[Kind::Camera]),
        Outcome::Question(vec![Kind::Camera]),
        "row 9"
    );
    assert_eq!(
        w.question(1).expect("a question").sentence(),
        "localhost:3000 wants to use your camera."
    );

    // 10: a file is not from a site.
    let mut w = fresh(Page::at("file:///home/ana/notes/draft.html"));
    w.click(1);
    assert_eq!(
        w.request(1, &[Kind::Microphone]),
        Outcome::NotASite,
        "row 10"
    );

    // 11: a frame of another host that the page passed the location on to: the engine hands the
    // window the request, and the question names the page (rule PQ7).
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    w.wait(500);
    let outcome = w.request(1, LOCATION);
    assert!(is_question(&outcome), "row 11");
    assert!(
        w.question(1)
            .expect("a question")
            .sentence()
            .starts_with("example.org ")
    );

    // 12: closed without an answer on three visits; the fourth is refused quietly.
    let mut w = fresh(Page::https("example.org"));
    for _ in 0..DISMISSAL_COUNT {
        w.reload(1);
        w.click(1);
        assert!(is_question(&w.request(1, &[Kind::Notifications])));
        w.dismiss(1).expect("a question was open");
    }
    w.reload(1);
    w.click(1);
    assert_eq!(
        w.request(1, &[Kind::Notifications]),
        Outcome::ClosedOften,
        "row 12"
    );

    // 13: the camera is always allowed, and the tab is behind another.
    let mut w = fresh(Page::https("meet.example.net"));
    w.click(1);
    assert!(is_question(&w.request(1, &[Kind::Camera])));
    w.answer(1, Answer::Always).expect("a question was open");
    w.open_tab(2, Page::https("example.com"), true);
    assert_eq!(
        w.start(1, &[Kind::Camera]),
        Outcome::AllowedBackground,
        "row 13"
    );

    // 14 and 15: reading the clipboard needs a click each time, also when it is allowed.
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    assert!(is_question(&w.request(1, &[Kind::Clipboard])));
    w.answer(1, Answer::Always).expect("a question was open");
    w.wait(60_000);
    assert_eq!(
        w.request(1, &[Kind::Clipboard]),
        Outcome::AllowedNoGesture,
        "row 14"
    );
    w.click(1);
    assert_eq!(w.request(1, &[Kind::Clipboard]), Outcome::Allowed, "row 15");

    // 16 and 17: stopped by the person, and no click since.
    let mut w = fresh(Page::https("meet.example.net"));
    w.click(1);
    assert!(is_question(&w.request(1, &[Kind::Camera])));
    w.answer(1, Answer::Always).expect("a question was open");
    assert_eq!(w.start(1, &[Kind::Camera]), Outcome::Allowed);
    assert_eq!(w.stop(1), [Kind::Camera]);
    w.wait(2000);
    assert_eq!(
        w.start(1, &[Kind::Camera]),
        Outcome::AllowedStopped,
        "row 16"
    );
    w.click(1);
    assert_eq!(w.start(1, &[Kind::Camera]), Outcome::Allowed, "row 17");

    // 18: something that this browser does not offer.
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    assert_eq!(
        w.request_feature(1, Feature::Midi),
        Outcome::NotOffered,
        "row 18"
    );
}

const DISMISSAL_COUNT: u32 = super::world::DISMISSALS;

/// A read that the engine has refused already (pages in content processes, issue #1061) is a
/// read with no click: it leaves "asked" behind or is as a read that is allowed and came with
/// no click, it puts no question, and the window's own click is still there for the next read.
#[test]
fn a_read_that_the_engine_refused_is_one_with_no_click_and_uses_no_click_up() {
    let clipboard = &[Kind::Clipboard];
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    assert_eq!(w.refused_read(1), Outcome::NoGesture);
    assert!(is_question(&w.request(1, clipboard)));
    w.answer(1, Answer::Always).expect("a question was open");
    w.click(1);
    assert_eq!(w.refused_read(1), Outcome::AllowedNoGesture);
    assert_eq!(w.request(1, clipboard), Outcome::Allowed);
}

/// Rule PG10: a read of the clipboard uses the click or key press that it follows up, and that
/// click or key press is good for two seconds, not five (issue #398: the standard's transient
/// activation, per document and consumed by use; the first process holds a content process to the
/// same).
#[test]
fn a_read_of_the_clipboard_uses_its_click_up_and_needs_it_within_two_seconds() {
    let clipboard = &[Kind::Clipboard];
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    assert!(is_question(&w.request(1, clipboard)));
    w.answer(1, Answer::Always).expect("a question was open");

    // Allowed, a read a fraction of a second after the click goes through, once: the click is
    // used up, and a second read in the same click is refused this once.
    w.click(1);
    w.wait(300);
    assert_eq!(w.request(1, clipboard), Outcome::Allowed);
    assert_eq!(w.request(1, clipboard), Outcome::AllowedNoGesture);
    // A new click is a new activation.
    w.click(1);
    assert_eq!(w.request(1, clipboard), Outcome::Allowed);

    // Four seconds after a click, in a timer: refused, though a click counts for five seconds for
    // every other kind (a page's question for the notifications is put).
    w.click(1);
    w.wait(4000);
    assert_eq!(w.request(1, clipboard), Outcome::AllowedNoGesture);
    assert!(is_question(&w.request(1, &[Kind::Notifications])));
    // The edge: a read just inside two seconds goes through, one at two seconds does not.
    w.click(1);
    w.wait(CLIPBOARD_GESTURE_MS - 1);
    assert_eq!(w.request(1, clipboard), Outcome::Allowed);
    w.click(1);
    w.wait(CLIPBOARD_GESTURE_MS);
    assert_eq!(w.request(1, clipboard), Outcome::AllowedNoGesture);

    // A read that is refused for another reason does not use the click up: a blocked read is
    // refused with its label, and the click is still there for another kind of request.
    let mut w = fresh(Page::https("example.net"));
    w.click(1);
    assert!(is_question(&w.request(1, clipboard)));
    w.answer(1, Answer::Block).expect("a question was open");
    w.click(1);
    assert!(matches!(w.request(1, clipboard), Outcome::Blocked { .. }));
    assert!(matches!(w.request(1, clipboard), Outcome::Blocked { .. }));
    assert!(is_question(&w.request(1, &[Kind::Notifications])));

    // A read that puts its question uses the click up: a second read in the same click is not
    // put as a question of its own (it has no click left), and the page has to click again.
    let mut w = fresh(Page::https("example.com"));
    w.click(1);
    assert!(is_question(&w.request(1, clipboard)));
    assert_eq!(w.request(1, clipboard), Outcome::NoGesture);
    // The activation is the document's: a new document has none.
    let mut w = fresh(Page::https("example.org"));
    w.click(1);
    w.new_document(1);
    assert_eq!(w.request(1, clipboard), Outcome::NoGesture);
}

/// Section 6.2: eight cases of taking back, every allowance given on 10 December 2026.
#[test]
fn the_eight_cases_of_section_6_2() {
    fn allow(kind: Kind, host: &str) -> World {
        let mut world = world();
        world.open_tab(1, Page::https(host), true);
        world.click(1);
        assert!(is_question(&world.request(1, &[kind])));
        world
            .answer(1, Answer::Always)
            .expect("a question was open");
        assert_eq!(world.start(1, &[kind]), Outcome::Allowed);
        world
    }
    fn kept(world: &World, kind: Kind, host: &str) -> bool {
        world
            .saved()
            .iter()
            .any(|saved| saved.kind == kind && saved.host == host)
    }
    fn days(world: &mut World, count: i64) {
        let day = world.today().plus(count);
        world.set_today(day);
    }

    // 1 and 2: used that day and not since: allowed on 3 February, taken back on 4 February.
    let mut w = allow(Kind::Camera, "meet.example.net");
    days(&mut w, 55);
    assert_eq!(w.today().to_string(), "2027-02-03");
    assert!(kept(&w, Kind::Camera, "meet.example.net"), "row 1");
    days(&mut w, 1);
    assert!(!kept(&w, Kind::Camera, "meet.example.net"), "row 2");

    // 3: used again on 20 January 2027: the count does not start again with a use.
    let mut w = allow(Kind::Camera, "meet.example.net");
    days(&mut w, 41);
    w.click(1);
    w.start(1, &[Kind::Camera]);
    days(&mut w, 55);
    assert_eq!(w.today().to_string(), "2027-03-16");
    assert!(kept(&w, Kind::Camera, "meet.example.net"));
    days(&mut w, 1);
    assert!(!kept(&w, Kind::Camera, "meet.example.net"), "row 3");

    // 4: the site is visited every day and the camera never used.
    let mut w = allow(Kind::Camera, "meet.example.net");
    for _ in 0..56 {
        days(&mut w, 1);
        w.reload(1);
    }
    assert!(!kept(&w, Kind::Camera, "meet.example.net"), "row 4");

    // 5: for notifications an open page counts as use.
    let mut w = allow(Kind::Notifications, "mail.example.org");
    days(&mut w, 22);
    w.reload(1);
    assert_eq!(w.today().to_string(), "2027-01-01");
    days(&mut w, 55);
    assert!(kept(&w, Kind::Notifications, "mail.example.org"));
    days(&mut w, 1);
    assert_eq!(w.today().to_string(), "2027-02-26");
    assert!(!kept(&w, Kind::Notifications, "mail.example.org"), "row 5");

    // 6: "Block" is never taken back.
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
    w.answer(1, Answer::Block).expect("a question was open");
    days(&mut w, 365);
    assert!(kept(&w, Kind::Location, "example.org"), "row 6");

    // 7 and 8: the browser is not started for eleven weeks; at the start, before any page is
    // loaded, the allowance is gone, and the panel and the question say so.
    let mut w = allow(Kind::Microphone, "meet.example.net");
    w.set_today(day("2027-02-25"));
    w.restart();
    assert!(!kept(&w, Kind::Microphone, "meet.example.net"), "row 7");
    w.open_tab(2, Page::https("meet.example.net"), true);
    let row = w
        .rows(2)
        .into_iter()
        .find(|row| row.kind == Kind::Microphone)
        .expect("a row");
    assert_eq!(row.state, RowState::TakenBack);
    assert_eq!(
        row.texts(w.weeks()).1,
        "taken back after 8 weeks without use"
    );
    assert_eq!(row.button(), "Show the question");
    w.click(2);
    assert!(is_question(&w.request(2, &[Kind::Microphone])));
    let question = w.question(2).expect("a question");
    assert_eq!(question.lines.len(), 2, "row 8");
    assert_eq!(
        question.lines[1],
        "You allowed this before. It was taken back after 8 weeks without use."
    );
    // The note goes when the person answers.
    w.answer(2, Answer::Once).expect("a question was open");
    assert!(w.notes().is_empty());
}

#[test]
fn the_length_of_the_wait_is_the_setting() {
    let mut w = world();
    w.set_weeks(4);
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
    w.answer(1, Answer::Always).expect("a question was open");
    let on = w.today().plus(27);
    w.set_today(on);
    assert_eq!(w.saved().len(), 1);
    let on = w.today().plus(1);
    w.set_today(on);
    assert!(w.saved().is_empty());
    assert_eq!(w.notes().len(), 1);
}

/// Section 8.2: the rows of the panel, their order and their buttons (rules PL1 to PL3).
#[test]
fn the_rows_are_in_a_fixed_order_with_the_word_and_button_of_their_state() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    assert!(w.rows(1).is_empty());
    // Notifications first answered, then the location: the rows are in the fixed order.
    w.click(1);
    assert!(is_question(&w.request(1, &[Kind::Notifications])));
    w.answer(1, Answer::Block).expect("a question was open");
    assert!(is_question(&w.request(1, LOCATION)));
    w.answer(1, Answer::Always).expect("a question was open");
    w.click(1);
    assert!(is_question(&w.request(1, &[Kind::Clipboard])));
    w.dismiss(1).expect("a question was open");
    let rows: Vec<(String, String, &str)> = w
        .rows(1)
        .iter()
        .map(|row| {
            let (what, state) = row.texts(8);
            (what, state, row.button())
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "Use your location".to_owned(),
                "always allowed".to_owned(),
                "Remove"
            ),
            (
                "Show notifications".to_owned(),
                "blocked".to_owned(),
                "Remove"
            ),
            (
                "Read your clipboard".to_owned(),
                "asked, not answered".to_owned(),
                "Show the question"
            ),
        ]
    );
}

/// Rule PL3: "Remove" forgets the answer for the host and the kind, at once, in every tab.
#[test]
fn remove_forgets_the_answer_in_every_tab_and_the_label_goes() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    w.open_tab(2, Page::https("example.org"), true);
    w.click(2);
    assert!(is_question(&w.request(2, LOCATION)));
    w.answer(2, Answer::Block).expect("a question was open");
    w.bring_to_front(1);
    w.click(1);
    w.wait(100);
    assert!(matches!(w.request(1, LOCATION), Outcome::Blocked { .. }));
    assert_eq!(w.blocked_label(1).as_deref(), Some("Location blocked"));
    w.remove(1, Kind::Location);
    assert_eq!(w.blocked_label(1), None);
    assert_eq!(w.remembered(2, Kind::Location), None);
    assert!(w.saved().is_empty());
    // The site has to ask, and may, after a click.
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
}

/// Rule PA6: with no click first there is no label, so a page cannot put words into the toolbar
/// by asking; the row in the panel is there in both cases.
#[test]
fn a_blocked_request_with_no_click_puts_up_no_label_but_the_row_is_there() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
    w.answer(1, Answer::Block).expect("a question was open");
    w.reload(1);
    assert_eq!(
        w.request(1, LOCATION),
        Outcome::Blocked { label: None },
        "no click, no label"
    );
    assert_eq!(w.blocked_label(1), None);
    assert_eq!(location_row(&w, 1), "blocked [Remove]");
}

/// Rule PA6: when a request asks for two kinds and one is blocked, the whole request is refused.
#[test]
fn one_blocked_kind_refuses_a_request_for_two() {
    let mut w = world();
    w.open_tab(1, Page::https("meet.example.net"), true);
    w.click(1);
    assert!(is_question(&w.request(1, &[Kind::Microphone])));
    w.answer(1, Answer::Block).expect("a question was open");
    w.click(1);
    let outcome = w.request(1, &[Kind::Camera, Kind::Microphone]);
    assert_eq!(
        outcome,
        Outcome::Blocked {
            label: Some("Microphone blocked".to_owned())
        }
    );
}

/// Rule PQ6: if one of the two is allowed already, the question is about the other only.
#[test]
fn a_question_for_the_camera_and_the_microphone_skips_the_one_that_is_allowed() {
    let mut w = world();
    w.open_tab(1, Page::https("meet.example.net"), true);
    w.click(1);
    assert!(is_question(&w.request(1, &[Kind::Camera])));
    w.answer(1, Answer::Always).expect("a question was open");
    w.click(1);
    let outcome = w.request(1, &[Kind::Camera, Kind::Microphone]);
    assert_eq!(outcome, Outcome::Question(vec![Kind::Microphone]));
    // The answer is remembered for each of the two by itself.
    w.answer(1, Answer::Block).expect("a question was open");
    assert_eq!(w.remembered(1, Kind::Camera), Some(Remembered::Always));
    assert_eq!(w.remembered(1, Kind::Microphone), Some(Remembered::Block));
}

/// Rule PQ8: a request for the same kind while its question is open joins it.
#[test]
fn a_second_request_for_the_same_kind_joins_the_question_that_is_open() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
    assert_eq!(w.request(1, LOCATION), Outcome::Joins);
    // Only one question waits for a kind.
    assert_eq!(w.request(1, &[Kind::Notifications]), Outcome::Waits);
    assert_eq!(w.request(1, &[Kind::Notifications]), Outcome::Joins);
}

/// Rule PQ9: a question belongs to its document and does not outlive it, and nothing is
/// remembered of it; it is not counted as closed without an answer (rule PG6).
#[test]
fn a_question_closes_with_its_document_and_nothing_is_counted() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
    assert_eq!(w.new_document(1), Some(vec![Kind::Location]));
    assert_eq!(w.open_kinds(1), None);
    assert!(w.saved().is_empty());
    // The new document may ask again after a new click.
    assert_eq!(w.request(1, LOCATION), Outcome::NoGesture);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
}

/// Rule PG7: the count of closings is for the host and the kind, in every tab of the same sort,
/// until the browser is closed.
#[test]
fn three_closings_stop_the_host_from_asking_in_any_tab_until_the_browser_is_closed() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    for _ in 0..3 {
        w.reload(1);
        w.click(1);
        assert!(is_question(&w.request(1, LOCATION)));
        w.dismiss(1).expect("a question was open");
    }
    w.open_tab(2, Page::https("example.org"), true);
    w.click(2);
    assert_eq!(w.request(2, LOCATION), Outcome::ClosedOften);
    // An answer from the panel ends it (rule PG7: "until the person answers from the panel").
    assert_eq!(
        w.show_question(2, Kind::Location),
        Some(vec![Kind::Location])
    );
    w.answer(2, Answer::Once).expect("a question was open");
    assert_eq!(w.request(2, LOCATION), Outcome::Allowed);
    w.restart();
    w.open_tab(3, Page::https("example.org"), true);
    w.click(3);
    assert!(is_question(&w.request(3, LOCATION)));
}

/// Rule PG8: "Show the question" needs no click on the page, and the answer is remembered as
/// always.
#[test]
fn show_the_question_opens_it_without_a_click_and_the_answer_is_kept() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    assert_eq!(w.request(1, LOCATION), Outcome::NoGesture);
    assert_eq!(
        location_row(&w, 1),
        "asked, not answered [Show the question]"
    );
    assert_eq!(
        w.show_question(1, Kind::Location),
        Some(vec![Kind::Location])
    );
    assert_eq!(location_row(&w, 1), "no row");
    w.answer(1, Answer::Always).expect("a question was open");
    assert_eq!(w.saved().len(), 1);
    // Nothing to ask for a kind that has an answer, or that this build does not offer.
    assert_eq!(w.show_question(1, Kind::Location), None);
    let mut other = World::new(&[Kind::Location], day("2026-12-10"));
    other.open_tab(1, Page::https("example.org"), true);
    assert_eq!(other.show_question(1, Kind::Notifications), None);
}

/// Rule PA9: a private window starts with no answers, and forgets its own.
#[test]
fn a_private_window_has_its_own_answers_and_forgets_them() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
    w.answer(1, Answer::Always).expect("a question was open");
    w.open_tab(2, Page::https("example.org").in_private_window(), true);
    w.click(2);
    assert!(is_question(&w.request(2, LOCATION)));
    assert!(w
        .question(2)
        .expect("a question")
        .lines
        .contains(&"In a private window, your answer is forgotten when the last private window is closed.".to_owned()));
    w.answer(2, Answer::Block).expect("a question was open");
    // Only the ordinary answer is in the profile.
    assert_eq!(w.saved().len(), 1);
    assert_eq!(w.saved()[0].answer, Stored::Always);
    // The private tab was a private tab; closing it takes its answers.
    w.close_tab(2);
    w.open_tab(3, Page::https("example.org").in_private_window(), true);
    w.click(3);
    assert!(is_question(&w.request(3, LOCATION)));
}

/// Rule PA4: "Allow this time" is for the tab in which it was given.
#[test]
fn allow_this_time_is_for_one_tab_and_ends_with_the_tab() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
    w.answer(1, Answer::Once).expect("a question was open");
    assert!(w.saved().is_empty(), "nothing is written to the computer");
    assert!(!w.take_changed());
    w.open_tab(2, Page::https("example.org"), true);
    w.click(2);
    assert!(is_question(&w.request(2, LOCATION)));
    w.dismiss(2).expect("a question was open");
    w.close_tab(1);
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
}

/// Section 16: with the setting "No site may ask", every request is refused without a question,
/// and an answer that allows stays remembered and is not used.
#[test]
fn a_kind_that_no_site_may_ask_for_is_refused_and_the_answer_that_allows_stays() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
    w.answer(1, Answer::Always).expect("a question was open");
    w.set_no_ask(&[Kind::Location]);
    assert_eq!(w.request(1, LOCATION), Outcome::SettingBlocks);
    assert_eq!(w.saved().len(), 1);
    w.set_no_ask(&[]);
    assert_eq!(w.request(1, LOCATION), Outcome::Allowed);
}

/// Rule PA8: what the profile keeps comes back as it was, and a change is noticed once.
#[test]
fn what_the_profile_holds_is_read_back_and_a_change_is_noticed_once() {
    let mut w = world();
    w.open_tab(1, Page::https("example.org"), true);
    w.click(1);
    assert!(is_question(&w.request(1, LOCATION)));
    w.answer(1, Answer::Always).expect("a question was open");
    assert!(w.take_changed());
    assert!(!w.take_changed());
    let saved = w.saved();
    let notes = w.notes();
    let mut again = world();
    again.load(&saved, &notes);
    assert_eq!(again.saved(), saved);
    assert!(!again.take_changed(), "reading is not a change");
    again.open_tab(1, Page::https("example.org"), true);
    assert_eq!(again.request(1, LOCATION), Outcome::Allowed);
    // A use on another day is a change of the day of last use.
    let on = again.today().plus(3);
    again.set_today(on);
    again.used(1, LOCATION);
    assert!(again.take_changed());
    assert_eq!(again.saved()[0].last_use, on);
}

/// Rule PQ7: the host is named as the address field names it: with its port if it is unusual.
#[test]
fn the_host_that_is_named_has_its_port_when_it_is_not_the_usual_one() {
    use super::world::named_host;
    assert_eq!(named_host("https://Example.org/guide/start"), "example.org");
    assert_eq!(named_host("http://localhost:3000/"), "localhost:3000");
    assert_eq!(named_host("https://example.org:443/"), "example.org");
    assert_eq!(
        named_host("blob:https://example.org/3f1c6b1e-8a52"),
        "example.org"
    );
    assert_eq!(named_host("blob:null/3f1c6b1e"), "");
    assert_eq!(named_host("file:///home/ana/notes/draft.html"), "");
    assert_eq!(named_host("about:blank"), "");
}

/// Rule PM1: a protection mode changes no default of this document, so the settings of the
/// permissions have one usual value in both (section 9.1).
#[test]
fn the_defaults_are_the_same_in_both_protection_modes() {
    use crate::settings::tree::{Mode, thing};
    for kind in Kind::ALL {
        let item = thing(kind.setting());
        assert_eq!(
            item.usual_in(Mode::UserFriendly),
            Some("ask"),
            "{}",
            kind.setting()
        );
        assert_eq!(
            item.usual_in(Mode::UserFriendly),
            item.usual_in(Mode::PrivacyFirst)
        );
    }
    let weeks = thing("permissions.take_back_after_weeks");
    assert_eq!(weeks.usual_in(Mode::UserFriendly), Some("8"));
    assert_eq!(weeks.usual_in(Mode::PrivacyFirst), Some("8"));
    assert_eq!(super::world::TAKE_BACK_WEEKS, 8);
}

/// Rules WN4, PG4 and PQ10 with two windows of one profile: a question is the window's whose
/// tab asked, one that comes back to the keyboard waits its half second again, and a tab of a
/// window without the keyboard is behind.
#[test]
fn a_question_belongs_to_its_window_and_a_window_without_the_keyboard_is_behind() {
    let answers = Answers::default();
    let mut a = Permissions::over(&answers);
    let mut b = Permissions::over(&answers);
    for window in [&mut a, &mut b] {
        let _ = window.show(Some("https://example.org/"));
    }
    a.click_on_page();
    assert!(is_question(&a.request(Feature::Geolocation)));
    assert!(a.question().is_some());
    assert!(b.question().is_none());

    let shown = a.showing();
    a.set_front(false);
    a.set_front(true);
    assert!(a.showing() > shown);

    b.set_front(false);
    b.click_on_page();
    assert_eq!(b.request(Feature::Geolocation), Outcome::Background);
    assert!(b.question().is_none());
}
