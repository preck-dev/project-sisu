// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One search engine as a row, closed or open (issue #2689): its circle, letter, name and short
//! sentence, the badge of its privacy level and "Details". Settings and the step at the first
//! start draw the same row. Nothing here knows of the page that it stands on, and nothing here
//! uses the network.

use iced::widget::{Id, Space, button, column, container, radio, row, text};
use iced::{Element, Fill};

use crate::look::{self, Role};
use crate::paint::Paint;
use crate::search_engines::{Engine, Level};
use crate::strings::settings as words;
use crate::{fonts, tap};

/// What the row shows, and what it sends.
pub struct EngineRow<M> {
    /// The engine is the one in use.
    pub chosen: bool,
    /// The details are shown.
    pub open: bool,
    /// The keyboard is on the choice of this engine, on "Details", on the policy button.
    pub ring: bool,
    pub ring_details: bool,
    pub ring_policy: bool,
    /// The badge and "Details" stand under the sentence, where the window is narrow.
    pub stacked: bool,
    /// A press on the row's head chooses the engine.
    pub choose: M,
    /// "Details" is pressed.
    pub details: M,
    /// The button to the policy, or none where nothing may leave to a website.
    pub policy: Option<M>,
    /// The ids by which the three can be found on the screen.
    pub ids: Option<RowIds>,
}

#[derive(Clone)]
pub struct RowIds {
    pub engine: Id,
    pub details: Id,
    pub policy: Id,
}

/// A stop of the keyboard: the ring is always there, and transparent without the keyboard.
fn ringed<'a, M: 'a>(
    paint: Paint,
    body: impl Into<Element<'a, M>>,
    focused: bool,
    id: Option<Id>,
) -> Element<'a, M> {
    let drawn = container(body)
        .padding(look::RING_WIDTH + look::RING_GAP)
        .style(paint.ring(focused));
    match id {
        Some(id) => drawn.id(id).into(),
        None => drawn.into(),
    }
}

/// The letter of a search engine in a circle: engines have no logos here.
fn letter<'a, M: 'a>(paint: Paint, letter: char) -> Element<'a, M> {
    container(text(letter.to_string()).size(look::TEXT).font(fonts::BOLD))
        .center_x(look::LETTER_CIRCLE)
        .center_y(look::LETTER_CIRCLE)
        .style(paint.letter_circle())
        .into()
}

/// The badge of a level: three bars, of which as many are filled as the level is high, and the
/// word. Neither colour nor shape is the only sign.
fn badge<'a, M: 'a>(paint: Paint, level: Level) -> Element<'a, M> {
    let colour = match level {
        Level::High => Role::Success,
        Level::Medium => Role::Warning,
        Level::Low => Role::Danger,
    };
    let bars = row((0..3).map(|at| {
        container(Space::new())
            .width(look::LEVEL_BAR_WIDTH)
            .height(look::LEVEL_BAR_HEIGHT)
            .style(paint.level_bar(colour, at < level.bars()))
            .into()
    }))
    .spacing(look::LINE_GAP);
    container(
        row![
            bars,
            text(level.word()).size(look::SMALL_TEXT).font(fonts::BOLD)
        ]
        .spacing(look::GAP)
        .align_y(iced::Center),
    )
    .width(look::LEVEL_BADGE_WIDTH)
    .height(look::SMALL_TARGET)
    .center_y(look::SMALL_TARGET)
    .padding([0.0, look::PANEL_PADDING])
    .style(paint.badge(colour))
    .into()
}

fn push_button<'a, M: Clone + 'static>(paint: Paint, words: &'a str, press: M) -> Element<'a, M> {
    crate::animate::button(
        paint,
        button(text(words).size(look::TEXT))
            .height(look::TARGET)
            .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
            .on_press(press),
        paint.button(),
        true,
    )
    .into()
}

/// The row of one engine.
pub fn engine_row<'a, M: Clone + 'static>(
    paint: Paint,
    engine: &'static Engine,
    state: EngineRow<M>,
) -> Element<'a, M> {
    let ids = state.ids;
    let choose = state.choose.clone();
    let circle = radio("", (), state.chosen.then_some(()), move |()| choose.clone())
        .size(look::RADIO_SIZE)
        .spacing(0.0)
        .style(paint.radio());
    let mut name = row![text(engine.name).size(look::TEXT).font(fonts::BOLD)]
        .spacing(look::GAP)
        .align_y(iced::Center);
    if state.chosen {
        name = name.push(
            container(text(words::IN_USE).size(look::SMALL_TEXT).font(fonts::BOLD))
                .padding([0.0, look::GAP])
                .style(paint.in_use()),
        );
    }
    let mut about = column![name, text(engine.short).size(look::SMALL_TEXT)]
        .spacing(look::LINE_GAP)
        .width(Fill);
    let details = ringed(
        paint,
        push_button(paint, words::DETAILS, state.details),
        state.ring_details,
        ids.as_ref().map(|ids| ids.details.clone()),
    );
    let mut beside = None;
    if state.stacked {
        about = about.push(badge(paint, engine.level()));
    } else {
        beside = Some(badge(paint, engine.level()));
    }
    let mut head = row![circle, letter(paint, engine.letter()), about]
        .spacing(look::ROW_SIDE)
        .align_y(iced::Center);
    head = head.extend(beside);
    let head = ringed(
        paint,
        tap::area(head, Some(state.choose)),
        state.ring,
        ids.as_ref().map(|ids| ids.engine.clone()),
    );
    let top: Element<'a, M> = if state.stacked {
        column![head, row![Space::new().width(Fill), details]].into()
    } else {
        row![container(head).width(Fill), details]
            .spacing(look::GAP)
            .align_y(iced::Center)
            .into()
    };
    let mut whole = column![top].width(Fill);
    if state.open {
        let mut lines = column(
            engine
                .details()
                .into_iter()
                .map(|line| text(line).size(look::SMALL_TEXT).into()),
        )
        .spacing(look::GAP);
        if let Some(press) = state.policy {
            lines = lines.push(ringed(
                paint,
                push_button(paint, words::POLICY, press),
                state.ring_policy,
                ids.as_ref().map(|ids| ids.policy.clone()),
            ));
        }
        // In line with the name.
        let indent = look::RING_WIDTH +
            look::RING_GAP +
            look::RADIO_SIZE +
            look::LETTER_CIRCLE +
            look::ROW_SIDE * 2.0;
        whole = whole.push(row![Space::new().width(indent), lines.width(Fill)]);
    }
    whole.into()
}
