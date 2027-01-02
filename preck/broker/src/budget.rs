// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One budget of descriptors of the first process for **all content processes together** (#532).
//!
//! What a content process may make the first process hold is bounded for each process
//! ([`crate::AnswerBounds`]), but a few processes at their bounds together have more than the
//! first process may have open. So every descriptor that is held for a content process is also
//! taken from one [`DescriptorBudget`], which is the first process's limit less a **reserve**
//! (a quarter) that no content process can take: the first process's own files, sockets and
//! services, and the descriptors of a message while it is being read.
//!
//! The first half of the budget is for whoever asks. Above it, a process may hold at most **half
//! of what the others leave**, never more than [`GUARANTEED_DESCRIPTORS`] and never less than
//! [`LEAST_DESCRIPTORS`]: processes that are at their bounds leave room for the next one.
//!
//! What a closed process still holds (requests that its cancel has not ended) counts against the
//! share of every later process of the same site, so that a site does not start again with a
//! fresh share while its old requests live.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use servo_url::Host;

/// What one sender of a content process costs the first process: three descriptors for the
/// channel that answers into it ([`crate::answers`]) and one for what the answer waits for (a
/// connection of the network, a file).
pub const DESCRIPTORS_OF_A_SENDER: usize = 4;

/// What a channel that the first process makes to have an answer pass through it costs: the one
/// that watches a fetch's answer, and each one that an answer to another message comes back on.
pub const DESCRIPTORS_OF_A_CHANNEL: usize = 2;

/// What a content process costs before it has asked for anything: the receiving ends of its
/// gates and the threads that answer it (32), and its own allowance for queued shared memory
/// ([`QUEUED_REGIONS_OF_A_PROCESS`]).
pub const DESCRIPTORS_OF_A_PROCESS: usize = 32 + QUEUED_REGIONS_OF_A_PROCESS;

/// How many pieces of shared memory may wait in a process's queues (answers and ports together)
/// whatever the rest of the budget holds: the process's own allowance, charged when it starts.
/// Only what is over it is asked of the shared budget. So a process that reads what it is sent
/// gets its read-back and the body of its form also when others have filled the budget.
pub const QUEUED_REGIONS_OF_A_PROCESS: usize = 16;

/// How many descriptors a process that is over the shared half of the budget may still hold, when
/// the others leave room for twice as many. An honest page stays below it: a content process has
/// at most 100 fetches under way and 16 ahead of them (`net_traits::MOST_FETCHES_AT_ONCE`,
/// `MOST_FETCHES_AHEAD`), of 6 descriptors at the most, [`MOST_PREFETCHES`] prefetches of 4,
/// [`MOST_WEBSOCKETS`] WebSockets of 7 and [`MOST_DATAGRAM_SOCKETS`] datagram sockets of 8.
/// No more than 1,024, so that of 8,192 three processes in a row can have all of it.
pub const GUARANTEED_DESCRIPTORS: usize = 1016;

/// What a process may hold above the shared half even when the others have left little.
pub const LEAST_DESCRIPTORS: usize = 96;

/// How many prefetches of one process are under way at once. A prefetch carries no sender, so
/// nothing else counts it, and it is only a hint: what is over this is dropped. It is small, so
/// that what a page reads ahead does not take the share of the requests that it then makes.
pub const MOST_PREFETCHES: usize = 16;

/// How many WebSockets one process has at once. A WebSocket takes no turn (it may stay open for
/// as long as the page does), so this is what keeps a process within
/// [`GUARANTEED_DESCRIPTORS`].
pub const MOST_WEBSOCKETS: usize = 32;

/// How many datagram sockets one process has at once.
pub const MOST_DATAGRAM_SOCKETS: usize = 4;

/// One of a bounded number of things that a process has at once, given back when dropped.
#[derive(Debug)]
pub(crate) struct Slot(Arc<AtomicUsize>);

impl Slot {
    /// One more of those that `count` counts, unless there are `most`.
    pub(crate) fn take(count: &Arc<AtomicUsize>, most: usize) -> Option<Slot> {
        if count.fetch_add(1, Ordering::Relaxed) >= most {
            count.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        Some(Slot(Arc::clone(count)))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The most descriptors that one message can carry (Linux's `SCM_MAX_FD`).
#[cfg(target_os = "linux")]
const MOST_IN_ONE_MESSAGE: u64 = 253;

/// The most that may be in flight in answers to all content processes together, for a first
/// process that may have `limit` descriptors open (check 39, #532).
///
/// Linux refuses a send of a descriptor when the user has more in flight than the **sender's**
/// limit. The children can bring the count to their own limit (`preck_process::child_limit`)
/// and one message more. Of the room that this leaves under the first process's limit the
/// answers have half, and at most a quarter of the limit:
/// `min(limit / 4, (limit - child_limit - 253) / 2)`, which is 1,921 of 8,192 and 129 of 4,096.
/// The other half is for the messages that are written whatever the total says, and for the
/// first process's own. A first process whose children are not limited has no room to work
/// out, and gets the quarter.
fn most_in_flight(limit: u64) -> u64 {
    let quarter = limit / 4;
    #[cfg(target_os = "linux")]
    if let Some(children) = preck_process::child_limit(limit) {
        return quarter.min(limit.saturating_sub(children + MOST_IN_ONE_MESSAGE) / 2);
    }
    quarter
}

/// The descriptors of the first process that content processes may use, all of them together.
#[derive(Debug)]
pub struct DescriptorBudget {
    /// The most that all processes together may hold: the limit less the reserve.
    most: usize,
    /// How much of `most` is for whoever asks.
    shared: usize,
    used: AtomicUsize,
    /// The most that may be in flight for all content processes together, and what is (see
    /// [`crate::flight`]). These descriptors are in no table of the first process, so they are
    /// not part of `used`.
    most_in_flight: usize,
    in_flight: AtomicUsize,
    /// What the closed processes of each site still hold.
    left: Mutex<HashMap<Host, Vec<Weak<AtomicUsize>>>>,
}

impl DescriptorBudget {
    /// The budget for a first process that may have `limit` descriptors open. A quarter of them
    /// is its reserve.
    pub fn for_limit(limit: u64) -> Arc<DescriptorBudget> {
        let in_flight = usize::try_from(most_in_flight(limit)).unwrap_or(usize::MAX);
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        DescriptorBudget::of(limit - limit / 4, in_flight)
    }

    /// No bound: for a test of the bounds of one process.
    pub fn unlimited() -> Arc<DescriptorBudget> {
        DescriptorBudget::of(usize::MAX, usize::MAX)
    }

    fn of(most: usize, most_in_flight: usize) -> Arc<DescriptorBudget> {
        Arc::new(DescriptorBudget {
            most,
            shared: most / 2,
            used: AtomicUsize::new(0),
            most_in_flight,
            in_flight: AtomicUsize::new(0),
            left: Mutex::default(),
        })
    }

    /// A process of `site` has been closed: what `own` still counts is charged to the share of
    /// the later processes of that site, until it is given back.
    pub(crate) fn leave(&self, site: &Host, own: &Arc<AtomicUsize>) {
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        // A counter that is 0 now may still grow: a `keepalive` request that is read late is
        // taken from it (#1061). So only those are forgotten that nothing holds any more.
        left.retain(|_, counts| {
            counts.retain(|count| count.strong_count() > 0);
            !counts.is_empty()
        });
        left.entry(site.clone())
            .or_default()
            .push(Arc::downgrade(own));
    }

    /// What the closed processes of `site` still hold.
    pub(crate) fn left_by(&self, site: &Host) -> usize {
        self.left
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(site)
            .map_or(0, |counts| {
                counts
                    .iter()
                    .filter_map(Weak::upgrade)
                    .map(|count| count.load(Ordering::Relaxed))
                    .sum()
            })
    }

    /// The budget of this process, the first: made from its limit on open descriptors when the
    /// first content process's record is, after the limit has been raised.
    pub fn of_this_process() -> Arc<DescriptorBudget> {
        static BUDGET: OnceLock<Arc<DescriptorBudget>> = OnceLock::new();
        Arc::clone(BUDGET.get_or_init(|| {
            DescriptorBudget::for_limit(
                preck_process::soft_limit().unwrap_or(preck_process::FIRST_PROCESS_DESCRIPTORS),
            )
        }))
    }

    /// The most that all content processes together may hold.
    pub fn most(&self) -> usize {
        self.most
    }

    /// What they hold now.
    pub fn used(&self) -> usize {
        self.used.load(Ordering::Relaxed)
    }

    /// The most that may be in flight in answers to all content processes together.
    pub fn most_in_flight(&self) -> usize {
        self.most_in_flight
    }

    /// What is in flight in them now.
    pub fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::Relaxed)
    }

    /// Count `cost` descriptors that are about to be in flight, if there is room for them, or
    /// whatever the total if `anyway`.
    pub(crate) fn put_in_flight(&self, cost: usize, anyway: bool) -> bool {
        // Added only if it fits, so that the count is never seen over the total for what was
        // then not taken.
        let mut before = self.in_flight.load(Ordering::Relaxed);
        loop {
            let after = before.saturating_add(cost);
            if !anyway && after > self.most_in_flight {
                return false;
            }
            match self.in_flight.compare_exchange_weak(
                before,
                after,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(now) => before = now,
            }
        }
    }

    /// They have been taken.
    pub(crate) fn taken(&self, cost: usize) {
        self.in_flight.fetch_sub(cost, Ordering::Relaxed);
    }

    /// Count `cost` descriptors that are held whatever the budget says (a process has started).
    pub(crate) fn charge(&self, cost: usize) {
        self.used.fetch_add(cost, Ordering::Relaxed);
    }

    pub(crate) fn release(&self, cost: usize) {
        self.used.fetch_sub(cost, Ordering::Relaxed);
    }

    /// Take `cost` descriptors for a process that holds `own` (which counts them too), or why it
    /// may not. `left` is what closed processes of its site still hold, which counts against its
    /// share.
    pub(crate) fn take(
        self: &Arc<Self>,
        own: &Arc<AtomicUsize>,
        left: usize,
        cost: usize,
    ) -> Result<HeldDescriptors, String> {
        let own_before = own.fetch_add(cost, Ordering::Relaxed) + left;
        // A loop of its own: `fetch_update` is deprecated, and `try_update` is newer than the
        // minimum Rust version.
        let mut used = self.used.load(Ordering::Relaxed);
        let taken = loop {
            let Some(after) = used.checked_add(cost).filter(|after| *after <= self.most) else {
                break Err(used);
            };
            if after > self.shared {
                let left_by_others = self.most - used.saturating_sub(own_before);
                let allowed = (left_by_others / 2).clamp(LEAST_DESCRIPTORS, GUARANTEED_DESCRIPTORS);
                if own_before + cost > allowed {
                    break Err(used);
                }
            }
            match self
                .used
                .compare_exchange_weak(used, after, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => break Ok(()),
                Err(now) => used = now,
            }
        };
        match taken {
            Ok(()) => Ok(HeldDescriptors {
                budget: Arc::clone(self),
                own: Arc::clone(own),
                cost,
            }),
            Err(used) => {
                own.fetch_sub(cost, Ordering::Relaxed);
                Err(format!(
                    "the content processes together hold {used} of the {} descriptors that the \
                     first process has for them, {own_before} of them for this one",
                    self.most
                ))
            },
        }
    }
}

/// Descriptors that are held for a content process, given back when this is dropped.
#[derive(Debug)]
pub struct HeldDescriptors {
    budget: Arc<DescriptorBudget>,
    own: Arc<AtomicUsize>,
    cost: usize,
}

impl Drop for HeldDescriptors {
    fn drop(&mut self) {
        self.budget.release(self.cost);
        self.own.fetch_sub(self.cost, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Take senders for one process until it is refused, at most `most` of them.
    fn fill(budget: &Arc<DescriptorBudget>, most: usize) -> Vec<HeldDescriptors> {
        let own = Arc::new(AtomicUsize::new(0));
        (0..most)
            .map_while(|_| budget.take(&own, 0, DESCRIPTORS_OF_A_SENDER).ok())
            .collect()
    }

    #[test]
    fn a_quarter_of_the_limit_is_the_first_process_own() {
        let budget = DescriptorBudget::for_limit(8192);
        assert_eq!(budget.most(), 6144);
        let processes: Vec<_> = (0..100).map(|_| fill(&budget, 1024)).collect();
        assert!(budget.used() <= 6144, "{}", budget.used());
        // And nearly all of it is to be had.
        assert!(budget.used() > 5900, "{}", budget.used());
        drop(processes);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn processes_at_their_bounds_leave_room_for_the_next() {
        let budget = DescriptorBudget::for_limit(8192);
        let taken: Vec<_> = (0..3).map(|_| fill(&budget, 1024)).collect();
        assert_eq!(taken[0].len(), 768, "the shared half");
        assert_eq!(taken[1].len(), GUARANTEED_DESCRIPTORS / 4);
        assert_eq!(taken[2].len(), GUARANTEED_DESCRIPTORS / 4);
        // The fourth gets half of what the three leave, still far more than an ordinary page.
        let left = 6144 - 3072 - 2 * GUARANTEED_DESCRIPTORS;
        assert_eq!(
            fill(&budget, 1024).len(),
            left / 2 / DESCRIPTORS_OF_A_SENDER
        );
    }

    #[test]
    fn four_processes_of_400_senders_have_them_all() {
        let budget = DescriptorBudget::for_limit(8192);
        // Each has 100 under way at once, as the content process does with fetches.
        for processes in 1..=4 {
            let taken: Vec<_> = (0..processes).map(|_| fill(&budget, 100)).collect();
            assert!(taken.iter().all(|taken| taken.len() == 100));
        }
    }

    /// The most that one honest page has under way fits in what a process is guaranteed.
    #[test]
    fn a_page_at_every_bound_is_within_its_guarantee() {
        let requests = (net_traits::MOST_FETCHES_AT_ONCE + net_traits::MOST_FETCHES_AHEAD) *
            (DESCRIPTORS_OF_A_SENDER + DESCRIPTORS_OF_A_CHANNEL);
        let prefetches = MOST_PREFETCHES * DESCRIPTORS_OF_A_SENDER;
        // The sender of its events, the callback they pass through, and the page's receiver.
        let websockets = MOST_WEBSOCKETS * (DESCRIPTORS_OF_A_SENDER + DESCRIPTORS_OF_A_CHANNEL + 1);
        // As a WebSocket, and the socket itself.
        let datagrams =
            MOST_DATAGRAM_SOCKETS * (DESCRIPTORS_OF_A_SENDER + DESCRIPTORS_OF_A_CHANNEL + 2);
        assert!(requests + prefetches + websockets + datagrams <= GUARANTEED_DESCRIPTORS);
    }

    #[test]
    fn what_a_closed_process_takes_afterwards_is_charged_to_its_site() {
        let budget = DescriptorBudget::for_limit(8192);
        let own = Arc::new(AtomicUsize::new(0));
        let site = Host::Domain("own.example".to_owned());
        budget.leave(&site, &own);
        let _held = budget
            .take(&own, 0, DESCRIPTORS_OF_A_SENDER)
            .expect("there is room");
        assert_eq!(budget.left_by(&site), 4);
    }

    #[test]
    fn what_is_refused_is_not_counted() {
        let budget = DescriptorBudget::for_limit(64);
        let own = Arc::new(AtomicUsize::new(0));
        assert!(budget.take(&own, 0, 49).is_err());
        assert_eq!((budget.used(), own.load(Ordering::Relaxed)), (0, 0));
        let held = budget.take(&own, 0, 48).expect("all of it");
        assert_eq!((budget.used(), own.load(Ordering::Relaxed)), (48, 48));
        drop(held);
        assert_eq!((budget.used(), own.load(Ordering::Relaxed)), (0, 0));
    }
}
