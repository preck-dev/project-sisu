// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! When the person cleared what the network keeps, so that nothing that began before is stored
//! afterwards (`docs/design/kept-apart.md`, "What was under way").

use malloc_size_of_derive::MallocSizeOf;
use net_traits::pub_domains::is_address_of_sites;
use net_traits::third_party::NetworkPartition;
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use servo_url::ServoUrl;

/// A point between two clearings of one [`Clearings`]. The default is before all of them.
#[derive(Clone, Copy, Debug, Default, Eq, MallocSizeOf, Ord, PartialEq, PartialOrd)]
pub struct Moment(u64);

/// What can be cleared by itself.
#[derive(Clone, Copy, Debug)]
pub enum Kept {
    /// The HTTP cache, in memory and on disk.
    Answers,
    Cookies,
    Hsts,
    Preflights,
    /// The HTTP clients, with their idle connections and TLS sessions.
    Connections,
}

/// The last clearing of each [`Kept`].
type Last = [Moment; Kept::Connections as usize + 1];

#[derive(Default)]
struct Noted {
    /// Goes up by one with each clearing.
    now: Moment,
    everything: Last,
    /// By the name of the site. It grows only with the sites that the person clears.
    sites: FxHashMap<String, Last>,
}

impl Noted {
    fn is_cleared(
        &self,
        began: Moment,
        kept: Kept,
        is_of_sites: impl FnOnce(&[String]) -> bool,
    ) -> bool {
        if self.everything[kept as usize] > began {
            return true;
        }
        let names: Vec<String> = self
            .sites
            .iter()
            .filter(|(_, last)| last[kept as usize] > began)
            .map(|(name, _)| name.clone())
            .collect();
        !names.is_empty() && is_of_sites(&names)
    }
}

/// The clearings of one [`HttpState`](crate::http_loader::HttpState).
///
/// Who clears notes it first and then empties the store. Who stores something asks here whether
/// it was cleared since it began, and the clearing cannot be noted between the answer and the
/// storing ([`Self::unless_cleared`]). So it is either not stored, or there to be cleared. The disk
/// cache, whose answers come back into memory, is held from before the noting until it is emptied.
#[derive(Default)]
pub struct Clearings(RwLock<Noted>);

impl Clearings {
    /// The moment that what begins now notes.
    pub fn now(&self) -> Moment {
        self.0.read().now
    }

    /// Note that `kept` is cleared: all of it, or what is of the sites that are named `sites`. To
    /// be called before anything is taken out of the store.
    pub fn note(&self, kept: &[Kept], sites: Option<&[String]>) {
        let mut noted = self.0.write();
        noted.now.0 += 1;
        let now = noted.now;
        let mark = |last: &mut Last| {
            for kept in kept {
                last[*kept as usize] = now;
            }
        };
        match sites {
            None => mark(&mut noted.everything),
            Some(names) => {
                for name in names {
                    mark(noted.sites.entry(name.clone()).or_default());
                }
            },
        }
    }

    /// Whether `kept` was cleared after `began`, as a whole or for sites that `is_of_sites` says
    /// yes to. It is given their names, and is to have the rule by which the store is cleared.
    pub fn is_cleared(
        &self,
        began: Moment,
        kept: Kept,
        is_of_sites: impl FnOnce(&[String]) -> bool,
    ) -> bool {
        self.0.read().is_cleared(began, kept, is_of_sites)
    }

    /// Call `store`, which puts something into `kept`, unless [`Self::is_cleared`]. No clearing is
    /// noted while it runs, so it must not use these [`Clearings`] itself.
    pub fn unless_cleared<T>(
        &self,
        began: Moment,
        kept: Kept,
        is_of_sites: impl FnOnce(&[String]) -> bool,
        store: impl FnOnce() -> T,
    ) -> Option<T> {
        let noted = self.0.read();
        (!noted.is_cleared(began, kept, is_of_sites)).then(store)
    }
}

/// Whether what a request of `partition` to `url` left goes with the sites that are named
/// `names`: what they keep, and what their servers answered to any other.
pub(crate) fn is_of_sites(partition: &NetworkPartition, url: &ServoUrl, names: &[String]) -> bool {
    partition.is_of_sites(names) || is_address_of_sites(url, names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_a(names: &[String]) -> bool {
        names.contains(&"a.test".to_owned())
    }

    fn is_b(names: &[String]) -> bool {
        names.contains(&"b.test".to_owned())
    }

    #[test]
    fn a_clearing_counts_for_what_began_before_it_and_for_what_it_cleared() {
        let clearings = Clearings::default();
        let before = clearings.now();
        assert!(!clearings.is_cleared(before, Kept::Cookies, is_a));

        clearings.note(&[Kept::Cookies], Some(&["a.test".to_owned()]));
        let between = clearings.now();
        assert!(clearings.is_cleared(before, Kept::Cookies, is_a));
        assert!(!clearings.is_cleared(before, Kept::Cookies, is_b));
        assert!(!clearings.is_cleared(before, Kept::Answers, is_a));
        assert!(!clearings.is_cleared(between, Kept::Cookies, is_a));

        // A later clearing of another site takes nothing back.
        clearings.note(&[Kept::Cookies], Some(&["b.test".to_owned()]));
        assert!(clearings.is_cleared(before, Kept::Cookies, is_a));
        assert!(!clearings.is_cleared(between, Kept::Cookies, is_a));
        assert!(clearings.is_cleared(between, Kept::Cookies, is_b));

        clearings.note(&[Kept::Answers, Kept::Preflights], None);
        for kept in [Kept::Answers, Kept::Preflights] {
            assert!(clearings.is_cleared(between, kept, |_| false));
            assert!(!clearings.is_cleared(clearings.now(), kept, |_| true));
        }
        assert!(!clearings.is_cleared(between, Kept::Hsts, |_| true));
        assert!(!clearings.is_cleared(between, Kept::Connections, |_| true));
    }

    #[test]
    fn what_was_cleared_is_not_stored() {
        let clearings = Clearings::default();
        let began = clearings.now();
        let store = || clearings.unless_cleared(began, Kept::Hsts, is_a, || "stored");
        assert_eq!(store(), Some("stored"));
        clearings.note(&[Kept::Hsts], Some(&["a.test".to_owned()]));
        assert_eq!(store(), None);
    }
}
