// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a private window keeps apart and forgets (`docs/design/ux/windows.md`, PV2, PV4 and
//! PV5): closing it, the question before that while a file is downloading
//! ([`crate::close_question`]), and what goes with the last one.

use iced::advanced::clipboard::Kind;
use iced::widget::{column, opaque};

use super::*;
use crate::close_question::{self, Pressed, Stop};
use crate::private_clipboard;
use crate::strings::downloads as words;

impl App {
    /// Puts `text` on the clipboard for a Copy button of the window, marked in a private one.
    pub(super) fn copy(&self, text: String) -> Task<Message> {
        if self.kind.is_private() {
            private_clipboard::write(Kind::Standard, text);
            Task::none()
        } else {
            iced::clipboard::write(text)
        }
    }

    /// Closes the window, unless it is the last private one and a file is still downloading:
    /// then the person is asked first (rule PV5).
    pub(super) fn request_close(&mut self) -> Task<Message> {
        if self.asks_before_close() {
            self.close_question = Some(Stop::default());
            // A field of Iced's would go on taking letters and Enter.
            return widget::operate(widget::operation::focusable::unfocus::<Message>());
        }
        self.close_now()
    }

    /// Has the window closed. It is told of that only later.
    fn close_now(&mut self) -> Task<Message> {
        self.closing = true;
        self.window_task(window::close)
    }

    /// Whether the window is about to go, or asks whether it may: no tab moves into it.
    pub(super) fn is_closing(&self) -> bool {
        self.closing || self.close_question.is_some()
    }

    pub(super) fn asks_before_close(&self) -> bool {
        self.kind.is_private() &&
            self.program.private_windows() == 1 &&
            self.downloads.borrow().has_private_running()
    }

    /// An answer of the question.
    pub(super) fn answer_close_question(&mut self, answer: Stop) -> Task<Message> {
        if self.close_question.take().is_none() {
            return Task::none();
        }
        match answer {
            // The field that had the keyboard has it again.
            Stop::Keep => self.set_focus(self.focus),
            // What is downloading is cancelled as the window goes (`forget_private_session`).
            Stop::Cancel => self.close_now(),
        }
    }

    /// While the question is open, the keyboard is its own: nothing typed reaches the window or
    /// the page. Returns what the message does instead, if it is one of the keyboard's.
    pub(super) fn close_question_takes(&mut self, message: &Message) -> Option<Task<Message>> {
        let stop = self.close_question?;
        match message {
            Message::Key(shortcut) => Some(match close_question::press(stop, shortcut.key) {
                Pressed::Stay(stop) => {
                    self.close_question = Some(stop);
                    Task::none()
                },
                Pressed::Answer(answer) => self.answer_close_question(answer),
            }),
            Message::Chord(_) |
            // What a field of Iced's says, and what Enter in one asks for.
            Message::AddressEdited(_) |
            Message::AddressSubmitted |
            Message::NewTab(_) |
            Message::FindEdited(_) |
            Message::GroupNamed(_) |
            Message::ProxyPassword(_) |
            Message::ReportDescribe(_) |
            Message::ReportEdit(_) |
            Message::Command(_) |
            Message::Pressed(_) |
            Message::SettingsInput(_) |
            Message::PageKey(_) |
            Message::PageIme(_) => Some(Task::none()),
            _ => None,
        }
    }

    /// The last private window is closed: what private windows kept is forgotten (rule PV4). The
    /// engine ends its private session when the last private page goes. The choices for blocking
    /// are not forgotten here: the pages are still to go, and what they send is judged by them
    /// (see `Program::private_time_is_up` and `Program::open_window`).
    pub(super) fn forget_private_session(&mut self) {
        self.downloads.borrow_mut().end_private();
        self.program.zoom.forget_private();
        self.program.answers.forget_private();
        if let Some(engine) = &self.engine {
            engine.forget_private_at_close();
        }
    }
}

const CARD_ID: &str = "close-question";

fn answer_id(stop: Stop) -> widget::Id {
    widget::Id::new(match stop {
        Stop::Keep => "close-question-keep",
        Stop::Cancel => "close-question-cancel",
    })
}

/// The parts of the question whose place is asked for, while it is `open`, each with the id it
/// has in Iced.
pub(super) fn close_question_wanted(open: bool) -> Vec<(widget::Id, Part)> {
    if !open {
        return Vec::new();
    }
    let mut parts = vec![(widget::Id::new(CARD_ID), Part::CloseQuestion)];
    parts.extend([Stop::Keep, Stop::Cancel].map(|stop| (answer_id(stop), Part::CloseAnswer(stop))));
    parts
}

/// The question over the whole window, which takes every press.
pub(super) fn close_question_layer<'a>(paint: Paint, focused: Stop) -> Element<'a, Message> {
    let answer = |stop: Stop, words: &'static str| {
        container(crate::animate::button(
            paint,
            button(text(words))
                .padding(look::PANEL_PADDING)
                .on_press(Message::CloseQuestion(stop)),
            paint.button(),
            true,
        ))
        .id(answer_id(stop))
        .padding(look::RING_WIDTH + look::RING_GAP)
        .style(paint.ring(focused == stop))
    };
    let card = container(
        column![
            text(words::PRIVATE_STILL_GOING),
            row![
                answer(Stop::Keep, words::PRIVATE_KEEP),
                answer(Stop::Cancel, words::PRIVATE_CANCEL)
            ]
            .spacing(look::GAP)
            .wrap(),
        ]
        .spacing(look::GAP),
    )
    .id(CARD_ID)
    .padding(look::PANEL_PADDING)
    .max_width(420.0)
    .style(paint.panel());
    opaque(
        container(card)
            .padding(look::GAP)
            .center_x(Fill)
            .center_y(Fill),
    )
}
