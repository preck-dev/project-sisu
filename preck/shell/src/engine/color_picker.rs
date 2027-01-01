// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The colour field whose dialog a page of a tab waits for (issue #2684). On Windows the dialog
//! is the system's; elsewhere it is the window's own box (`page_message.rs`). A request that is
//! dropped is answered as "nothing chosen" by the engine's own `Drop`.

use std::cell::RefCell;
use std::sync::atomic::Ordering;

use servo::{ColorPicker, EmbedderControlId, RgbColor};

use super::Engine;
use super::select::ASKED;
use crate::page_message::{self, Shown};

/// The request of one tab.
#[derive(Default)]
pub(super) struct ColorPickers {
    open: RefCell<Option<Open>>,
}

struct Open {
    number: u64,
    picker: ColorPicker,
    /// What is in the field of the window's own box.
    value: String,
    /// Whether the window has taken the request to open the system's dialog.
    taken: bool,
}

impl ColorPickers {
    /// A request whose dialog the system has open stays, as a file's does.
    pub(super) fn show(&self, picker: ColorPicker) {
        let mut open = self.open.borrow_mut();
        if open.as_ref().is_some_and(|open| open.taken) {
            return;
        }
        let current = picker
            .current_color()
            .map_or([0; 3], |color| [color.red, color.green, color.blue]);
        *open = Some(Open {
            number: ASKED.fetch_add(1, Ordering::Relaxed) + 1,
            picker,
            value: page_message::colour_text(current),
            taken: false,
        });
    }

    /// The field has gone. Says whether it was the one that waited.
    pub(super) fn hide(&self, control: EmbedderControlId) -> bool {
        let mut open = self.open.borrow_mut();
        let waited = open
            .as_ref()
            .is_some_and(|open| open.picker.id() == control);
        if waited {
            *open = None;
        }
        waited
    }

    /// Drops a request that the system's dialog is not open for: it was for a page that was on
    /// screen.
    pub(super) fn drop_untaken(&self) {
        let mut open = self.open.borrow_mut();
        if open.as_ref().is_some_and(|open| !open.taken) {
            *open = None;
        }
    }

    pub(super) fn drop_all(&self) {
        *self.open.borrow_mut() = None;
    }
}

impl Engine {
    /// The box for the colour that the shown tab's page asks for.
    pub(super) fn colour_box(&self) -> Option<Shown> {
        let open = self.view().shared.colours.open.borrow();
        let open = open.as_ref()?;
        Some(page_message::colour_box(open.number, &open.value))
    }

    /// What is in the field of the box.
    pub fn set_colour_value(&self, number: u64, value: &str) {
        for view in &self.views {
            if let Some(open) = view.shared.colours.open.borrow_mut().as_mut() &&
                open.number == number
            {
                open.value = value.to_owned();
            }
        }
    }

    /// The number and the current colour of the shown tab's request, for the system's dialog,
    /// the first time it is asked for.
    pub fn take_colour_request(&self) -> Option<(u64, [u8; 3])> {
        let mut open = self.view().shared.colours.open.borrow_mut();
        let open = open.as_mut()?;
        if std::mem::replace(&mut open.taken, true) {
            return None;
        }
        let color = open.picker.current_color();
        Some((
            open.number,
            color.map_or([0; 3], |color| [color.red, color.green, color.blue]),
        ))
    }

    /// Answers the request with this number, of whichever tab: with the colour that the person
    /// chose, or with `None` if they chose nothing. Says whether there was such a request.
    pub fn answer_colour(&self, number: u64, chosen: Option<[u8; 3]>) -> bool {
        for view in &self.views {
            let mut open = view.shared.colours.open.borrow_mut();
            if !open.as_ref().is_some_and(|open| open.number == number) {
                continue;
            }
            let Some(Open { mut picker, .. }) = open.take() else {
                continue;
            };
            drop(open);
            if let Some([red, green, blue]) = chosen {
                picker.select(Some(RgbColor { red, green, blue }));
                picker.submit();
            }
            return true;
        }
        false
    }
}
