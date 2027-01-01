// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the new tab page is drawn (issue #2661): the drawn background, the row of tiles and the
//! cards. A narrow window wraps the tiles and puts the cards under one another; a low one
//! scrolls. Nothing here fetches anything.

use iced::widget::{
    Id, button, column, container, image, responsive, row, scrollable, stack, text,
};
use iced::{Background, Border, Center, Color, ContentFit, Element, Fill, Length, Theme};

use crate::access::{self, Part};
use crate::paint::Paint;
use crate::site_icon::SiteIcon;
use crate::sites::Tile;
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
    /// The stop that has the keyboard: the tiles first, then the closed pages.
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
        for index in 0..page.tiles.len() + page.closed.len() {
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

fn tile<'a, M: Clone + 'a>(paint: Paint, tile: &'a Tile, press: M) -> Element<'a, M> {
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
    let square = container(face)
        .center_x(Length::Fixed(SQUARE))
        .center_y(Length::Fixed(SQUARE))
        .style(filled(Color::from_rgb8(0xe8, 0xe9, 0xeb), 14.0));
    let name = container(
        text(tile.name.as_str())
            .size(look::SMALL_TEXT)
            .wrapping(text::Wrapping::None),
    )
    .width(Fill)
    .align_x(Center)
    .clip(true);
    button(column![square, name].spacing(look::GAP).align_x(Center))
        .width(TILE)
        .height(TILE_HEIGHT)
        .padding(look::LINE_GAP)
        .style(bare(paint, 12.0))
        .on_press(press)
        .into()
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
    open: fn(usize) -> M,
    reopen: fn(usize) -> M,
) -> Element<'a, M> {
    let paint = page.paint;
    let NewTab {
        private,
        tiles,
        blocked,
        closed,
        backdrop,
        focus,
        ..
    } = page;
    let plain = backdrop.is_none();
    let content = responsive(move |size| {
        if private {
            return private_page(size.width);
        }
        let per_row = per_row(size.width);
        let mut rows = column![].spacing(look::GAP).align_x(Center).width(Fill);
        for (number, chunk) in tiles.chunks(per_row).enumerate() {
            let mut line = row![].spacing(look::GAP);
            for (place, site) in chunk.iter().enumerate() {
                let index = number * per_row + place;
                line = line.push(stop(paint, index, tile(paint, site, open(index)), focus));
            }
            rows = rows.push(line);
        }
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
                pages = pages.push(stop(paint, tiles.len() + number, line, focus));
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
        let lines = tiles.len().div_ceil(per_row) as f32;
        let ring = 2.0 * (look::RING_WIDTH + look::RING_GAP);
        let above = (size.height * 0.06).clamp(MARGIN, 72.0);
        let used = above + lines * (TILE_HEIGHT + ring + look::GAP) + cards_height + MARGIN;
        let between = (size.height - used).max(BETWEEN);
        scrollable(
            column![
                iced::widget::Space::new().height(above),
                rows,
                iced::widget::Space::new().height(between),
                container(cards).padding([0.0, MARGIN]).center_x(Fill),
                iced::widget::Space::new().height(MARGIN),
            ]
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
    container(stack![ground, content])
        .id(Id::new(PAGE_ID))
        .width(Fill)
        .height(Fill)
        .style(move |_| container::Style {
            text_color: Some(words),
            ..container::Style::default()
        })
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
