// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the welcome page is drawn, in Iced, in the place of the engine's
//! picture (the new tab page is in `new_tab_view.rs`). The rules are in `start_page.rs`; the words are
//! in `strings.rs`.
//!
//! Nothing here fetches anything: the pages have text, boxes and buttons, no pictures, and no
//! font but the one the window already has. Iced's buttons and boxes cannot take the focus
//! (`docs/shell.md`), so the window keeps the focus itself (`app.rs`), and these functions only
//! draw a ring round the stop that has it.

use iced::widget::{Space, button, column, container, text};
use iced::{Element, Fill};

use crate::check_box::check_box;
use crate::paint::Paint;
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
