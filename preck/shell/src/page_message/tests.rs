// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::*;

fn shown(kind: Kind, offer: bool) -> Shown {
    Shown {
        number: 1,
        kind,
        heading: String::new(),
        text: String::new(),
        value: String::new(),
        offer,
        ticked: false,
    }
}

#[test]
fn each_call_has_its_controls_and_the_keyboard_starts_on_the_one_that_is_used() {
    let alert = shown(Kind::Alert, false);
    assert_eq!(alert.stops(), [Stop::Accept]);
    assert_eq!(alert.first(), Stop::Accept);
    let confirm = shown(Kind::Confirm, false);
    assert_eq!(confirm.stops(), [Stop::Cancel, Stop::Accept]);
    assert_eq!(confirm.first(), Stop::Accept);
    let prompt = shown(Kind::Prompt, true);
    assert_eq!(
        prompt.stops(),
        [Stop::Field, Stop::Tick, Stop::Cancel, Stop::Accept]
    );
    assert_eq!(prompt.first(), Stop::Field);
}

#[test]
fn escape_cancels_and_enter_presses_what_has_the_keyboard() {
    let prompt = shown(Kind::Prompt, true);
    for stop in prompt.stops() {
        assert_eq!(
            prompt.press(stop, Key::Escape),
            Some(Pressed::Answer(false))
        );
    }
    assert_eq!(
        prompt.press(Stop::Field, Key::Enter),
        Some(Pressed::Answer(true))
    );
    assert_eq!(
        prompt.press(Stop::Cancel, Key::Enter),
        Some(Pressed::Answer(false))
    );
    assert_eq!(prompt.press(Stop::Tick, Key::Enter), Some(Pressed::Tick));
    assert_eq!(prompt.press(Stop::Tick, Key::Space), Some(Pressed::Tick));
    assert_eq!(
        prompt.press(Stop::Accept, Key::Space),
        Some(Pressed::Answer(true))
    );
    assert_eq!(
        prompt.press(Stop::Cancel, Key::Space),
        Some(Pressed::Answer(false))
    );
    // A space and a letter are typed into the field.
    assert_eq!(prompt.press(Stop::Field, Key::Space), None);
    assert_eq!(prompt.press(Stop::Field, Key::Char('a')), None);
}

#[test]
fn the_heading_names_the_site_and_keeps_the_end_of_a_long_name() {
    assert_eq!(heading("https://example.org"), "example.org says");
    assert_eq!(heading("http://example.org:8080"), "example.org:8080 says");
    assert_eq!(heading("null"), strings::MESSAGE_FROM_PAGE);
    assert_eq!(heading("file://"), strings::MESSAGE_FROM_PAGE);
    let long = format!("https://{}.example.org", "bank.com.".repeat(20));
    let heading = heading(&long);
    assert!(heading.starts_with('\u{2026}'), "{heading}");
    assert!(heading.ends_with(".example.org says"), "{heading}");
    assert!(heading.chars().count() <= 64 + 6);
}

#[test]
fn a_page_cannot_turn_the_writing_round_or_hide_in_control_characters() {
    assert_eq!(clean("a\u{202e}b\u{2066}c", 10), "abc");
    assert_eq!(clean("a\r\tb\nc\u{0}", 10), "a  b\nc ");
    assert_eq!(clean("abcde", 5), "abcde");
    assert_eq!(clean("abcdef", 5), "abcde\u{2026}");
}

#[test]
fn what_is_typed_goes_as_it_is_and_a_default_is_cut_with_no_mark() {
    assert_eq!(typed("a\tb\u{202e}"), "a\tb\u{202e}");
    let long = "x".repeat(LONGEST_VALUE + 1);
    assert_eq!(typed(&long), long[1..]);
    assert_eq!(field(&long), long[1..]);
    assert_eq!(field("a\tb\u{202e}"), "a b");
    // An unchanged default is not sent back in the field's form.
    assert_eq!(changed("a b", "a\tb"), None);
    assert_eq!(changed(&long[1..], &long), None);
    assert_eq!(changed("a  b", "a\tb"), Some("a  b"));
}

#[test]
fn from_the_second_box_of_a_site_it_can_be_stopped() {
    let mut record = Record::default();
    assert_eq!(record.admit("https://a.example"), Some(false));
    assert_eq!(record.admit("https://a.example"), Some(true));
    // Each site is counted by itself.
    assert_eq!(record.admit("https://b.example"), Some(false));
    record.stop("https://a.example");
    assert_eq!(record.admit("https://a.example"), None);
    assert_eq!(record.admit("https://b.example"), Some(true));
    record.forget();
    assert_eq!(record.admit("https://a.example"), Some(false));
}

#[test]
fn the_box_of_a_colour_field_offers_colours_and_takes_a_typed_one() {
    let mut colour = colour_box(1, "#336699");
    let stops = colour.stops();
    assert_eq!(stops.len(), SWATCHES.len() + 3);
    assert_eq!(stops[0], Stop::Swatch(0));
    assert_eq!(
        stops[SWATCHES.len()..],
        [Stop::Field, Stop::Cancel, Stop::Accept]
    );
    assert_eq!(colour.first(), Stop::Field);
    assert_eq!(
        colour.press(Stop::Swatch(4), Key::Space),
        Some(Pressed::Swatch(4))
    );
    assert_eq!(
        colour.press(Stop::Swatch(4), Key::Enter),
        Some(Pressed::Swatch(4))
    );
    assert_eq!(
        colour.press(Stop::Swatch(4), Key::Escape),
        Some(Pressed::Answer(false))
    );
    assert!(colour.can_accept());
    colour.value = "#33669".to_owned();
    assert!(!colour.can_accept());
    // A message has nothing to check.
    assert!(shown(Kind::Prompt, false).can_accept());
}

#[test]
fn a_colour_is_six_digits() {
    assert_eq!(colour_of("#a1B2c3"), Some([0xa1, 0xb2, 0xc3]));
    assert_eq!(colour_of(" 000000 "), Some([0, 0, 0]));
    for text in [
        "", "#fff", "#1234567", "##123456", "#12345g", "+12345", "red",
    ] {
        assert_eq!(colour_of(text), None, "{text}");
    }
    assert_eq!(colour_text([1, 2, 255]), "#0102ff");
}
