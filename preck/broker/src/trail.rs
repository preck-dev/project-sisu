// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the constellation told the records, in order: for a test of the whole engine.
//!
//! The rules on what a web view shows (checks 26, 42 and 44 of
//! `docs/design/process-broker.md`) hold only if the constellation tells the record of a process
//! **before** it sends the process what lets a page act on it. No message shows that from outside:
//! a call in the wrong order is a race that an honest page nearly always wins. So the records, and
//! the constellation where it sends such a message, write down each step while a test asks for it
//! ([`keep`]). Nothing is kept otherwise, and nothing but a test in the first process can ask.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use servo_base::id::PipelineId;

use crate::record::Shown;

/// One step in the life of a page of a content process.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// The record holds the page.
    Held,
    /// The page is about to be sent to its process.
    SentToProcess,
    /// The record was told that the page's web view shows it (again).
    EnteredTab,
    /// The record was told that the page's web view does not show it any more.
    LeftTab,
    /// The record was told that the page is its web view's top-level page.
    MadeActive,
    /// The process is about to be told that the page is fully active: the page runs from then on.
    Woken,
    /// The process is about to be told that the page is not fully active (any more).
    ToldNotActive,
    /// The record let go of the page.
    Released,
}

/// A step, and what the record said of the page right after it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Told {
    /// The label of the process's record.
    pub process: String,
    pub pipeline: PipelineId,
    pub step: Step,
    /// Whether the page's web view shows it.
    pub shown: Shown,
    /// Whether the process may set the title of the page's web view.
    pub speaks_for_the_top: bool,
    pub is_frame: Option<bool>,
}

/// A load that the constellation sent to a process. These are the only messages to a process that
/// is running which say where a page is to go, and with what.
#[derive(Clone, Debug)]
pub struct Sent {
    /// The label of the process's record.
    pub process: String,
    /// The name of the message.
    pub message: &'static str,
    /// Everything that the load says, as `Debug` writes it.
    pub load: String,
}

static KEPT: AtomicBool = AtomicBool::new(false);
static TRAIL: Mutex<Vec<Told>> = Mutex::new(Vec::new());
static REFUSALS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static LOADS: Mutex<Vec<Sent>> = Mutex::new(Vec::new());
static ADMITTED: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
static FREED_PORTS: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());

/// Keep the trail from now on.
pub fn keep() {
    KEPT.store(true, Ordering::SeqCst);
}

pub(crate) fn is_kept() -> bool {
    KEPT.load(Ordering::Relaxed)
}

pub(crate) fn note(told: Told) {
    TRAIL
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(told);
}

pub(crate) fn note_load(sent: Sent) {
    LOADS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(sent);
}

pub(crate) fn note_port_freed(label: &str, left: usize) {
    FREED_PORTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((label.to_owned(), left));
}

/// For each port number since [`keep`] that was freed because the constellation dropped the
/// port, and not because its maker had disentangled it: the label of the maker's record, and
/// how many numbers stayed counted.
pub fn freed_ports() -> Vec<(String, usize)> {
    FREED_PORTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

pub(crate) fn note_admitted(label: &str, private: bool) {
    if is_kept() {
        ADMITTED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((label.to_owned(), private));
    }
}

/// The label of each process that was admitted since [`keep`], and whether its record was told
/// that it is that of private pages.
pub fn admitted() -> Vec<(String, bool)> {
    ADMITTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The loads sent to processes since [`keep`], the oldest first.
pub fn loads() -> Vec<Sent> {
    LOADS.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

pub(crate) fn note_refusal(line: String) {
    REFUSALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(line);
}

/// What was refused to any process since [`keep`], as the log says it with
/// [`crate::ADDRESSES_VARIABLE`]: with the reason.
pub fn refusals() -> Vec<String> {
    REFUSALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The steps since [`keep`], or since the last call, the oldest first.
pub fn take() -> Vec<Told> {
    std::mem::take(&mut *TRAIL.lock().unwrap_or_else(PoisonError::into_inner))
}
