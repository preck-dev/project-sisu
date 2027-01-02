// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Draws the panel under the address field ([`crate::suggest::Panel`]): the line that says what
//! Enter will do, and the rows, each with its icon, its title, its address and its kind in words.
//!
//! No icon is fetched for a row (rule G2): a row of an open tab has the site's icon that the tab
//! already holds, and every other row a plain shape of its kind.

use iced::widget::{Id, button, column, container, image, mouse_area, row, text};
use iced::{Element, Fill, Length};

use crate::icons::{Icon, Picture};
use crate::paint::Paint;
use crate::resting::{self, Resting};
use crate::resting_view::RestingText;
use crate::site_icon::SiteIcon;
use crate::strings::{self, bookmarks as words};
use crate::suggest::{EnterLine, Kind, Panel};
use crate::{fonts, look, tap};

pub const SUGGESTIONS_ID: &str = "suggestions";
pub const ENTER_LINE_ID: &str = "enter-line";

pub fn suggestion_id(index: usize) -> Id {
    Id::from(format!("suggestion-{index}"))
}

/// How many rows fit under the Enter line in a window of this height, in logical pixels
/// (rule G5: in a window too low for seven, fewer are shown).
pub fn rows_that_fit(window_height: f32) -> usize {
    // What is above the panel, and the room below it.
    let taken = look::CHROME_HEIGHT as f32 +
        look::GAP * 4.0 +
        look::MENU_PADDING * 2.0 +
        look::SUGGESTION_ROW;
    ((window_height - taken) / look::SUGGESTION_ROW).max(0.0) as usize
}

/// How high [`panel`] is, for a page that has to make room under it. Where the line that warns
/// of a dropped user name grows, it is taken as high as with the warning on two lines.
pub fn height(open: &Panel) -> f32 {
    let warns = matches!(
        open.enter_line(),
        EnterLine::Go {
            dropped_user: true,
            ..
        }
    );
    let enter = if warns {
        look::GAP + 3.0 * look::TEXT * LINE_HEIGHT
    } else {
        look::SUGGESTION_ROW
    };
    enter + open.rows.len() as f32 * look::SUGGESTION_ROW + 2.0 * look::MENU_PADDING + look::GAP
}

/// Iced's height of a line of text, in sizes of the text.
const LINE_HEIGHT: f32 = 1.3;

/// Where the panel is drawn, and how.
#[derive(Clone, Copy)]
pub struct Place {
    pub window_width: f32,
    /// Physical pixels to one logical pixel, which the icons are drawn for.
    pub scale: f32,
}

/// Text on one line, cut at its end with `…` where it does not fit (rule G10).
fn cut<'a, M: 'a>(paint: Paint, address: Resting, dim: bool) -> Element<'a, M> {
    let dim = match paint.muted() {
        Some(muted) if dim => muted,
        // In high contrast nothing is dimmer than the rest.
        _ => paint.colour(look::Role::Text),
    };
    RestingText { address, dim }.into()
}

fn plain<'a, M: 'a>(paint: Paint, words: &str) -> Element<'a, M> {
    cut(paint, resting::plain(words), false)
}

fn icon<'a, M: 'a>(icon: Icon, scale: f32) -> Element<'a, M> {
    Picture::new(icon, look::MENU_ICON, scale).into()
}

fn site<'a, M: 'a>(site: &SiteIcon) -> Element<'a, M> {
    let pixels = &site.0;
    let handle = pixels
        .handle
        .get_or_init(|| image::Handle::from_rgba(pixels.width, pixels.height, pixels.rgba.clone()));
    image(handle.clone())
        .width(look::MENU_ICON)
        .height(look::MENU_ICON)
        .into()
}

/// A line of the panel: a button as high as the design draws it, or, where `grows`, as high as
/// what is in it. It acts when the mouse button or the finger lifts (the press area round the
/// lines, [`tap`]).
fn line<'a, M: Clone + 'a>(
    paint: Paint,
    content: impl Into<Element<'a, M>>,
    grows: bool,
    marked: bool,
    lit: bool,
    press: M,
    id: Id,
) -> Element<'a, M> {
    let inside = container(content).width(Fill);
    let (inside, height) = if grows {
        let inside = inside.padding([look::GAP / 2.0, look::SIDE_PAD]);
        (inside, Length::Shrink)
    } else {
        let inside = inside
            .height(Fill)
            .center_y(Fill)
            .padding([0.0, look::SIDE_PAD]);
        (inside, Length::Fixed(look::SUGGESTION_ROW))
    };
    let face = crate::animate::button(
        paint,
        button(inside)
            .width(Fill)
            .height(height)
            .padding(0)
            .on_press(press),
        paint.suggestion_row(marked, lit),
        true,
    );
    container(face).id(id).into()
}

fn enter_line<'a, M: Clone + 'a>(paint: Paint, said: &EnterLine, scale: f32) -> Element<'a, M> {
    let shape = match said {
        EnterLine::Search { .. } => Icon::Find,
        EnterLine::Go { .. } => Icon::Page,
        EnterLine::Switch(_) => Icon::Forward,
        EnterLine::Refused(_) => Icon::NotSecure,
    };
    // "Enter:" and what it does are one sentence, closer together than the icon is to them.
    let mut sentence = row![].spacing(look::GAP).align_y(iced::Center);
    if !matches!(said, EnterLine::Refused(_)) {
        sentence = sentence.push(
            text(strings::ENTER)
                .size(look::TEXT)
                .font(fonts::BOLD)
                .wrapping(text::Wrapping::None),
        );
    }
    let body: Element<'a, M> = match said {
        EnterLine::Go { url, dropped_user } => {
            let go = row![
                text(said.words())
                    .size(look::TEXT)
                    .wrapping(text::Wrapping::None),
                cut(paint, resting::resting(url), true),
            ]
            .spacing(look::GAP)
            .align_y(iced::Center);
            if *dropped_user {
                // A safety message: it goes on to a second line and is never cut.
                column![go, text(strings::USER_DROPPED).size(look::TEXT).width(Fill)].into()
            } else {
                go.into()
            }
        },
        _ => plain(paint, &said.words()),
    };
    let sentence = sentence.push(container(body).width(Fill));
    row![icon(shape, scale), sentence]
        .spacing(look::MENU_ROW_GAP)
        .align_y(iced::Center)
        .into()
}

/// The panel, as wide as the address field. `icons` has the site icon of each row that has one.
/// `held` is said when a press begins in the panel: the same press takes the keyboard from the
/// address field, and the window has to keep the panel until the lift, or no line could act.
pub fn panel<'a, M: Clone + 'static>(
    paint: Paint,
    open: &Panel,
    icons: &[Option<SiteIcon>],
    place: Place,
    choose: fn(usize) -> M,
    enter: M,
    held: M,
) -> Element<'a, M> {
    let narrow = crate::sidebar::is_narrow(place.window_width);
    let said = open.enter_line();
    let lit = open.highlighted.is_none();
    let warns = matches!(
        said,
        EnterLine::Go {
            dropped_user: true,
            ..
        }
    );
    let mut lines = column![line(
        paint,
        enter_line(paint, &said, place.scale),
        warns,
        lit,
        false,
        enter,
        Id::new(ENTER_LINE_ID),
    )];
    for (index, entry) in open.rows.iter().enumerate() {
        let shape = match icons.get(index).and_then(Option::as_ref) {
            Some(own) => site(own),
            None => icon(
                match entry.kind {
                    Kind::Tab => Icon::Page,
                    Kind::Bookmark => Icon::Bookmarks,
                    Kind::History => Icon::History,
                },
                place.scale,
            ),
        };
        // The design gives the title a column of its own; a narrow window shares what is there.
        // The kind is inside the second share, so that its words, which differ in length, do
        // not move where the address begins.
        let (title_width, rest_width) = if narrow {
            (Length::FillPortion(1), Length::FillPortion(2))
        } else {
            (Length::Fixed(look::SUGGESTION_TITLE), Fill)
        };
        let mut address = row![].spacing(look::GAP).align_y(iced::Center);
        if entry.not_secure {
            address = address.push(
                text(words::NOT_SECURE)
                    .size(look::SMALL_TEXT)
                    .wrapping(text::Wrapping::None),
            );
        }
        address = address.push(cut(paint, resting::resting(&entry.url), true));
        let mut kind = text(entry.kind.words())
            .size(look::SMALL_TEXT)
            .wrapping(text::Wrapping::None);
        if let Some(muted) = paint.muted() {
            kind = kind.color(muted);
        }
        let content = row![
            shape,
            container(plain(paint, &entry.title)).width(title_width),
            row![container(address).width(Fill), kind]
                .spacing(look::MENU_ROW_GAP)
                .align_y(iced::Center)
                .width(rest_width),
        ]
        .spacing(look::MENU_ROW_GAP)
        .align_y(iced::Center);
        let lit = open.highlighted == Some(index);
        lines = lines.push(line(
            paint,
            content,
            false,
            lit,
            lit,
            choose(index),
            suggestion_id(index),
        ));
    }
    let card = container(lines)
        .width(Fill)
        .padding(look::MENU_PADDING)
        // The face of the menu: the one face for what floats above the page.
        .style(paint.menu())
        .id(Id::new(SUGGESTIONS_ID));
    // Under the field; where the window is too narrow for that, across all of it.
    let (left, right) = if place.window_width < look::SUGGESTIONS_NARROWEST {
        (look::GAP, look::GAP)
    } else {
        (look::SUGGESTIONS_LEFT, look::SUGGESTIONS_RIGHT)
    };
    // The page area already leaves room under the field.
    // The area outside the press area keeps the press from the page under the panel.
    container(mouse_area(tap::area(card, None)).on_press(held))
        .width(Fill)
        .padding(iced::Padding {
            top: 0.0,
            bottom: look::GAP,
            left,
            right,
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_window_has_room_for_fewer_rows() {
        assert!(rows_that_fit(800.0) >= 7);
        assert!(rows_that_fit(300.0) < 7);
        assert_eq!(rows_that_fit(100.0), 0);
    }

    #[test]
    fn the_panel_is_as_high_as_it_says() {
        use iced::advanced::layout::Limits;
        use iced::advanced::widget::Tree;
        use iced::{Font, Pixels, Size};

        let row = |number: usize| crate::suggest::Row {
            kind: Kind::History,
            path: None,
            tab: None,
            title: format!("Page {number}"),
            url: format!("https://{number}.example/"),
            shown: format!("{number}.example"),
            not_secure: false,
        };
        let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(look::TEXT));
        let laid_out = |open: &Panel, width: f32| {
            let mut element: Element<'_, ()> = panel(
                Paint::new(look::Colours::new(
                    look::Scheme::Fjord,
                    look::Variant::Dark,
                    &look::System::default(),
                )),
                open,
                &[],
                Place {
                    window_width: 0.0,
                    scale: 1.0,
                },
                |_| (),
                (),
                (),
            );
            let mut tree = Tree::new(&element);
            let limits = Limits::new(Size::ZERO, Size::new(width, 2000.0));
            element
                .as_widget_mut()
                .layout(&mut tree, &renderer, &limits)
                .size()
                .height
        };
        for rows in [0, 1, crate::suggest::MAX_ROWS] {
            let open = Panel::new("w", (0..rows).map(row).collect()).expect("a panel");
            assert_eq!(laid_out(&open, 560.0), height(&open), "{rows} rows");
        }
        // A warning that wraps is not taken as lower than it is.
        let open = Panel::new("https://someone@site.example/", Vec::new()).expect("a panel");
        for width in [560.0, 360.0] {
            assert!(laid_out(&open, width) <= height(&open), "{width}");
            assert!(laid_out(&open, width) > look::SUGGESTION_ROW, "{width}");
        }
    }
}
