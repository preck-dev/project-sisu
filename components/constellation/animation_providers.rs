// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The animation frame providers of workers, each held to the page that registered it
//! (issue #1600).
//!
//! A worker is named by a number that its process wrote. The page that a message is sent for is
//! the sender's own (check 13). So a message replaces or removes a provider only if it is sent
//! for the page that registered it. That keeps a process from reaching the worker of another by
//! its number.

use rustc_hash::FxHashMap;
use servo_base::id::{PipelineId, WorkerId};

pub(crate) struct AnimationProviders<T> {
    providers: FxHashMap<WorkerId, (PipelineId, T)>,
}

impl<T> Default for AnimationProviders<T> {
    fn default() -> Self {
        Self {
            providers: Default::default(),
        }
    }
}

impl<T> AnimationProviders<T> {
    /// Keeps `provider` for `worker`, unless another page registered that worker.
    pub(crate) fn register(&mut self, worker: WorkerId, page: PipelineId, provider: T) -> bool {
        if self
            .providers
            .get(&worker)
            .is_some_and(|(registered_by, _)| *registered_by != page)
        {
            return false;
        }
        self.providers.insert(worker, (page, provider));
        true
    }

    /// The provider of `worker`, taken out if `page` registered it.
    pub(crate) fn unregister(&mut self, worker: WorkerId, page: PipelineId) -> Option<T> {
        if self.page_of(worker) != Some(page) {
            return None;
        }
        self.providers.remove(&worker).map(|(_, provider)| provider)
    }

    /// Takes out every provider that `page` registered, and says whose they were.
    pub(crate) fn remove_page(&mut self, page: PipelineId) -> Vec<WorkerId> {
        let workers: Vec<WorkerId> = self
            .providers
            .iter()
            .filter_map(|(worker, (registered_by, _))| (*registered_by == page).then_some(*worker))
            .collect();
        for worker in &workers {
            self.providers.remove(worker);
        }
        workers
    }

    pub(crate) fn page_of(&self, worker: WorkerId) -> Option<PipelineId> {
        self.providers.get(&worker).map(|(page, _)| *page)
    }

    pub(crate) fn get(&self, worker: WorkerId) -> Option<&T> {
        self.providers.get(&worker).map(|(_, provider)| provider)
    }

    pub(crate) fn get_mut(&mut self, worker: WorkerId) -> Option<&mut T> {
        self.providers
            .get_mut(&worker)
            .map(|(_, provider)| provider)
    }
}

#[cfg(test)]
mod tests {
    use servo_base::id::{Index, PipelineNamespaceId};

    use super::*;

    fn page(namespace: u32) -> PipelineId {
        PipelineId {
            namespace_id: PipelineNamespaceId(namespace),
            index: Index::new(1).expect("an index"),
        }
    }

    fn worker(number: u8) -> WorkerId {
        format!("00000000-0000-0000-0000-{number:012}")
            .parse()
            .expect("a worker's number")
    }

    #[test]
    fn a_provider_is_replaced_and_removed_only_for_the_page_that_registered_it() {
        let mut providers = AnimationProviders::default();
        let worker = worker(1);
        assert!(providers.register(worker, page(1), "first"));

        assert!(!providers.register(worker, page(2), "another's"));
        assert_eq!(providers.unregister(worker, page(2)), None);
        assert_eq!(providers.get(worker), Some(&"first"));
        assert_eq!(providers.page_of(worker), Some(page(1)));

        assert!(providers.register(worker, page(1), "again"));
        assert_eq!(providers.unregister(worker, page(1)), Some("again"));
        assert_eq!(providers.get(worker), None);
    }

    #[test]
    fn a_page_that_goes_takes_only_its_own_providers() {
        let mut providers = AnimationProviders::default();
        let (mine, others) = (worker(1), worker(2));
        providers.register(mine, page(1), ());
        providers.register(others, page(2), ());

        assert_eq!(providers.remove_page(page(1)), vec![mine]);
        assert_eq!(providers.page_of(mine), None);
        assert_eq!(providers.page_of(others), Some(page(2)));
    }
}
