// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the new tab page and the welcome page are drawn, in Iced, in the place of the engine's
//! picture. What is on them, and the rules for the keyboard, are in `start_page.rs`; the words are
//! in `strings.rs`.
//!
//! Nothing here fetches anything: the pages have text, boxes and buttons, no pictures, and no
//! font but the one the window already has. Iced's buttons and boxes cannot take the focus
//! (`docs/shell.md`), so the window keeps the focus itself (`app.rs`), and these functions only
//! draw a ring round the stop that has it.

use iced::widget::{Space, button, column, container, row, scrollable, text};
use iced::{Center, Element, Fill, Padding};

use crate::check_box::check_box;
use crate::icons::{Icon, Picture};
use crate::paint::Paint;
use crate::sites::Tile;
use crate::start_page::{Choice, Choices, blocking_sentence};
use crate::{fonts, look, strings};

/// The page: a column of at most 640 pixels, at the left, with room round it. No sidebar.
fn page<'a, M: 'a>(body: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(container(body).max_width(look::PAGE_COLUMN))
        .padding(look::PAGE_PADDING)
        .width(Fill)
        .height(Fill)
        .into()
}

fn heading<'a, M: 'a>(words: &'static str) -> Element<'a, M> {
    text(words).size(look::HEADING).font(fonts::BOLD).into()
}

/// A stop of the keyboard. It is drawn as the controls of the window are (`app/view.rs`, `ring`): a
/// ring of the colour that `palette.toml` gives the ring, 2 pixels wide. The ring is there,
/// transparent, when the stop has no focus, so that nothing moves when the focus does. Colour is
/// not the only sign of it: the ring is also a shape that is not there otherwise.
fn stop<'a, M: 'a>(paint: Paint, body: impl Into<Element<'a, M>>, focused: bool) -> Element<'a, M> {
    container(body)
        .padding(look::RING_WIDTH + look::RING_GAP)
        .style(paint.ring(focused))
        .into()
}

/// The new tab page (section 5.5, page 5 of the design): the person's own pinned sites, empty at
/// first, with nothing preset, and the line that counts what was blocked, if there is one
/// (`blocked_days.rs`). There is no search box (the address field is that) and nothing fetched.
///
/// The design's dashed tile "Pin a site" is not here: pinning does not exist, and a tile that
/// looks pressable and does nothing would mislead.
pub fn new_tab<'a, M: Clone + 'a>(
    paint: Paint,
    private: bool,
    sites: &'a [Tile],
    blocked: Option<String>,
    scale: f32,
    focus: Option<usize>,
    open: fn(usize) -> M,
) -> Element<'a, M> {
    let mut body = column![].spacing(look::NEW_TAB_GAP);
    // The first page of a private window says what it forgets and what it does not hide, over
    // the pinned sites (section 4 of `docs/design/ux/windows.md`).
    if private {
        body = body.push(heading(strings::private::WINDOW));
        for (lead, rest) in strings::private::PAGE {
            body = body.push(
                column![
                    text(lead).size(look::TEXT).font(fonts::BOLD),
                    text(rest).size(look::TEXT),
                ]
                .spacing(look::LINE_GAP),
            );
        }
    }
    body = body.push(
        text(strings::NEW_TAB_SITES)
            .size(look::NEW_TAB_HEADING)
            .font(fonts::BOLD),
    );
    if sites.is_empty() {
        body = body.push(text(strings::NEW_TAB_NO_SITES).size(look::TEXT));
    }
    for (index, site) in sites.iter().enumerate() {
        body = body.push(stop(
            paint,
            crate::animate::button(
                paint,
                button(text(site.name.clone()).size(look::TEXT))
                    .height(look::TARGET)
                    .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
                    .on_press(open(index)),
                paint.button(),
                true,
            ),
            focus == Some(index),
        ));
    }
    if let Some(line) = blocked {
        body = body.push(
            container(Space::new())
                .width(Fill)
                .height(look::EDGE_WIDTH)
                .style(paint.rule()),
        );
        body = body.push(
            row![
                container(Picture::new(Icon::Blocking, look::ICON_BLOCKED_LINE, scale))
                    .style(paint.quiet(true)),
                column![
                    text(line).size(look::TEXT),
                    container(text(strings::BLOCKED_STAYS_HERE).size(look::SMALL_TEXT))
                        .style(paint.quiet(true)),
                ]
                .spacing(look::LINE_GAP),
            ]
            .spacing(look::LIST_ROW_GAP)
            .align_y(Center),
        );
    }
    let page = container(container(body).max_width(look::NEW_TAB_COLUMN).width(Fill))
        .padding(Padding {
            top: look::NEW_TAB_TOP,
            right: look::PAGE_PADDING,
            bottom: look::PAGE_PADDING,
            left: look::PAGE_PADDING,
        })
        .center_x(Fill);
    if private {
        // All the words can be reached in a low window.
        scrollable(page).height(Fill).into()
    } else {
        page.height(Fill).into()
    }
}

/// The welcome page (section 5.13): four sentences on what the browser does without being asked
/// (the first says that it blocks only where `blocks` is true), and two optional things, neither chosen in advance. It has no choice of search engine and says
/// nothing about donations. The tab it is in can simply be closed.
pub fn welcome<'a, M: Clone + 'a>(
    paint: Paint,
    blocks: bool,
    choices: Choices,
    focus: Option<usize>,
    toggle: fn(Choice) -> M,
    proceed: M,
    scale: f32,
) -> Element<'a, M> {
    let sentence = |words: &'static str| text(words).size(look::TEXT);
    let choice = |choice: Choice, label: &'static str, index: usize| {
        stop(
            paint,
            check_box(paint, scale, choices.is_chosen(choice), label, move |_| {
                toggle(choice)
            }),
            focus == Some(index),
        )
    };
    let body = column![
        heading(strings::WELCOME_HEADING),
        column![
            sentence(blocking_sentence(blocks)),
            sentence(strings::WELCOME_SENDS_NOTHING),
            sentence(strings::WELCOME_HONEST),
            sentence(strings::WELCOME_BROKEN),
        ]
        .spacing(look::GAP),
        sentence(strings::WELCOME_OPTIONAL),
        column![
            choice(Choice::Bookmarks, strings::WELCOME_BOOKMARKS, 0),
            choice(Choice::DefaultBrowser, strings::WELCOME_DEFAULT_BROWSER, 1),
        ]
        .spacing(look::GAP),
        stop(
            paint,
            crate::animate::button(
                paint,
                button(text(strings::WELCOME_CONTINUE).size(look::TEXT))
                    .height(look::TARGET)
                    .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
                    .on_press(proceed),
                paint.button(),
                true
            ),
            focus == Some(2),
        ),
        Space::new().height(look::GAP),
        text(strings::WELCOME_KEYS).size(look::SMALL_TEXT),
    ]
    .spacing(look::GAP * 3.0);
    page(body)
}
