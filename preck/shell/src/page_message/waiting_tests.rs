// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! When a tab's box is shown, and when its request is dropped, which answers it "cancel". A
//! request here is an `Rc`: it is dropped when only the test's hold on it is left.

use std::rc::Rc;

use super::*;
use crate::page_message::Kind;

const SITE: &str = "https://example.org";

type Asks = Tab<char, Rc<()>>;

fn ask(tab: &mut Asks, page: char, number: u64) -> Rc<()> {
    ask_of(tab, page, SITE, number)
}

fn ask_of(tab: &mut Asks, page: char, origin: &str, number: u64) -> Rc<()> {
    let request = Rc::new(());
    let shown = Shown {
        number,
        kind: Kind::Alert,
        heading: String::new(),
        text: String::new(),
        value: String::new(),
        offer: false,
        ticked: false,
    };
    tab.ask(page, origin.to_owned(), shown, request.clone());
    request
}

fn dropped(request: &Rc<()>) -> bool {
    Rc::strong_count(request) == 1
}

fn number(tab: &mut Asks) -> Option<u64> {
    tab.front().map(|shown| shown.number)
}

/// A tab that shows document `a`.
fn tab() -> Asks {
    let mut tab = Asks::default();
    tab.new_document('a');
    tab
}

/// Ticks the box that is shown and answers it, so that its site is stopped.
fn stop(tab: &mut Asks, number: u64) {
    tab.change(number, |shown| shown.ticked = true);
    assert!(tab.take(number).is_some());
}

#[test]
fn a_box_that_came_before_its_document_waits_for_it() {
    let mut tab = tab();
    let request = ask(&mut tab, 'b', 1);
    assert_eq!(number(&mut tab), None);
    assert!(!dropped(&request));
    tab.new_document('b');
    assert_eq!(number(&mut tab), Some(1));
    assert!(!dropped(&request));
}

#[test]
fn a_box_of_the_first_document_waits_for_it_too() {
    let mut tab = Asks::default();
    let request = ask(&mut tab, 'a', 1);
    assert_eq!(number(&mut tab), None);
    tab.new_document('a');
    assert_eq!(number(&mut tab), Some(1));
    assert!(!dropped(&request));
}

#[test]
fn a_new_document_drops_the_boxes_of_others() {
    let mut tab = tab();
    let of_the_page = ask(&mut tab, 'a', 1);
    let of_another = ask(&mut tab, 'c', 2);
    tab.new_document('b');
    assert!(dropped(&of_the_page));
    assert!(dropped(&of_another));
    assert_eq!(number(&mut tab), None);

    let of_the_new_page = ask(&mut tab, 'b', 3);
    assert_eq!(number(&mut tab), Some(3));
    tab.new_document('d');
    assert!(dropped(&of_the_new_page));
}

#[test]
fn a_page_that_has_gone_shows_none() {
    let mut tab = tab();
    tab.new_document('b');
    let late = ask(&mut tab, 'a', 1);
    assert!(dropped(&late));
    // Until it is shown again.
    tab.new_document('a');
    let again = ask(&mut tab, 'a', 2);
    assert_eq!(number(&mut tab), Some(2));
    assert!(!dropped(&again));
}

#[test]
fn a_tab_in_the_back_drops_what_was_not_shown() {
    let mut tab = tab();
    let unseen = ask(&mut tab, 'a', 1);
    let early = ask(&mut tab, 'b', 2);
    tab.in_the_back();
    assert!(dropped(&unseen));
    assert!(dropped(&early));

    let seen = ask(&mut tab, 'a', 3);
    assert_eq!(number(&mut tab), Some(3));
    tab.in_the_back();
    assert!(!dropped(&seen));
}

#[test]
fn leaving_answers_the_box() {
    for anew in [false, true] {
        let mut tab = tab();
        let shown = ask(&mut tab, 'a', 1);
        let early = ask(&mut tab, 'b', 2);
        tab.leave(anew);
        assert!(dropped(&shown), "{anew}");
        assert!(dropped(&early), "{anew}");
    }
}

#[test]
fn a_stopped_site_stays_stopped_until_the_new_document() {
    let mut tab = tab();
    ask(&mut tab, 'a', 1);
    assert_eq!(number(&mut tab), Some(1));
    stop(&mut tab, 1);
    tab.leave(true);
    // The old page still runs.
    let looping = ask(&mut tab, 'a', 2);
    assert_eq!(number(&mut tab), None);
    assert!(dropped(&looping));
    ask(&mut tab, 'b', 3);
    tab.new_document('b');
    assert_eq!(number(&mut tab), Some(3));
}

#[test]
fn back_and_forward_do_not_start_the_counts_again() {
    let mut tab = tab();
    ask(&mut tab, 'a', 1);
    assert_eq!(number(&mut tab), Some(1));
    stop(&mut tab, 1);
    tab.leave(false);
    tab.new_document('b');
    let stopped = ask(&mut tab, 'b', 2);
    assert_eq!(number(&mut tab), None);
    assert!(dropped(&stopped));
}

#[test]
fn only_the_box_with_the_number_is_answered() {
    let mut tab = tab();
    ask(&mut tab, 'a', 1);
    assert!(tab.take(2).is_none());
    assert!(tab.take(1).is_some());
    assert!(tab.take(1).is_none());
}

#[test]
fn a_frame_of_a_page_that_was_left_shows_none() {
    let mut tab = tab();
    tab.new_document('b');
    // A frame of `a` asks while its page is being left: it names `a`, the top of its own tree.
    let of_a_frame = ask(&mut tab, 'a', 1);
    assert!(dropped(&of_a_frame));
    assert_eq!(number(&mut tab), None);
}

#[test]
fn a_site_is_stopped_with_all_its_origins() {
    let mut tab = tab();
    ask_of(&mut tab, 'a', "https://a.example.org", 1);
    assert_eq!(number(&mut tab), Some(1));
    stop(&mut tab, 1);
    // The page goes to another name of its site by itself.
    tab.new_document('b');
    let again = ask_of(&mut tab, 'b', "https://b.example.org:8443", 2);
    assert_eq!(number(&mut tab), None);
    assert!(dropped(&again));
    // Another site is not stopped, and a page with no site is counted by itself.
    ask_of(&mut tab, 'b', "https://example.net", 3);
    assert_eq!(number(&mut tab), Some(3));
    ask_of(&mut tab, 'b', "null", 4);
    assert_eq!(number(&mut tab), Some(4));
}

/// A tab that shows `a`, whose site is stopped.
fn stopped_tab() -> Asks {
    let mut tab = tab();
    ask(&mut tab, 'a', 1);
    assert_eq!(number(&mut tab), Some(1));
    stop(&mut tab, 1);
    tab
}

/// Whether the site is still stopped in the document that the page makes next by itself.
fn stays_stopped(tab: &mut Asks) -> bool {
    tab.new_document('z');
    ask(tab, 'z', 9);
    number(tab).is_none()
}

#[test]
fn a_load_that_makes_no_document_does_not_start_the_counts_again() {
    let mut tab = stopped_tab();
    tab.leave(true);
    tab.no_document();
    assert!(stays_stopped(&mut tab));

    let mut tab = stopped_tab();
    tab.leave(true);
    // The person goes Back before anything came.
    tab.leave(false);
    assert!(stays_stopped(&mut tab));
}

#[test]
fn stopping_a_load_drops_what_the_coming_page_asked_for() {
    let mut tab = stopped_tab();
    tab.leave(true);
    let early = ask(&mut tab, 'b', 2);
    tab.stopped();
    assert!(dropped(&early));
    assert!(stays_stopped(&mut tab));
}
