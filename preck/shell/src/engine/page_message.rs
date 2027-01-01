// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `alert`, `confirm` or `prompt` that a tab's page waits for
//! (`docs/design/ux/page-messages.md`). A dialog that is dropped is answered by the engine's own
//! `Drop` with "cancel", so every way of showing nothing is: let it go.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

use servo::{PipelineId, SimpleDialog};

use super::Engine;
use crate::page_message::{self, Kind, LONGEST_TEXT, Shown};

/// Counts the requests of all tabs of all windows, so that a number names one of them.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The messages of one tab. What waits and when it is shown is [`page_message::Tab`]'s to say.
#[derive(Default)]
pub(super) struct PageMessages(RefCell<page_message::Tab<PipelineId, SimpleDialog>>);

impl PageMessages {
    pub(super) fn show(&self, dialog: SimpleDialog) {
        let (kind, value) = match &dialog {
            SimpleDialog::Alert(_) => (Kind::Alert, ""),
            SimpleDialog::Confirm(_) => (Kind::Confirm, ""),
            SimpleDialog::Prompt(prompt) => (Kind::Prompt, prompt.current_value()),
        };
        let shown = Shown {
            number: ASKED.fetch_add(1, Ordering::Relaxed) + 1,
            kind,
            heading: page_message::heading(dialog.origin()),
            text: page_message::clean(dialog.message(), LONGEST_TEXT),
            value: page_message::field(value),
            offer: false,
            ticked: false,
        };
        let page = dialog.page();
        let origin = dialog.origin().to_owned();
        self.0.borrow_mut().ask(page, origin, shown, dialog);
    }

    pub(super) fn new_document(&self, document: PipelineId) {
        self.0.borrow_mut().new_document(document);
    }

    pub(super) fn stopped(&self) {
        self.0.borrow_mut().stopped();
    }

    /// A load ended with no new document: a file to save, or an address that is refused.
    pub(super) fn no_document(&self) {
        self.0.borrow_mut().no_document();
    }

    pub(super) fn drop_all(&self) {
        self.0.borrow_mut().drop_all();
    }

    pub(super) fn person_leaves(&self, anew: bool) {
        self.0.borrow_mut().leave(anew);
    }

    fn answer(&self, number: u64, accept: bool) {
        let Some((mut dialog, shown)) = self.0.borrow_mut().take(number) else {
            return;
        };
        if let SimpleDialog::Prompt(prompt) = &mut dialog &&
            let Some(value) = page_message::changed(&shown.value, prompt.current_value())
        {
            prompt.set_current_value(value);
        }
        if accept {
            dialog.confirm();
        } else {
            dialog.dismiss();
        }
    }
}

impl Engine {
    /// The box of the shown tab, if its page waits for one. What a tab in the back asked for and
    /// was never shown is answered with "cancel".
    pub fn page_message(&self) -> Option<Shown> {
        for (index, view) in self.views.iter().enumerate() {
            if index != self.active {
                view.shared.message.0.borrow_mut().in_the_back();
            }
        }
        let message = self.view().shared.message.0.borrow_mut().front();
        // Without a colour dialog of the system's the box is also the one of a colour field.
        if cfg!(windows) {
            message
        } else {
            message.or_else(|| self.colour_box())
        }
    }

    /// The text in the field of a `prompt`, and the tick of the box.
    pub fn set_page_message(&self, number: u64, value: &str, ticked: bool) {
        for view in &self.views {
            view.shared.message.0.borrow_mut().change(number, |shown| {
                shown.value = value.to_owned();
                shown.ticked = ticked;
            });
        }
    }

    /// Answers the box with this number, of whichever tab.
    pub fn answer_page_message(&self, number: u64, accept: bool) {
        for view in &self.views {
            view.shared.message.answer(number, accept);
        }
    }
}
