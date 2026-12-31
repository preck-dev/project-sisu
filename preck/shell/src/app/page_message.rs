// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with a page's `alert`, `confirm` and `prompt`
//! (`docs/design/ux/page-messages.md`): showing the box over the page area of its tab, its keys,
//! and answering. What the box says is [`crate::page_message`]'s to say.

use iced::widget::{column, mouse_area, opaque, scrollable, text_input};

use super::*;
use crate::page_message::{Kind, Pressed, Shown, Stop, typed};

/// The ids that the survey finds the parts by, and the field's.
pub(super) const BOX_ID: &str = "page-message";
pub(super) const FIELD_ID: &str = "page-message-field";
const TICK_ID: &str = "page-message-tick";
const CANCEL_ID: &str = "page-message-cancel";
const ACCEPT_ID: &str = "page-message-accept";

/// The widest box, and the most of a message that is seen without scrolling, in logical pixels.
const WIDEST: f32 = 440.0;
const TALLEST_TEXT: f32 = 160.0;

/// The id that a control of the box has in Iced.
fn stop_id(stop: Stop) -> &'static str {
    match stop {
        Stop::Field => FIELD_ID,
        Stop::Tick => TICK_ID,
        Stop::Cancel => CANCEL_ID,
        Stop::Accept => ACCEPT_ID,
    }
}

/// The parts whose place is asked for.
pub(super) fn wanted(shown: Option<&Shown>) -> Vec<(widget::Id, Part)> {
    let Some(shown) = shown else {
        return Vec::new();
    };
    std::iter::once((widget::Id::new(BOX_ID), Part::PageMessage))
        .chain(
            shown
                .stops()
                .into_iter()
                .map(|stop| (widget::Id::new(stop_id(stop)), Part::PageMessageStop(stop))),
        )
        .collect()
}

impl App {
    /// Shows the box that the shown tab's page waits for, and takes away the one that it no
    /// longer waits for.
    pub(super) fn follow_page_message(&mut self) -> Task<Message> {
        let shown = self.engine.as_ref().and_then(Engine::page_message);
        self.follow_page_message_of(shown)
    }

    /// [`App::follow_page_message`], with what the engine said.
    pub(super) fn follow_page_message_of(&mut self, shown: Option<Shown>) -> Task<Message> {
        // A page of the window's own has taken the page's place: there is no one to show it to.
        if let Some(shown) = &shown &&
            (self.tabs.active().content != Content::Web || self.ours().is_some())
        {
            self.answer_page_message_of(shown.number, false);
            return self.follow_page_message_of(None);
        }
        let number = |shown: &Option<Shown>| shown.as_ref().map(|shown| shown.number);
        let new = number(&shown) != number(&self.page_message);
        self.page_message = shown;
        if !new {
            return Task::none();
        }
        // The box lies over an open list of the page's, which is closed.
        let closed = match &self.page_message {
            Some(_) => self.leave_select(),
            None => Task::none(),
        };
        let focused = match &self.page_message {
            // The keyboard is taken from the page only: not from the address field, or from
            // wherever else the person is.
            Some(shown)
                if matches!(
                    self.focus,
                    Focus::Page | Focus::Message(_) | Focus::Select(_)
                ) =>
            {
                let first = shown.first();
                self.set_focus(Focus::Message(first))
            },
            None if matches!(self.focus, Focus::Message(_)) => self.set_focus(Focus::Page),
            _ => Task::none(),
        };
        closed.chain(focused)
    }

    fn answer_page_message_of(&self, number: u64, accept: bool) {
        if let Some(engine) = &self.engine {
            engine.answer_page_message(number, accept);
        }
    }

    /// Answers the box, and gives the keyboard back to the page if the box had it.
    pub(super) fn answer_shown_message(&mut self, accept: bool) -> Task<Message> {
        let Some(shown) = self.page_message.take() else {
            return Task::none();
        };
        self.answer_page_message_of(shown.number, accept);
        if matches!(self.focus, Focus::Message(_)) {
            self.set_focus(Focus::Page)
        } else {
            Task::none()
        }
    }

    /// Changes the text of the field or the tick, here and where the request is kept.
    fn change_message(&mut self, change: impl FnOnce(&mut Shown)) {
        let Some(shown) = self.page_message.as_mut() else {
            return;
        };
        change(shown);
        if let Some(engine) = &self.engine {
            engine.set_page_message(shown.number, &shown.value, shown.ticked);
        }
    }

    /// What an assistive tool puts in the field. The keyboard stays where it is.
    pub(super) fn message_value_set(&mut self, value: &str) -> Task<Message> {
        self.change_message(|shown| shown.value = typed(value));
        Task::none()
    }

    /// Asks whether Iced's field of a `prompt` has the keyboard: a click on it takes it.
    pub(super) fn message_probe(&self) -> Task<Message> {
        if self.has_message_field() {
            operation::is_focused(FIELD_ID).map(Message::PageMessageFocused)
        } else {
            Task::none()
        }
    }

    fn has_message_field(&self) -> bool {
        self.page_message
            .as_ref()
            .is_some_and(|shown| shown.kind == Kind::Prompt)
    }

    /// The answer to [`App::message_probe`].
    pub(super) fn message_focused(&mut self, focused: bool) {
        if focused && self.has_message_field() {
            self.site.close_panel();
            self.focus = Focus::Message(Stop::Field);
        } else if !focused && self.focus == Focus::Message(Stop::Field) {
            self.focus = Focus::Page;
        }
    }

    pub(super) fn message_typed(&mut self, value: &str) -> Task<Message> {
        let _ = self.message_value_set(value);
        // What is typed is typed in the field.
        if self.page_message.is_some() && self.focus != Focus::Message(Stop::Field) {
            self.focus = Focus::Message(Stop::Field);
        }
        Task::none()
    }

    pub(super) fn message_ticked(&mut self) -> Task<Message> {
        self.change_message(|shown| shown.ticked = !shown.ticked);
        Task::none()
    }

    /// A press beside the box, on the page that waits: the keyboard goes to the box.
    pub(super) fn message_pressed_beside(&mut self) -> Task<Message> {
        match self.page_message.as_ref().map(Shown::first) {
            Some(first) => self.set_focus(Focus::Message(first)),
            None => Task::none(),
        }
    }

    /// The keys of the box, while it has the keyboard. `None` for a key that is not its own.
    pub(super) fn message_key(&mut self, shortcut: Shortcut) -> Option<Task<Message>> {
        let Focus::Message(stop) = self.focus else {
            return None;
        };
        if shortcut.ctrl || shortcut.alt {
            return None;
        }
        let pressed = self.page_message.as_ref()?.press(stop, shortcut.key)?;
        // The same press comes to the page as well, maybe after this: it is not the page's.
        self.select_took = Some(shortcut);
        Some(match pressed {
            Pressed::Answer(accept) => self.answer_shown_message(accept),
            Pressed::Tick => self.message_ticked(),
        })
    }

    /// The box over the page area, while there is one. It takes every press on the page.
    pub(super) fn page_message_layer(&self, focus: Focus) -> Option<Element<'_, Message>> {
        let shown = self.page_message.as_ref()?;
        let paint = self.paint;
        let focused = |stop: Stop| focus == Focus::Message(stop);
        let answer = |stop: Stop, words: &'static str, accept: bool| {
            container(crate::animate::button(
                paint,
                button(text(words).size(look::TEXT))
                    .height(look::TARGET)
                    .padding([look::BUTTON_PADDING, look::BUTTON_SIDE])
                    .on_press(Message::PageMessageAnswer(accept)),
                paint.button(),
                true,
            ))
            .id(stop_id(stop))
            .padding(look::RING_WIDTH + look::RING_GAP)
            .style(paint.ring(focused(stop)))
        };
        let mut body = column![
            text(shown.heading.clone()).size(look::TEXT),
            container(
                scrollable(
                    text(shown.text.clone())
                        .size(look::TEXT)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph)
                )
                .spacing(look::GAP)
            )
            .max_height(TALLEST_TEXT),
        ]
        .spacing(look::GAP);
        if shown.kind == Kind::Prompt {
            body = body.push(field_ring(
                paint,
                text_input("", &shown.value)
                    .id(widget::Id::new(FIELD_ID))
                    .on_input(Message::PageMessageTyped)
                    .size(look::TEXT)
                    .padding(look::GAP)
                    .style(paint.field()),
                focused(Stop::Field),
            ));
        }
        if shown.offer {
            body = body.push(
                container(crate::check_box::check_box(
                    paint,
                    self.pixel_scale(),
                    shown.ticked,
                    strings::MESSAGE_STOP,
                    |_| Message::PageMessageTicked,
                ))
                .id(TICK_ID)
                .padding(look::RING_WIDTH + look::RING_GAP)
                .style(paint.ring(focused(Stop::Tick))),
            );
        }
        let mut answers = row![].spacing(look::GAP);
        if shown.kind != Kind::Alert {
            answers = answers.push(answer(Stop::Cancel, strings::MESSAGE_CANCEL, false));
        }
        answers = answers.push(answer(Stop::Accept, strings::MESSAGE_OK, true));
        body = body.push(container(answers).align_right(Fill));
        let card = container(body)
            .id(BOX_ID)
            .padding(look::PANEL_PADDING)
            .max_width(WIDEST)
            .style(paint.panel());
        Some(opaque(
            mouse_area(
                container(opaque(card))
                    .padding(look::GAP)
                    .center_x(Fill)
                    .height(Fill),
            )
            .on_press(Message::PageMessageBeside),
        ))
    }
}

#[cfg(test)]
#[path = "page_message_tests.rs"]
mod tests;
