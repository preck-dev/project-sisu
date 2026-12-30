// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What an answer carries is counted until the process has taken it (check 39, #532).
//!
//! A descriptor in a message that nobody has read yet is **in flight**: Linux counts it for the
//! user of the process that wrote it, and keeps a region of shared memory allocated. So an
//! answer with descriptors in it is not done with when it has been written. Its writer keeps it
//! in a [`Flight`] until the socket says that nothing in it is unread, and **waits before the
//! next such answer** while the queue has as many in flight as it may. Nothing is dropped here:
//! what waits behind stays in the queue, under the queue's own bounds.
//!
//! Each queue of a process (its answers, and each of its ports) has a part of the process's
//! bounds of its own, and waits for nothing but its own: a script may be waiting for an answer
//! while it has not read its port. All processes together have a total besides
//! ([`DescriptorBudget`]). **A queue with nothing in flight always writes**, whatever the
//! totals say, so a process that reads is answered; the total may be passed by one message for
//! each queue.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use servo_base::generic_channel::Carried;

use crate::budget::DescriptorBudget;

/// The most descriptors that answers to one content process have in flight, in all its queues.
/// An honest page reads its answers as they come.
pub const MOST_IN_FLIGHT_OF_A_PROCESS: usize = 256;

/// The most bytes of shared memory that they have in flight. One larger answer is written when
/// its queue has nothing else in flight.
pub const MOST_BYTES_IN_FLIGHT_OF_A_PROCESS: usize = 16 * 1024 * 1024;

/// How often a writer with something in flight and nothing to write asks its sockets.
pub(crate) const LOOK_AGAIN: Duration = Duration::from_millis(20);

/// The part of a process's bounds that one of its queues has: a port's is an eighth, and the
/// answers have the three quarters that the two ports of a process leave.
#[derive(Clone, Copy)]
pub(crate) struct Share {
    pub(crate) descriptors: usize,
    pub(crate) bytes: usize,
}

impl Share {
    pub(crate) fn of_answers(descriptors: usize, bytes: usize) -> Share {
        Share {
            descriptors: descriptors - descriptors / 4,
            bytes: bytes - bytes / 4,
        }
    }

    pub(crate) fn of_a_port(descriptors: usize, bytes: usize) -> Share {
        Share {
            descriptors: descriptors / 8,
            bytes: bytes / 8,
        }
    }
}

/// What all queues of one process have in flight, for the log and the tests.
#[derive(Default)]
pub(crate) struct ProcessFlight {
    pub(crate) descriptors: AtomicUsize,
    pub(crate) bytes: AtomicUsize,
    pub(crate) most_descriptors: AtomicUsize,
    pub(crate) most_bytes: AtomicUsize,
    /// How often a writer found its queue at its bound and waited.
    pub(crate) waited: AtomicUsize,
}

/// What one queue has written and its receivers have not taken.
pub(crate) struct Flight {
    share: Share,
    budget: Arc<DescriptorBudget>,
    process: Arc<ProcessFlight>,
    /// Only the queue's writer takes this lock.
    held: Mutex<Held>,
    label: String,
    log: bool,
}

/// What one answer counts in the total of all processes, given back when this is dropped: also
/// when the write panics.
pub(crate) struct InTotal {
    budget: Arc<DescriptorBudget>,
    cost: usize,
}

impl Drop for InTotal {
    fn drop(&mut self) {
        self.budget.taken(self.cost);
    }
}

#[derive(Default)]
struct Held {
    answers: Vec<(Carried, InTotal)>,
    descriptors: usize,
    bytes: usize,
}

impl Flight {
    pub(crate) fn new(
        share: Share,
        budget: Arc<DescriptorBudget>,
        process: Arc<ProcessFlight>,
        label: String,
        log: bool,
    ) -> Flight {
        Flight {
            share,
            budget,
            process,
            held: Mutex::default(),
            label,
            log,
        }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.held().answers.is_empty()
    }

    /// Give back what has been taken since the last look.
    pub(crate) fn look(&self) {
        let mut held = self.held();
        let Held {
            answers,
            descriptors,
            bytes,
        } = &mut *held;
        answers.retain(|(answer, _)| {
            if !(answer.taken)() {
                return true;
            }
            *descriptors -= answer.descriptors;
            *bytes -= answer.bytes;
            self.process
                .descriptors
                .fetch_sub(answer.descriptors, Ordering::Relaxed);
            self.process
                .bytes
                .fetch_sub(answer.bytes, Ordering::Relaxed);
            false
        });
    }

    /// Wait until `answer` may be written, and count it. The writer calls this before the
    /// write, and [`Flight::written`] after it with what this returns.
    pub(crate) fn make_room(&self, answer: &Carried) -> InTotal {
        let mut pause = Duration::from_millis(1);
        let mut waited = false;
        loop {
            self.look();
            {
                let held = self.held();
                let empty = held.answers.is_empty();
                let fits = held.descriptors + answer.descriptors <= self.share.descriptors &&
                    held.bytes.saturating_add(answer.bytes) <= self.share.bytes;
                if (empty || fits) && self.budget.put_in_flight(answer.descriptors, empty) {
                    return InTotal {
                        budget: Arc::clone(&self.budget),
                        cost: answer.descriptors,
                    };
                }
            }
            if !waited {
                waited = true;
                if self.process.waited.fetch_add(1, Ordering::Relaxed) == 0 && self.log {
                    eprintln!(
                        "preck-broker: content process {}: the first process waits for it to \\
                         take what it was sent before it sends more (later waits are not logged)",
                        self.label
                    );
                }
            }
            thread::sleep(pause);
            pause = (pause * 2).min(LOOK_AGAIN);
        }
    }

    /// `answer` has been written: it is in flight until it is taken.
    pub(crate) fn written(&self, answer: Carried, in_total: InTotal) {
        let process = &self.process;
        let descriptors = process
            .descriptors
            .fetch_add(answer.descriptors, Ordering::Relaxed) +
            answer.descriptors;
        let bytes = process.bytes.fetch_add(answer.bytes, Ordering::Relaxed) + answer.bytes;
        process
            .most_descriptors
            .fetch_max(descriptors, Ordering::Relaxed);
        process.most_bytes.fetch_max(bytes, Ordering::Relaxed);
        let mut held = self.held();
        held.descriptors += answer.descriptors;
        held.bytes += answer.bytes;
        held.answers.push((answer, in_total));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A job that ends between the two, by a panic, leaves nothing in the total.
    #[test]
    fn what_is_not_written_is_given_back_to_the_total() {
        let budget = DescriptorBudget::unlimited();
        let flight = Flight::new(
            Share::of_answers(8, 8),
            Arc::clone(&budget),
            Arc::default(),
            "test".to_owned(),
            false,
        );
        let answer = Carried {
            descriptors: 2,
            bytes: 0,
            taken: Box::new(|| false),
        };
        let in_total = flight.make_room(&answer);
        assert_eq!(budget.in_flight(), 2);
        drop(in_total);
        assert_eq!(budget.in_flight(), 0);
    }
}
