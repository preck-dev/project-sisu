// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::*;

fn choice(label: &str, disabled: bool) -> Choice {
    Choice {
        label: label.to_owned(),
        disabled,
    }
}

/// "Apple", "Banana" (cannot be chosen), then the group "More": "Blueberry", "Cherry".
fn fruit(selected: &[usize], multiple: bool) -> List {
    List::new(
        &[
            Group {
                label: None,
                options: vec![choice("Apple", false), choice("Banana", true)],
            },
            Group {
                label: Some("More".to_owned()),
                options: vec![choice("Blueberry", false), choice("Cherry", false)],
            },
        ],
        selected,
        multiple,
    )
}

fn press(list: &mut List, key: Key) -> Option<Outcome> {
    list.key(key, Instant::now())
}

#[test]
fn a_group_has_a_heading_and_its_options_keep_their_numbers() {
    let list = fruit(&[3], false);
    assert_eq!(list.rows.len(), 5);
    assert_eq!(list.rows[2], Row::Heading("More".to_owned()));
    assert_eq!(list.row_of(2), Some(3));
    assert_eq!(list.current, Some(3));
}

#[test]
fn a_list_with_no_choice_starts_on_the_first_entry_that_can_be_chosen() {
    assert_eq!(fruit(&[], false).current, Some(0));
    // A chosen entry that cannot be chosen is not where the keys start.
    assert_eq!(fruit(&[1], false).current, Some(0));
}

#[test]
fn the_arrows_skip_what_cannot_be_chosen_and_stop_at_the_ends() {
    let mut list = fruit(&[], false);
    press(&mut list, Key::Down);
    assert_eq!(list.current, Some(2));
    press(&mut list, Key::Down);
    press(&mut list, Key::Down);
    assert_eq!(list.current, Some(3));
    press(&mut list, Key::Up);
    press(&mut list, Key::Up);
    press(&mut list, Key::Up);
    assert_eq!(list.current, Some(0));
    press(&mut list, Key::End);
    assert_eq!(list.current, Some(3));
    press(&mut list, Key::Home);
    assert_eq!(list.current, Some(0));
    press(&mut list, Key::PageDown);
    assert_eq!(list.current, Some(3));
    press(&mut list, Key::PageUp);
    assert_eq!(list.current, Some(0));
}

#[test]
fn enter_tab_and_space_take_the_entry_and_escape_leaves_the_choice() {
    for key in [Key::Enter, Key::Tab, Key::Space] {
        let mut list = fruit(&[0], false);
        press(&mut list, Key::Down);
        assert_eq!(press(&mut list, key), Some(Outcome::Choose(vec![2])));
    }
    let mut list = fruit(&[0], false);
    press(&mut list, Key::Down);
    assert_eq!(press(&mut list, Key::Escape), Some(Outcome::Cancel));
    assert_eq!(list.leave(), Outcome::Cancel);
    assert_eq!(press(&mut list, Key::F5), None);
}

#[test]
fn letters_go_to_the_entry_that_begins_with_them() {
    let mut list = fruit(&[], false);
    let start = Instant::now();
    // "b" skips "Banana", which cannot be chosen.
    list.key(Key::Char('b'), start);
    assert_eq!(list.current, Some(2));
    // A word: "bl" stays.
    list.key(Key::Char('l'), start);
    assert_eq!(list.current, Some(2));
    // After a pause a new word begins.
    list.key(Key::Char('c'), start + Duration::from_secs(2));
    assert_eq!(list.current, Some(3));
    list.key(Key::Char('a'), start + Duration::from_secs(4));
    assert_eq!(list.current, Some(0));
    // No entry begins so: the place stays.
    list.key(Key::Char('z'), start + Duration::from_secs(6));
    assert_eq!(list.current, Some(0));
}

#[test]
fn one_letter_again_goes_to_the_next_entry_with_it() {
    let options = ["Sweden", "Spain", "Norway"];
    let mut list = List::new(
        &[Group {
            label: None,
            options: options.iter().map(|name| choice(name, false)).collect(),
        }],
        &[],
        false,
    );
    press(&mut list, Key::Char('s'));
    assert_eq!(list.current, Some(1));
    press(&mut list, Key::Char('s'));
    assert_eq!(list.current, Some(0));
}

#[test]
fn a_space_inside_a_typed_word_is_a_letter_of_it() {
    let options = ["Norway", "New York", "New Zealand"];
    let mut list = List::new(
        &[Group {
            label: None,
            options: options.iter().map(|name| choice(name, false)).collect(),
        }],
        &[],
        false,
    );
    let now = Instant::now();
    for letter in "new".chars() {
        list.key(Key::Char(letter), now);
    }
    // The space takes no entry: the list stays and the word goes on.
    assert_eq!(list.key(Key::Space, now), Some(Outcome::Stay));
    list.key(Key::Char('z'), now);
    assert_eq!(list.current, Some(2));
}

#[test]
fn a_list_of_several_marks_entries_and_keeps_them() {
    let mut list = fruit(&[0], true);
    assert_eq!(list.press(2), Outcome::Stay);
    assert_eq!(list.press(1), Outcome::Stay);
    press(&mut list, Key::Down);
    assert_eq!(press(&mut list, Key::Space), Some(Outcome::Stay));
    assert_eq!(list.chosen.iter().copied().collect::<Vec<_>>(), [0, 2, 3]);
    assert_eq!(list.press(0), Outcome::Stay);
    assert_eq!(list.leave(), Outcome::Choose(vec![2, 3]));
    assert_eq!(
        press(&mut list, Key::Enter),
        Some(Outcome::Choose(vec![2, 3]))
    );
    assert_eq!(press(&mut list, Key::Escape), Some(Outcome::Cancel));
}

#[test]
fn a_list_left_untouched_changes_nothing_whatever_numbers_the_page_named() {
    // `fruit` has four options.
    for named in [&[99][..], &[0, 0], &[3, 0, 3, 4]] {
        let mut list = fruit(named, true);
        let Outcome::Choose(chosen) = list.leave() else {
            panic!("a list of several keeps what is marked");
        };
        assert!(!changes(named, &chosen, 4), "{named:?}");

        list.press(2);
        let Outcome::Choose(chosen) = list.leave() else {
            panic!("a list of several keeps what is marked");
        };
        assert!(changes(named, &chosen, 4), "{named:?}");
    }
}

#[test]
fn a_press_on_a_list_of_one_takes_the_entry_unless_it_cannot_be_chosen() {
    let mut list = fruit(&[], false);
    assert_eq!(list.press(1), Outcome::Stay);
    assert_eq!(list.press(9), Outcome::Stay);
    assert_eq!(list.press(3), Outcome::Choose(vec![3]));
}

#[test]
fn the_words_of_a_page_are_one_line_of_a_limited_length() {
    let list = List::new(
        &[Group {
            label: None,
            options: vec![choice(&format!("a\nb{}", "c".repeat(1000)), false)],
        }],
        &[],
        false,
    );
    let Row::Option { label, .. } = &list.rows[0] else {
        panic!("an option");
    };
    assert!(label.starts_with("a bc"));
    assert_eq!(label.chars().count(), LABEL_LIMIT);
}

const MEASURES: Measures = Measures {
    area_width: 800.0,
    area_height: 600.0,
    margin: 6.0,
    narrowest: 200.0,
    widest: 480.0,
    least_height: 100.0,
};

fn anchor(x: f32, y: f32, width: f32) -> Place {
    Place {
        x,
        y,
        width,
        height: 30.0,
    }
}

#[test]
fn the_list_stands_under_its_control_or_over_it() {
    let at = place(anchor(100.0, 100.0, 300.0), 200.0, MEASURES);
    assert_eq!(
        (at.x, at.y, at.width, at.height),
        (100.0, 130.0, 300.0, 200.0)
    );
    let at = place(anchor(100.0, 500.0, 300.0), 200.0, MEASURES);
    assert_eq!((at.y, at.height), (300.0, 200.0));
    // Longer than either side: the larger one, and it scrolls.
    let at = place(anchor(100.0, 200.0, 300.0), 2000.0, MEASURES);
    assert_eq!((at.y, at.height), (230.0, 364.0));
}

#[test]
fn the_list_never_leaves_the_page_area() {
    for y in [-500.0, -10.0, 0.0, 300.0, 590.0, 2000.0] {
        for x in [-500.0, 0.0, 700.0, 2000.0] {
            for height in [40.0, 400.0, 5000.0] {
                for width in [10.0, 300.0, 4000.0] {
                    let at = place(anchor(x, y, width), height, MEASURES);
                    assert!(at.x >= 6.0 && at.x + at.width <= 794.0, "{at:?}");
                    assert!(at.y >= 6.0 && at.y + at.height <= 594.0, "{at:?}");
                    assert!((200.0..=480.0).contains(&at.width), "{at:?}");
                }
            }
        }
    }
}

#[test]
fn a_page_area_too_low_for_a_side_has_the_list_over_the_control() {
    let low = Measures {
        area_height: 150.0,
        ..MEASURES
    };
    let at = place(anchor(100.0, 60.0, 300.0), 2000.0, low);
    assert_eq!((at.y, at.height), (6.0, 138.0));
}
