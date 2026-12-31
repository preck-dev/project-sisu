// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `alert`, `confirm` or `prompt` that a tab's page waits for
//! (`docs/design/ux/page-messages.md`). A dialog that is dropped is answered by the engine's own
//! `Drop` with "cancel", so every way of showing nothing is: let it go.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use servo::{PipelineId, SimpleDialog};

use super::Engine;
use crate::page_message::{self, Kind, LONGEST_TEXT, LONGEST_VALUE, Record, Shown};

/// Counts the requests of all tabs of all windows, so that a number names one of them.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// A request that waits, and its box.
struct Pending {
    dialog: SimpleDialog,
    shown: Shown,
    /// Whether the window has had it to show. One that was never shown does not wait in a tab
    /// that is in the back.
    seen: bool,
}

#[derive(Default)]
struct Inner {
    pending: Option<Pending>,
    record: Record,
    /// The tab's document, and those that it had before.
    document: Option<PipelineId>,
    gone: HashSet<PipelineId>,
}

/// The messages of one tab.
#[derive(Default)]
pub(super) struct PageMessages(RefCell<Inner>);

impl PageMessages {
    pub(super) fn show(&self, dialog: SimpleDialog) {
        let mut inner = self.0.borrow_mut();
        // A page that has gone shows none.
        if inner.gone.contains(&dialog.id().pipeline_id) {
            return;
        }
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
            value: page_message::clean(value, LONGEST_VALUE),
            offer: false,
            ticked: false,
        };
        inner.pending = Some(Pending {
            dialog,
            shown,
            seen: false,
        });
    }

    pub(super) fn new_document(&self, document: PipelineId) {
        let mut inner = self.0.borrow_mut();
        inner.pending = None;
        inner.gone.remove(&document);
        if let Some(before) = inner.document.replace(document) &&
            before != document
        {
            inner.gone.insert(before);
        }
    }

    pub(super) fn drop_all(&self) {
        self.0.borrow_mut().pending = None;
    }

    /// The person goes elsewhere from this page: its box is answered first. With `anew`, by a
    /// load or a reload, the sites' counts begin again.
    pub(super) fn person_leaves(&self, anew: bool) {
        let mut inner = self.0.borrow_mut();
        inner.pending = None;
        if anew {
            inner.record.forget();
        }
    }

    /// The box of the tab in front, which is counted when it is first taken.
    fn front(&self) -> Option<Shown> {
        let mut inner = self.0.borrow_mut();
        let Inner {
            pending, record, ..
        } = &mut *inner;
        let waiting = pending.as_mut()?;
        if !waiting.seen {
            let Some(offer) = record.admit(waiting.dialog.origin()) else {
                *pending = None;
                return None;
            };
            waiting.seen = true;
            waiting.shown.offer = offer;
        }
        Some(waiting.shown.clone())
    }

    /// A tab in the back shows none.
    fn in_the_back(&self) {
        let mut inner = self.0.borrow_mut();
        if inner.pending.as_ref().is_some_and(|waiting| !waiting.seen) {
            inner.pending = None;
        }
    }

    fn change(&self, number: u64, change: impl FnOnce(&mut Pending)) {
        if let Some(waiting) = self.0.borrow_mut().pending.as_mut() &&
            waiting.shown.number == number
        {
            change(waiting);
        }
    }

    fn answer(&self, number: u64, accept: bool) {
        let mut inner = self.0.borrow_mut();
        let Some(waiting) = inner
            .pending
            .take_if(|waiting| waiting.shown.number == number)
        else {
            return;
        };
        if waiting.shown.ticked {
            inner.record.stop(waiting.dialog.origin());
        }
        drop(inner);
        let mut dialog = waiting.dialog;
        if let SimpleDialog::Prompt(prompt) = &mut dialog {
            prompt.set_current_value(&waiting.shown.value);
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
                view.shared.message.in_the_back();
            }
        }
        self.view().shared.message.front()
    }

    /// The text in the field of a `prompt`, and the tick of the box.
    pub fn set_page_message(&self, number: u64, value: &str, ticked: bool) {
        for view in &self.views {
            view.shared.message.change(number, |waiting| {
                waiting.shown.value = value.to_owned();
                waiting.shown.ticked = ticked;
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
