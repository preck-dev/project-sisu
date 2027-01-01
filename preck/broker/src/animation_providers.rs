// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! **Whose worker the number of an animation frame provider is** (issue #1600,
//! `docs/design/process-broker/1600-animation-providers.md`). The constellation holds a provider
//! to its page, and does not know which process sent a message. The gate does, so it notes here
//! which workers a process has registered, and counts a message about any other.

use std::collections::HashMap;

use servo_base::id::{PipelineId, WorkerId};

/// How many workers of one page may have an animation frame provider at a time. Each holds a
/// channel of the first process.
pub const MOST_ANIMATION_PROVIDERS_OF_A_PAGE: usize = 256;

/// The providers that one process has registered, each with the page that it was registered for.
#[derive(Default)]
pub(crate) struct Providers(HashMap<WorkerId, PipelineId>);

impl Providers {
    /// Whether `page` may have a provider for `worker`: it has it already, or has room.
    pub(crate) fn has_room(&self, worker: WorkerId, page: PipelineId) -> bool {
        self.holds(worker, page) ||
            self.0.values().filter(|held| **held == page).count() <
                MOST_ANIMATION_PROVIDERS_OF_A_PAGE
    }

    pub(crate) fn holds(&self, worker: WorkerId, page: PipelineId) -> bool {
        self.0.get(&worker) == Some(&page)
    }

    pub(crate) fn note(&mut self, worker: WorkerId, page: PipelineId) {
        self.0.insert(worker, page);
    }

    pub(crate) fn remove(&mut self, worker: WorkerId) {
        self.0.remove(&worker);
    }

    /// Takes out the providers of `page`, and says whose they were.
    pub(crate) fn remove_page(&mut self, page: PipelineId) -> Vec<WorkerId> {
        let mut gone = Vec::new();
        self.0.retain(|worker, held| {
            let stays = *held != page;
            if !stays {
                gone.push(*worker);
            }
            stays
        });
        gone
    }

    pub(crate) fn workers(&self) -> impl Iterator<Item = &WorkerId> {
        self.0.keys()
    }
}
