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

/// The same for all pages of one process together: a process can name pages that have no
/// document, and the constellation never takes those from it.
pub const MOST_ANIMATION_PROVIDERS_OF_A_PROCESS: usize = 4096;

/// The providers that one process has registered, each with the page that it was registered for.
#[derive(Default)]
pub(crate) struct Providers(HashMap<WorkerId, PipelineId>);

impl Providers {
    /// Whether `page` may have a provider for `worker`: it has it already, or the worker is
    /// new and the process and the page have room. A worker belongs to one page, and the
    /// constellation keeps the first one's provider. `Err` says why not.
    pub(crate) fn may_register(
        &self,
        worker: WorkerId,
        page: PipelineId,
    ) -> Result<(), &'static str> {
        match self.0.get(&worker) {
            Some(held) if *held == page => Ok(()),
            Some(_) => Err("the process registered it for another page"),
            None if self.0.len() >= MOST_ANIMATION_PROVIDERS_OF_A_PROCESS => {
                Err("the process has as many as it may have")
            },
            None if self.0.values().filter(|held| **held == page).count() >=
                MOST_ANIMATION_PROVIDERS_OF_A_PAGE =>
            {
                Err("the page has as many as it may have")
            },
            None => Ok(()),
        }
    }

    /// The page that `worker` is noted for.
    pub(crate) fn page_of(&self, worker: WorkerId) -> Option<PipelineId> {
        self.0.get(&worker).copied()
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
