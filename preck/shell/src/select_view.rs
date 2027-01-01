// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Draws the drop-down list of a `<select>` (`docs/design/ux/select.md`), from the data of
//! [`crate::select`], with the card and the rows of the window's menus.
//!
//! All rows are of one height, so only those in sight are built: a page may give a list
//! thousands of entries.

use iced::advanced::widget::Id;
use iced::widget::{Space, button, column, container, mouse_area, row, scrollable, text};
use iced::{Element, Fill, Length, Padding};

use crate::access::{Part, State};
use crate::icons::{Icon, Picture};
use crate::paint::Paint;
use crate::select::{List, Measures, Place, Row};
use crate::{look, tap};

/// The ids that the survey finds the parts by.
pub const LIST_ID: &str = "select-list";
pub const SCROLL_ID: &str = "select-scroll";

/// The narrowest and the widest list, in logical pixels.
const NARROWEST: f32 = 200.0;
const WIDEST: f32 = 480.0;
/// The narrowest menu of the right mouse button: its entries are whole in it.
const NARROWEST_MENU: f32 = 270.0;
/// Rows that are built beyond those in sight.
const SPARE_ROWS: usize = 4;

/// The id of an option.
pub fn option_id(option: usize) -> Id {
    Id::from(format!("select-option-{option}"))
}

/// The id of the words of a group, by the group's place among the groups.
pub fn group_id(group: usize) -> Id {
    Id::from(format!("select-group-{group}"))
}

/// The room of the card round its rows, above and below together.
const FRAME: f32 = 2.0 * look::MENU_PADDING;

/// Where the list stands in a page area of this size, for a `<select>` at `anchor`.
pub fn place(list: &List, anchor: Place, area_width: f32, area_height: f32) -> Place {
    crate::select::place(
        anchor,
        list.rows.len().max(1) as f32 * look::MENU_ROW + FRAME,
        Measures {
            area_width,
            area_height,
            margin: look::GAP,
            narrowest: if list.menu { NARROWEST_MENU } else { NARROWEST },
            widest: WIDEST,
            least_height: 3.0 * look::MENU_ROW + FRAME,
        },
    )
}

/// How far a list of this height must be scrolled, from `now`, for the row of this number to
/// be in sight.
pub fn scrolled_to(now: f32, row: usize, rows: usize, height: f32) -> f32 {
    let seen = (height - FRAME).max(0.0);
    let top = row as f32 * look::MENU_ROW;
    let furthest = (rows as f32 * look::MENU_ROW - seen).max(0.0);
    now.max(top + look::MENU_ROW - seen)
        .min(top)
        .clamp(0.0, furthest)
}

/// The messages of the list.
pub struct Handlers<M, P, S> {
    pub press: P,
    pub scrolled: S,
    /// A press on the list that is on no entry: it reaches nothing under the list.
    pub inside: M,
    /// A press or a turn of the wheel on the page beside the list.
    pub outside: M,
}

/// A row that is a heading, or an option with its mark.
fn line<'a, M: Clone + 'static>(
    paint: Paint,
    list: &List,
    row_of: &Row,
    scale: f32,
    group: usize,
    press: &impl Fn(usize) -> M,
) -> Element<'a, M> {
    let words = |words: &str| {
        container(
            text(words.to_owned())
                .size(look::TEXT)
                .wrapping(text::Wrapping::None),
        )
        .width(Fill)
        .center_y(Fill)
        .clip(true)
    };
    match row_of {
        Row::Heading(label) => container(words(label))
            .height(look::MENU_ROW)
            .padding([0.0, look::MENU_ROW_SIDE])
            .style(paint.quiet(true))
            .id(group_id(group))
            .into(),
        Row::Option {
            index,
            label,
            enabled,
            grouped,
        } => {
            let mark: Element<'a, M> = if list.chosen.contains(index) {
                Picture::new(Icon::Tick, look::ICON_TICK, scale).into()
            } else {
                Space::new().into()
            };
            // A menu has nothing to mark, so no room for a mark.
            let face = if list.menu {
                row![words(label)]
            } else {
                row![
                    container(mark)
                        .width(Length::Fixed(look::ICON_TICK))
                        .center_y(Fill),
                    words(label),
                ]
                .spacing(look::MENU_ROW_GAP)
            };
            let indent = if *grouped { look::MENU_ROW_SIDE } else { 0.0 };
            let lit = list.current == Some(*index);
            let entry = container(
                button(container(face).style(paint.zoom_row(*enabled)))
                    .width(Fill)
                    .height(look::MENU_ROW)
                    .padding(Padding {
                        left: look::MENU_ROW_SIDE + indent,
                        right: look::MENU_ROW_SIDE,
                        ..Padding::ZERO
                    })
                    .on_press_maybe(enabled.then(|| press(*index)))
                    .style(paint.suggestion_row(lit, lit)),
            )
            .id(option_id(*index));
            if !list.rules.contains(index) {
                return entry.into();
            }
            // The line is drawn over the top of the row, so that all rows stay of one height.
            iced::widget::stack![
                entry,
                container(
                    container(Space::new())
                        .width(Fill)
                        .height(look::EDGE_WIDTH)
                        .style(paint.rule()),
                )
                .padding([0.0, look::MENU_ROW_SIDE]),
            ]
            .into()
        },
    }
}

/// The list at `place` over the page area, scrolled by `offset`, and under it what takes a
/// press beside it.
pub fn layer<'a, M, P, S>(
    paint: Paint,
    list: &List,
    place: Place,
    offset: f32,
    scale: f32,
    handlers: Handlers<M, P, S>,
) -> Element<'a, M>
where
    M: Clone + 'static,
    P: Fn(usize) -> M,
    S: Fn(f32) -> M + 'a,
{
    let count = list.rows.len();
    let first = ((offset / look::MENU_ROW) as usize)
        .saturating_sub(SPARE_ROWS)
        .min(count);
    let last = (first + (place.height / look::MENU_ROW) as usize + 2 * SPARE_ROWS + 1).min(count);
    let mut body =
        column![Space::new().height(Length::Fixed(first as f32 * look::MENU_ROW))].width(Fill);
    // The number of the next group: those above the rows that are built are counted.
    let mut group = headings(&list.rows[..first]);
    for row_of in &list.rows[first..last] {
        body = body.push(line(paint, list, row_of, scale, group, &handlers.press));
        group += usize::from(matches!(row_of, Row::Heading(_)));
    }
    body = body.push(Space::new().height(Length::Fixed((count - last) as f32 * look::MENU_ROW)));

    let bar_width = look::MENU_PADDING - 2.0 * look::EDGE_WIDTH;
    let bar = scrollable::Scrollbar::new()
        .width(bar_width)
        .scroller_width(bar_width)
        .margin(look::EDGE_WIDTH);
    let scrolled = handlers.scrolled;
    let card = container(
        scrollable(tap::area(
            container(body).padding(Padding::ZERO.right(look::MENU_PADDING)),
            None,
        ))
        .direction(scrollable::Direction::Vertical(bar))
        .id(Id::new(SCROLL_ID))
        .on_scroll(move |viewport| scrolled(viewport.absolute_offset().y))
        .height(Fill),
    )
    .id(Id::new(LIST_ID))
    .padding(Padding::new(look::MENU_PADDING).right(0.0))
    .width(Length::Fixed(place.width))
    .height(Length::Fixed(place.height))
    .style(paint.menu());
    // The wheel that the list itself does not use stays with it, so that it does not close it.
    let inside = handlers.inside;
    let turned = inside.clone();
    let card = mouse_area(card)
        .on_press(inside.clone())
        .on_right_press(inside.clone())
        .on_middle_press(inside)
        .on_scroll(move |_| turned.clone());

    let outside = handlers.outside;
    let turned = outside.clone();
    let beside = mouse_area(container(Space::new()).width(Fill).height(Fill))
        .on_press(outside.clone())
        .on_right_press(outside.clone())
        .on_middle_press(outside)
        .on_scroll(move |_| turned.clone())
        .interaction(iced::mouse::Interaction::Idle);
    iced::widget::stack![
        beside,
        container(card).padding(Padding {
            left: place.x,
            top: place.y,
            ..Padding::ZERO
        }),
    ]
    .into()
}

fn headings(rows: &[Row]) -> usize {
    rows.iter()
        .filter(|row| matches!(row, Row::Heading(_)))
        .count()
}

/// The parts whose place is asked for, each with the id it has in Iced: also the entries that
/// cannot be chosen and the words of the groups, which a screen reader shows the place of too.
pub fn wanted(state: &State) -> Vec<(Id, Part)> {
    let Some(list) = &state.select else {
        return Vec::new();
    };
    std::iter::once((Id::new(LIST_ID), Part::SelectList))
        .chain(list.rows.iter().filter_map(|row| match row {
            Row::Option { index, .. } => Some((option_id(*index), Part::SelectOption(*index))),
            Row::Heading(_) => None,
        }))
        .chain((0..headings(&list.rows)).map(|group| (group_id(group), Part::SelectGroup(group))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_of_disabled_entries_and_of_group_words_are_asked_for() {
        let choice = |disabled| crate::select::Choice {
            label: "a".to_owned(),
            disabled,
        };
        let group = crate::select::Group {
            label: Some("Fruit".to_owned()),
            options: vec![choice(false), choice(true)],
        };
        let list = List::new(&[group], &[0], false);
        let state = State {
            select: Some(list),
            ..State::default()
        };
        let parts: Vec<Part> = wanted(&state).into_iter().map(|(_, part)| part).collect();
        assert_eq!(
            parts,
            [
                Part::SelectList,
                Part::SelectOption(0),
                Part::SelectOption(1),
                Part::SelectGroup(0)
            ]
        );
    }

    #[test]
    fn the_list_is_scrolled_only_as_far_as_the_row_needs() {
        let height = 3.0 * look::MENU_ROW + FRAME;
        // In sight already.
        assert_eq!(scrolled_to(0.0, 2, 10, height), 0.0);
        // Below: it comes to the bottom. Above: it comes to the top.
        assert_eq!(scrolled_to(0.0, 5, 10, height), 3.0 * look::MENU_ROW);
        assert_eq!(
            scrolled_to(5.0 * look::MENU_ROW, 1, 10, height),
            look::MENU_ROW
        );
        // Never past the end.
        assert_eq!(
            scrolled_to(99.0 * look::MENU_ROW, 9, 10, height),
            7.0 * look::MENU_ROW
        );
    }
}
