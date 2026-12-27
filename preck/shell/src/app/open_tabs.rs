// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tabs of every window that is open, which the files of the tabs hold together (rule WN8 of
//! `docs/design/ux/windows.md`; TB11 and TB12 of `docs/design/ux/tabs.md`). Only ordinary windows
//! are here: nothing of a private window is ever to be in a file.

use crate::tab::saved::SavedTabs;

struct Row {
    id: u64,
    tabs: SavedTabs,
    /// The engine draws this window no more (issue #1032).
    stopped: bool,
    /// The window is closed and its tabs stay, because no other window here was open (rule WN8).
    closed: bool,
}

/// One row for each window, in the order the windows were opened.
#[derive(Default)]
pub(super) struct OpenTabs {
    rows: Vec<Row>,
    next: u64,
}

impl OpenTabs {
    /// A window has been opened. Answers the id that it is known by here.
    pub(super) fn add(&mut self) -> u64 {
        // The tabs that the last one left give way to those of the new one.
        self.rows.retain(|row| !row.closed);
        self.next += 1;
        self.rows.push(Row {
            id: self.next,
            tabs: SavedTabs::default(),
            stopped: false,
            closed: false,
        });
        self.next
    }

    /// What the window `id` holds now. Answers whether that is news.
    pub(super) fn set(&mut self, id: u64, tabs: &SavedTabs, stopped: bool) -> bool {
        let Some(row) = self.rows.iter_mut().find(|row| row.id == id) else {
            return false;
        };
        let news = row.tabs != *tabs || row.stopped != stopped;
        if news {
            row.tabs = tabs.clone();
            row.stopped = stopped;
        }
        news
    }

    /// The person put the window `id` away (rule WN7). Answers whether the engine had stopped
    /// drawing it. The only ordinary window keeps its tabs here, also while private windows
    /// stay open (rule WN8).
    pub(super) fn remove(&mut self, id: u64) -> bool {
        let stopped = self.rows.iter().any(|row| row.id == id && row.stopped);
        match self.rows.as_mut_slice() {
            [only] if only.id == id => only.closed = true,
            _ => self.rows.retain(|row| row.id != id),
        }
        stopped
    }

    /// The tabs of each window.
    pub(super) fn all(&self) -> Vec<SavedTabs> {
        self.rows.iter().map(|row| row.tabs.clone()).collect()
    }

    /// Whether the tabs are kept for a restart: the engine draws one of the windows no more.
    pub(super) fn any_stopped(&self) -> bool {
        self.rows.iter().any(|row| row.stopped)
    }
}
