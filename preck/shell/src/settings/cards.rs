// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which items of `describe.rs` stand together on the page (rule EL2 of
//! `docs/design/ux/settings.md`): a card holds the rows under one heading, and a row holds one
//! setting with its sentence, its lines and its control. The list of items is not changed, so
//! the accessibility tree and the order of reading are as they were.

use std::ops::Range;

use super::describe::{Item, Kind, Region};
use super::page::Stop;

/// A part of the category, by the places of its items in the list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Block {
    /// A heading, or a line that belongs to no setting.
    Alone(usize),
    /// A card: one range of items for each of its rows.
    Card(Vec<Range<usize>>),
}

/// Whether an item stands outside the cards.
fn alone(item: &Item) -> bool {
    match item.kind {
        Kind::ModeGroup => true,
        // A line of the page.
        Kind::Status => item.depth == 1,
        Kind::Heading(_) => item.depth == 1,
        // "Put all settings back", "Undo" and the button under the results of a search.
        Kind::Button => matches!(
            item.stop,
            Some(Stop::PutAllBack | Stop::Undo | Stop::FoundButton)
        ),
        _ => false,
    }
}

/// Whether the button of an item is a row of its own: it is drawn as the chevron at the end of
/// the row, and the whole row can be pressed.
pub fn opens(item: &Item) -> bool {
    item.kind == Kind::Button && item.depth == 1 && matches!(item.stop, Some(Stop::Thing(_)))
}

/// The item that a press anywhere on a row acts on, when nothing in the row took it: the
/// chevron of a row that opens a page, the switch of a setting, or a mode. A row that holds a
/// list or a field has none.
pub fn taps(row: &[Item]) -> Option<&Item> {
    // The row of a search engine takes a press on its head alone, so that one on its details
    // chooses nothing.
    if stacked(row) || of_engine(row) {
        return None;
    }
    row.iter()
        .find(|item| opens(item) || matches!(item.kind, Kind::Switch { .. } | Kind::Mode { .. }))
}

/// Whether a row is that of a search engine, which is drawn as one widget.
pub fn of_engine(row: &[Item]) -> bool {
    row.iter()
        .any(|item| matches!(item.stop, Some(Stop::Details(_))))
}

/// Whether a row begins with a line of text that names its setting. A line that is a stop of the
/// keyboard (the version) is said by itself.
pub fn named_by_text(row: &[Item]) -> bool {
    row.len() > 1 && row[0].depth == 1 && row[0].kind == Kind::Text && row[0].stop.is_none()
}

/// The name in such a line, and what stands with it (the folder, the place), which the line
/// keeps apart by two spaces.
pub fn name_and_rest(line: &str) -> (&str, Option<&str>) {
    match line.split_once("  ") {
        Some((name, rest)) => (name, Some(rest)),
        None => (line, None),
    }
}

/// The places in a row of what stands on one line: the mark "Changed by you", with "Put back"
/// right after it, and the setting's sentence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PutBackLine {
    pub sentence: Option<usize>,
    pub mark: usize,
}

/// Where the mark of a changed setting stands in its row, and the sentence that it stands
/// beside: the last line of text under the name before the mark. A command of the keys has a
/// mark too, but no button of this kind.
pub fn put_back_line(row: &[Item]) -> Option<PutBackLine> {
    let button = row
        .iter()
        .position(|item| matches!(item.stop, Some(Stop::PutBack(_))))?;
    let mark = button.checked_sub(1)?;
    let sentence = row[..mark]
        .iter()
        .rposition(|item| item.kind == Kind::Text && item.depth > 1);
    Some(PutBackLine { sentence, mark })
}

/// Whether what a row holds stands under one another: a list and its entries, or a field.
pub fn stacked(row: &[Item]) -> bool {
    row.iter()
        .any(|item| matches!(item.kind, Kind::List | Kind::Row | Kind::Field))
}

/// The parts of the category (the items of `Region::Main`), in their order. A setting begins at
/// an item of depth one, and what is deeper belongs to it. A question is not put on cards: its
/// items are each on their own.
pub fn blocks(items: &[Item]) -> Vec<Block> {
    let main = items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.region == Region::Main);
    let question = items.iter().any(|item| item.kind == Kind::Dialog);
    let mut blocks: Vec<Block> = Vec::new();
    // Whether the last block is a card that the next row may join.
    let mut open = false;
    for (index, item) in main {
        if question || alone(item) {
            blocks.push(Block::Alone(index));
            open = false;
            continue;
        }
        match blocks.last_mut() {
            Some(Block::Card(rows)) if open => match rows.last_mut() {
                // What is said of all the choices of a group (the palette's sentence and its
                // mark, the lines after a switch of the mode) is not of the last one: it has a
                // row of its own below them.
                Some(row)
                    if matches!(item.stop, Some(Stop::Details(_) | Stop::Policy(_))) ||
                        item.depth > 1 &&
                            !matches!(item.kind, Kind::Mode { .. }) &&
                            !matches!(items[row.start].kind, Kind::Mode { .. }) =>
                {
                    row.end = index + 1
                },
                _ => rows.push(index..index + 1),
            },
            _ => {
                #[allow(clippy::single_range_in_vec_init)]
                let first_row = vec![index..index + 1];
                blocks.push(Block::Card(first_row));
                open = true;
            },
        }
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::describe::{Act, describe};
    use crate::settings::keys::Keymap;
    use crate::settings::page::{Facts, Key, OpenAt, Page};
    use crate::settings::profile::{Context, Profile};
    use crate::settings::tree::{Cat, Mode};
    use crate::strings::settings as words;

    fn item(depth: u8, region: Region, kind: Kind) -> Item {
        Item {
            depth,
            region,
            kind,
            name: String::new(),
            label: String::new(),
            description: Vec::new(),
            value: String::new(),
            stop: None,
            inside: None,
            act: Act::None,
            place: None,
            changed: false,
            fixed: false,
            disabled: false,
        }
    }

    fn main(depth: u8, kind: Kind) -> Item {
        item(depth, Region::Main, kind)
    }

    #[test]
    fn a_card_has_a_row_for_each_setting_and_ends_at_a_heading() {
        let items = [
            item(1, Region::Top, Kind::Search),
            main(1, Kind::Heading(2)),
            main(1, Kind::Switch { on: true }),
            main(2, Kind::Text),
            main(2, Kind::Status),
            main(1, Kind::Choice { open: false }),
            main(2, Kind::Button),
            main(1, Kind::Heading(3)),
            main(1, Kind::Text),
        ];
        assert_eq!(
            blocks(&items),
            [
                Block::Alone(1),
                Block::Card(vec![2..5, 5..7]),
                Block::Alone(7),
                Block::Card(std::iter::once(8..9).collect()),
            ]
        );
    }

    #[test]
    fn a_status_of_the_page_stands_outside_the_cards() {
        let items = [
            main(1, Kind::Switch { on: false }),
            main(1, Kind::Status),
            main(1, Kind::Switch { on: false }),
        ];
        assert_eq!(
            blocks(&items),
            [
                Block::Card(std::iter::once(0..1).collect()),
                Block::Alone(1),
                Block::Card(std::iter::once(2..3).collect()),
            ]
        );
    }

    #[test]
    fn each_mode_has_a_row_and_what_is_said_after_has_one_below_them() {
        let mode = Kind::Mode {
            chosen: false,
            moved: false,
        };
        let items = [
            main(1, Kind::ModeGroup),
            main(2, mode),
            main(2, mode),
            main(2, Kind::Status),
            main(2, Kind::Status),
            main(2, Kind::Status),
            main(1, Kind::Switch { on: true }),
        ];
        assert_eq!(
            blocks(&items),
            [Block::Alone(0), Block::Card(vec![1..2, 2..3, 3..6, 6..7])]
        );
    }

    #[test]
    fn both_lines_after_a_switch_of_the_mode_stand_in_the_card_of_the_modes() {
        let context = Context::model();
        let profile = Profile::new(&context).in_mode(Mode::PrivacyFirst);
        let mut page = Page::open(
            context,
            Keymap::model(),
            profile,
            Facts::default(),
            OpenAt::ChangeMode,
        );
        page.press(Key::Up);
        page.press(Key::Space);
        let items = describe(&page);
        let cards = cards(&items);
        let card = cards
            .iter()
            .find(|card| matches!(items[card[0].start].kind, Kind::Mode { .. }))
            .expect("the card of the modes");
        assert_eq!(card.len(), 3, "two modes and what is said of them");
        let said: Vec<&str> = items[card[2].clone()]
            .iter()
            .map(|item| item.name.as_str())
            .collect();
        assert_eq!(said, [words::MODE_UF_ON, words::MODE_PAGES]);
    }

    /// The Appearance page with this palette chosen.
    fn appearance(palette: &str) -> Vec<Item> {
        let context = Context::model();
        let profile = Profile::new(&context).with_own(&[("appearance.palette", palette)]);
        let mut page = Page::open(
            context,
            Keymap::model(),
            profile,
            Facts::default(),
            OpenAt::Menu,
        );
        page.show_category(Cat::Appearance);
        describe(&page)
    }

    fn cards(items: &[Item]) -> Vec<Vec<Range<usize>>> {
        blocks(items)
            .into_iter()
            .filter_map(|block| match block {
                Block::Card(rows) => Some(rows),
                Block::Alone(_) => None,
            })
            .collect()
    }

    #[test]
    fn the_palettes_own_lines_have_a_row_below_the_last_palette() {
        for palette in ["fjord", "birch"] {
            let items = appearance(palette);
            let card = &cards(&items)[0];
            assert_eq!(
                card.len(),
                5,
                "{palette}: four palettes and what is said of them"
            );
            let kaamos = &items[card[3].clone()];
            assert_eq!(kaamos.len(), 1, "{palette}");
            assert_eq!(kaamos[0].name, words::PALETTE_KAAMOS);
            let footer = &items[card[4].clone()];
            assert_eq!(footer[0].name, words::PALETTE_SAYS);
            assert!(!named_by_text(footer), "a sentence is no name");
            assert_eq!(
                footer.iter().any(|item| item.name == words::CHANGED_MARK),
                palette != "fjord",
            );
        }
    }

    #[test]
    fn light_or_dark_and_the_text_size_have_their_own_heading_and_card() {
        let items = appearance("fjord");
        let heading = items
            .iter()
            .position(|item| item.name == words::COLOURS_AND_TEXT)
            .expect("the heading");
        assert_eq!(items[heading].kind, Kind::Heading(3));
        let second = &cards(&items)[1];
        assert_eq!(second[0].start, heading + 1);
        assert_eq!(items[second[0].start].name, words::THEME_NAME);
        assert_eq!(items[second[1].start].name, words::TEXT_NAME);
    }

    #[test]
    fn a_row_with_a_list_or_a_field_is_not_in_two_columns() {
        for kind in [Kind::List, Kind::Row, Kind::Field] {
            assert!(stacked(&[main(1, Kind::Text), main(2, kind)]), "{kind:?}");
        }
        assert!(!stacked(&[
            main(1, Kind::Switch { on: true }),
            main(2, Kind::Text),
            main(2, Kind::Button),
        ]));
    }

    #[test]
    fn the_button_that_puts_all_back_is_on_no_card() {
        for stop in [Stop::PutAllBack, Stop::Undo, Stop::FoundButton] {
            let mut button = main(1, Kind::Button);
            button.stop = Some(stop);
            let items = [main(1, Kind::Switch { on: true }), button];
            assert_eq!(
                blocks(&items),
                [
                    Block::Card(std::iter::once(0..1).collect()),
                    Block::Alone(1)
                ]
            );
        }
    }

    #[test]
    fn a_question_has_no_card() {
        let items = [
            main(1, Kind::Dialog),
            main(2, Kind::Text),
            main(2, Kind::Button),
        ];
        assert_eq!(
            blocks(&items),
            [Block::Alone(0), Block::Alone(1), Block::Alone(2)]
        );
    }

    #[test]
    fn a_line_of_text_that_heads_a_row_is_its_name() {
        let row = [main(1, Kind::Text), main(2, Kind::Button)];
        assert!(named_by_text(&row));
        assert!(!named_by_text(&row[..1]), "a line by itself");
        assert!(!named_by_text(&[
            main(1, Kind::Switch { on: true }),
            main(2, Kind::Text)
        ]));
        let mut version = main(1, Kind::Text);
        version.stop = Some(Stop::Thing("the version"));
        assert!(!named_by_text(&[version, main(2, Kind::Text)]));
        assert_eq!(
            name_and_rest("Your place  No place chosen"),
            ("Your place", Some("No place chosen"))
        );
        assert_eq!(name_and_rest("Search engine"), ("Search engine", None));
    }

    #[test]
    fn the_mark_stands_beside_the_last_sentence_under_the_name() {
        let mut button = main(2, Kind::Button);
        button.stop = Some(Stop::PutBack("x"));
        let switch = main(1, Kind::Switch { on: true });
        let text = main(2, Kind::Text);
        let row = [
            switch.clone(),
            text.clone(),
            main(2, Kind::Status),
            text.clone(),
            button.clone(),
        ];
        assert_eq!(
            put_back_line(&row),
            Some(PutBackLine {
                sentence: Some(1),
                mark: 3
            })
        );
        // The name of a row that begins with a line of text is no sentence.
        let named = [main(1, Kind::Text), text.clone(), button];
        assert_eq!(
            put_back_line(&named),
            Some(PutBackLine {
                sentence: None,
                mark: 1
            })
        );
        assert_eq!(put_back_line(&[switch, text]), None);
    }

    #[test]
    fn a_press_on_a_row_is_for_its_switch_its_mode_or_its_chevron() {
        let mode = Kind::Mode {
            chosen: false,
            moved: false,
        };
        let switch = Kind::Switch { on: true };
        for row in [
            vec![main(1, switch), main(2, Kind::Text)],
            vec![main(1, Kind::Text), main(2, switch)],
            vec![main(2, mode)],
        ] {
            let found = taps(&row).expect("an item");
            assert!(matches!(
                found.kind,
                Kind::Switch { .. } | Kind::Mode { .. }
            ));
        }
        let mut button = main(1, Kind::Button);
        button.stop = Some(Stop::Thing("clear data"));
        assert!(taps(std::slice::from_ref(&button)).is_some());
        assert!(taps(&[main(1, Kind::Choice { open: false })]).is_none());
        assert!(taps(&[main(1, switch), main(2, Kind::List)]).is_none());
    }

    #[test]
    fn only_the_button_of_a_setting_opens_with_its_whole_row() {
        let button = |depth, stop| {
            let mut button = main(depth, Kind::Button);
            button.stop = Some(stop);
            button
        };
        assert!(opens(&button(1, Stop::Thing("clear data"))));
        assert!(!opens(&button(2, Stop::Thing("clear data"))));
        assert!(!opens(&button(1, Stop::PutAllBack)));
        let mut switch = main(1, Kind::Switch { on: true });
        switch.stop = Some(Stop::Thing("downloads.ask"));
        assert!(!opens(&switch));
    }
}
