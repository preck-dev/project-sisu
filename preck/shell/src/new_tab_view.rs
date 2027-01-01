// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the new tab page is drawn (issue #2661): the drawn background, the row of tiles and the
//! cards. A narrow window wraps the tiles and puts the cards under one another; a low one
//! scrolls. Nothing here fetches anything.

use iced::widget::{
    Id, button, column, container, image, mouse_area, responsive, row, scrollable, stack, text,
    text_input,
};
use iced::{Background, Border, Center, Color, ContentFit, Element, Fill, Length, Theme, mouse};

use crate::access::{self, Part};
use crate::paint::Paint;
use crate::site_icon::SiteIcon;
use crate::sites::edit::{Control, Edit, Entry, Panel, Said};
use crate::sites::{MAX_PINNED, Refused, Tile};
use crate::{fonts, look, strings};

/// The width of a tile, the side of its square, and the height of both with the name.
const TILE: f32 = 84.0;
const SQUARE: f32 = 56.0;
const TILE_HEIGHT: f32 = 96.0;
/// A card's width beside the other, and its height with three closed pages.
const CARD: f32 = 360.0;
const CARD_HEIGHT: f32 = 156.0;
const CARD_RADIUS: f32 = 16.0;
/// Under this width the cards stand under one another.
const NARROW: f32 = 2.0 * CARD + 3.0 * MARGIN;
const MARGIN: f32 = 24.0;
/// The least room between the tiles and the cards.
const BETWEEN: f32 = 40.0;

const PAGE_ID: &str = "new-tab-page";
/// The part of the page that scrolls in a low window.
pub const SCROLL_ID: &str = "new-tab-scroll";

/// What the page shows.
pub struct NewTab<'a> {
    pub paint: Paint,
    pub private: bool,
    pub tiles: &'a [Tile],
    /// What was blocked in the last 7 days, if the card has something to say.
    pub blocked: Option<u64>,
    /// The names of the pages that were closed last, the last one first.
    pub closed: Vec<String>,
    /// The drawn background; `None` in high contrast and in a private window.
    pub backdrop: Option<image::Handle>,
    /// What is open under the tiles.
    pub edit: &'a Edit,
    /// The stops of the row and of what is under it (`Edit::controls`).
    pub controls: Vec<Control>,
    /// The stop that has the keyboard: those first, then the closed pages.
    pub focus: Option<usize>,
}

pub fn stop_id(index: usize) -> Id {
    Id::from(format!("new-tab-stop-{index}"))
}

/// The parts of the page whose place the accessibility tree reports. A stop is an `OursButton`,
/// as the stops of the report page are.
pub fn wanted(state: &access::State) -> Vec<(Id, Part)> {
    let mut parts = Vec::new();
    if let Some(page) = &state.start {
        parts.push((Id::new(PAGE_ID), Part::Ours));
        for index in 0..page.stops.len() + page.closed.len() {
            parts.push((stop_id(index), Part::OursButton(index)));
        }
    }
    parts
}

/// How many tiles stand side by side in a page of this width.
fn per_row(width: f32) -> usize {
    // A tile takes the room of its keyboard ring too.
    let slot = TILE + 2.0 * (look::RING_WIDTH + look::RING_GAP);
    (((width - 2.0 * MARGIN + look::GAP) / (slot + look::GAP)).floor() as usize).max(1)
}

/// The ring of the keyboard round a stop, there also without the focus so that nothing moves.
fn stop<'a, M: 'a>(
    paint: Paint,
    index: usize,
    body: impl Into<Element<'a, M>>,
    focus: Option<usize>,
) -> Element<'a, M> {
    container(
        container(body)
            .padding(look::RING_WIDTH + look::RING_GAP)
            .style(paint.ring(focus == Some(index))),
    )
    .id(stop_id(index))
    .into()
}

fn filled(colour: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(colour)),
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// A button with no face of its own until it is pointed at.
fn bare(paint: Paint, radius: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    let text = paint.colour(look::Role::Text);
    move |_, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then(|| Background::Color(Color { a: 0.08, ..text })),
        text_color: text,
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

fn icon<'a, M: 'a>(icon: &SiteIcon) -> Element<'a, M> {
    let pixels = &icon.0;
    let handle = pixels
        .handle
        .get_or_init(|| image::Handle::from_rgba(pixels.width, pixels.height, pixels.rgba.clone()));
    image(handle.clone())
        .width(SQUARE / 2.0)
        .height(SQUARE / 2.0)
        .into()
}

/// The name of a field of the form, for Iced's focus.
pub fn field_id(control: Control) -> Id {
    Id::new(if control == Control::Name {
        "new-tab-name"
    } else {
        "new-tab-address"
    })
}

/// The words of a control of the row, as it is drawn and as a screen reader says it.
pub fn label(control: Control, tiles: &[Tile]) -> &str {
    match control {
        Control::Tile(index) => tiles.get(index).map_or("", |tile| tile.name.as_str()),
        Control::Add => strings::ADD_SITE,
        Control::Entry(Entry::Pin) => strings::SITE_PIN,
        Control::Entry(Entry::Change) => strings::SITE_CHANGE,
        Control::Entry(Entry::MoveLeft) => strings::SITE_MOVE_LEFT,
        Control::Entry(Entry::MoveRight) => strings::SITE_MOVE_RIGHT,
        Control::Entry(Entry::Remove) => strings::SITE_REMOVE,
        Control::Entry(Entry::Close) => strings::SITE_CLOSE,
        Control::Name => strings::SITE_NAME,
        Control::Address => strings::SITE_ADDRESS,
        Control::Save => strings::SITE_SAVE,
        Control::Cancel => strings::SITE_CANCEL,
        Control::Undo => strings::SITE_UNDO,
    }
}

/// The line under the row: why the form was not saved, or what "Undo" would put back.
pub fn note(edit: &Edit) -> Option<String> {
    match (&edit.panel, &edit.removed) {
        (
            Some(Panel::Form {
                problem: Some(problem),
                ..
            }),
            _,
        ) => Some(
            match problem {
                Refused::Full => strings::SITES_FULL,
                Refused::Address => strings::SITE_BAD_ADDRESS,
                Refused::Twice => strings::SITE_TWICE,
            }
            .to_owned(),
        ),
        (None, Some((name, _))) => Some(format!("{name} {}", strings::SITE_REMOVED)),
        _ => None,
    }
}

/// A tile, or "Add a site": a square with the name under it.
fn square<'a, M: 'a>(face: Element<'a, M>, words: &'a str) -> iced::widget::Container<'a, M> {
    let square = container(face)
        .center_x(Length::Fixed(SQUARE))
        .center_y(Length::Fixed(SQUARE))
        .style(filled(Color::from_rgb8(0xe8, 0xe9, 0xeb), 14.0));
    let name = container(
        text(words)
            .size(look::SMALL_TEXT)
            .wrapping(text::Wrapping::None),
    )
    .width(Fill)
    .align_x(Center)
    .clip(true);
    container(column![square, name].spacing(look::GAP).align_x(Center))
        .width(TILE)
        .height(TILE_HEIGHT)
        .padding(look::LINE_GAP)
}

/// A tile is pressed, dragged and asked for its menu with the pointer: no button, which would
/// keep the press to itself.
fn tile<'a, M: Clone + 'a>(
    paint: Paint,
    tile: &'a Tile,
    index: usize,
    hovered: bool,
    send: fn(Said) -> M,
) -> Element<'a, M> {
    let face: Element<'a, M> = match &tile.icon {
        Some(picture) => icon(picture),
        None => {
            let [red, green, blue] = tile.colour();
            text(tile.letter().to_string())
                .size(look::HEADING)
                .font(fonts::BOLD)
                .color(Color::from_rgb8(red, green, blue))
                .into()
        },
    };
    let words = paint.colour(look::Role::Text);
    let ground = Color {
        a: if hovered { 0.08 } else { 0.0 },
        ..words
    };
    mouse_area(square(face, &tile.name).style(filled(ground, 12.0)))
        .on_press(send(Said::Down(index)))
        .on_release(send(Said::Up(index)))
        .on_enter(send(Said::Over(index)))
        .on_exit(send(Said::Left(index)))
        .on_right_press(send(Said::Menu(index)))
        .interaction(mouse::Interaction::Pointer)
        .into()
}

/// A button of what is open under the row.
fn choice<'a, M: Clone + 'a>(
    paint: Paint,
    control: Control,
    send: fn(Said) -> M,
) -> button::Button<'a, M> {
    button(text(label(control, &[])).size(look::TEXT))
        .padding([look::LINE_GAP, look::GAP])
        .style(paint.small_button())
        .on_press(send(Said::Press(control)))
}

/// The menu of a tile, the form, or the line with "Undo".
fn under_row<'a, M: Clone + 'a>(
    paint: Paint,
    plain: bool,
    edit: &'a Edit,
    tiles: &'a [Tile],
    controls: &[Control],
    focus: Option<usize>,
    send: fn(Said) -> M,
) -> Option<Element<'a, M>> {
    let at = |control: Control| {
        controls
            .iter()
            .position(|other| *other == control)
            .unwrap_or(usize::MAX)
    };
    let buttons = |wanted: &[Control]| {
        wanted
            .iter()
            .fold(row![].spacing(look::GAP), |line, control| {
                line.push(stop(
                    paint,
                    at(*control),
                    choice(paint, *control, send),
                    focus,
                ))
            })
            .wrap()
    };
    let said = note(edit).map(|words| text(words).size(look::SMALL_TEXT));
    let body = match &edit.panel {
        Some(Panel::Menu { address }) => {
            let name = tiles
                .iter()
                .find(|tile| tile.address == *address)
                .map_or("", |tile| tile.name.as_str());
            column![
                text(name).size(look::SMALL_TEXT).font(fonts::BOLD),
                buttons(controls),
            ]
        },
        Some(Panel::Form { name, address, .. }) => {
            let field = |control: Control, value: &'a str, said: fn(String) -> Said| {
                let field = text_input(label(control, &[]), value)
                    .id(field_id(control))
                    .on_input(move |typed| send(said(typed)))
                    .size(look::TEXT)
                    .padding(look::GAP)
                    .style(paint.field());
                column![
                    text(label(control, &[])).size(look::SMALL_TEXT),
                    stop(paint, at(control), field, focus),
                ]
            };
            column![
                field(Control::Name, name, Said::Name),
                field(Control::Address, address, Said::Address),
            ]
            .push(said)
            .push(buttons(&[Control::Save, Control::Cancel]))
        },
        None => column![
            row![
                said?,
                stop(
                    paint,
                    at(Control::Undo),
                    choice(paint, Control::Undo, send),
                    focus,
                ),
            ]
            .spacing(look::GAP)
            .align_y(Center)
        ],
    };
    let card = container(body.spacing(look::GAP))
        .padding([12.0, 16.0])
        .width(Fill);
    let card = if plain {
        card.style(paint.panel())
    } else {
        card.style(filled(
            Color::from_rgba8(0x0c, 0x14, 0x24, 0.85),
            CARD_RADIUS,
        ))
    };
    Some(
        container(card.max_width(CARD))
            .padding([0.0, MARGIN])
            .center_x(Fill)
            .into(),
    )
}

fn card<'a, M: 'a>(
    paint: Paint,
    plain: bool,
    title: &'static str,
    body: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let words = column![
        text(title).size(look::SMALL_TEXT).font(fonts::BOLD),
        body.into()
    ]
    .spacing(look::GAP);
    let card = container(words)
        .padding([16.0, 20.0])
        .width(Fill)
        .height(CARD_HEIGHT);
    if plain {
        card.style(paint.panel()).into()
    } else {
        card.style(filled(
            Color::from_rgba8(0x0c, 0x14, 0x24, 0.85),
            CARD_RADIUS,
        ))
        .into()
    }
}

/// The new tab page. A private window's has one plain ground and says what the window keeps.
pub fn view<'a, M: Clone + 'a>(
    page: NewTab<'a>,
    send: fn(Said) -> M,
    reopen: fn(usize) -> M,
) -> Element<'a, M> {
    let paint = page.paint;
    let NewTab {
        private,
        tiles,
        blocked,
        closed,
        backdrop,
        edit,
        controls,
        focus,
        ..
    } = page;
    let can_add = tiles.iter().filter(|tile| tile.pinned).count() < MAX_PINNED;
    let plain = backdrop.is_none();
    let content = responsive(move |size| {
        if private {
            return private_page(size.width);
        }
        let per_row = per_row(size.width);
        let mut rows = column![].spacing(look::GAP).align_x(Center).width(Fill);
        let at = |control: Control| {
            controls
                .iter()
                .position(|other| *other == control)
                .unwrap_or(usize::MAX)
        };
        let places = tiles.len() + usize::from(can_add);
        for first in (0..places).step_by(per_row) {
            let mut line = row![].spacing(look::GAP);
            for index in first..places.min(first + per_row) {
                let (control, body) = match tiles.get(index) {
                    Some(site) => {
                        let hovered = edit.hovered == Some(index);
                        (
                            Control::Tile(index),
                            tile(paint, site, index, hovered, send),
                        )
                    },
                    None => {
                        let plus = text("+").size(look::HEADING).color(Color::BLACK).into();
                        let add = button(square(plus, strings::ADD_SITE))
                            .padding(0.0)
                            .style(bare(paint, 12.0))
                            .on_press(send(Said::Press(Control::Add)));
                        (Control::Add, add.into())
                    },
                };
                line = line.push(stop(paint, at(control), body, focus));
            }
            rows = rows.push(line);
        }
        let under = under_row(paint, plain, edit, tiles, &controls, focus, send);
        // About what it takes, so that the cards stay at the bottom where there is room.
        let under_height = match &edit.panel {
            Some(Panel::Form { .. }) => 230.0,
            Some(Panel::Menu { .. }) => 100.0,
            None if under.is_some() => 60.0,
            None => 0.0,
        };
        let mut cards: Vec<Element<'a, M>> = Vec::new();
        if let Some(count) = blocked {
            cards.push(card(
                paint,
                plain,
                strings::BLOCKED_CARD,
                column![
                    text(count).size(look::HEADING).font(fonts::BOLD),
                    text(strings::BLOCKED_CARD_NOTE).size(look::SMALL_TEXT),
                ],
            ));
        }
        if !closed.is_empty() {
            let mut pages = column![];
            for (number, name) in closed.iter().enumerate() {
                let line = button(
                    text(name.clone())
                        .size(look::TEXT)
                        .wrapping(text::Wrapping::None),
                )
                .width(Fill)
                .height(look::TARGET)
                .padding([look::LINE_GAP, 0.0])
                .clip(true)
                .style(bare(paint, 4.0))
                .on_press(reopen(number));
                pages = pages.push(stop(paint, controls.len() + number, line, focus));
            }
            cards.push(card(paint, plain, strings::RECENTLY_CLOSED, pages));
        }
        let narrow = size.width < NARROW;
        let count = cards.len() as f32;
        let cards_height = if narrow {
            count * CARD_HEIGHT + (count - 1.0).max(0.0) * look::GAP
        } else {
            CARD_HEIGHT * count.min(1.0)
        };
        let cards: Element<'a, M> = if narrow {
            column(cards).spacing(look::GAP).into()
        } else {
            let width = count * CARD + (count - 1.0).max(0.0) * look::GAP;
            container(row(cards).spacing(look::GAP))
                .max_width(width)
                .into()
        };
        // The cards stand at the bottom where there is room, and after the tiles, scrolled to,
        // where there is not: nothing overlaps.
        let lines = places.div_ceil(per_row) as f32;
        let ring = 2.0 * (look::RING_WIDTH + look::RING_GAP);
        let above = (size.height * 0.06).clamp(MARGIN, 72.0);
        let used =
            above + lines * (TILE_HEIGHT + ring + look::GAP) + under_height + cards_height + MARGIN;
        let between = (size.height - used).max(BETWEEN);
        scrollable(
            column![iced::widget::Space::new().height(above), rows,]
                .push(under)
                .extend([
                    iced::widget::Space::new().height(between).into(),
                    container(cards)
                        .padding([0.0, MARGIN])
                        .center_x(Fill)
                        .into(),
                    iced::widget::Space::new().height(MARGIN).into(),
                ])
                .width(Fill),
        )
        .id(Id::new(SCROLL_ID))
        .width(Fill)
        .height(Fill)
        .into()
    });
    let ground: Element<'a, M> = match backdrop {
        Some(picture) => image(picture)
            .width(Fill)
            .height(Fill)
            .content_fit(ContentFit::Cover)
            .into(),
        None => container(iced::widget::Space::new())
            .width(Fill)
            .height(Fill)
            .style(paint.ground())
            .into(),
    };
    let words = paint.colour(look::Role::Text);
    let whole = container(stack![ground, content])
        .id(Id::new(PAGE_ID))
        .width(Fill)
        .height(Fill)
        .style(move |_| container::Style {
            text_color: Some(words),
            ..container::Style::default()
        });
    // A drag that ends anywhere but on a tile moves nothing, also one that leaves the page.
    mouse_area(whole)
        .on_release(send(Said::Dropped))
        .on_exit(send(Said::Dropped))
        .into()
}

/// All the words can be reached in a low window.
fn private_page<'a, M: 'a>(width: f32) -> Element<'a, M> {
    let mut body = column![
        text(strings::private::WINDOW)
            .size(look::HEADING)
            .font(fonts::BOLD)
    ]
    .spacing(look::NEW_TAB_GAP);
    for (lead, rest) in strings::private::PAGE {
        body = body.push(
            column![
                text(lead).size(look::TEXT).font(fonts::BOLD),
                text(rest).size(look::TEXT),
            ]
            .spacing(look::LINE_GAP),
        );
    }
    scrollable(
        container(
            container(body)
                .max_width(look::NEW_TAB_COLUMN.min(width))
                .padding([look::NEW_TAB_TOP, look::PAGE_PADDING]),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .height(Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tiles_wrap_in_a_narrow_page() {
        assert_eq!(per_row(1600.0), 15);
        assert_eq!(per_row(640.0), 6);
        assert_eq!(per_row(10.0), 1);
    }
}
