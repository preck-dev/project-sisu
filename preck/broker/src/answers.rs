// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The answers that the first process writes into the senders of a content process (F31 of
//! `docs/design/process-broker.md`, issue #511).
//!
//! A message of a content process often carries a sender for its answer (a reply channel, a
//! callback), and a thread of the first process writes the answer into it. A **send into a Unix
//! socket whose buffer is full waits** until the process has read. A process that keeps the
//! receiving end and never reads would stop that thread: the constellation's, the WebGL thread,
//! the network's, and every page with it.
//!
//! The gates read each message of a process inside a scope ([`Answers::channel`] gives the scope
//! of one gate of one process, `servo_base::generic_channel::read_answers_through`), and every
//! sender that a gate reads is replaced, as it is read, by one that the first process makes:
//!
//! ```text
//!  thread of the first process --send--> [ the first process's sender ]
//!        (never waits for the process)          |  read at once by the process's own router
//!                                               v
//!     [ queue: MOST_UNSENT_BYTES and MOST_LARGE_UNSENT_BYTES, never waited for ]
//!                                               |  the process's own writer thread
//!                                               v
//!                          [ the sender that the content process wrote ]
//! ```
//!
//! * **What waits is one thread for each process**, the writer: a process that does not read
//!   stops its own answers and nobody else's.
//! * **What is queued is bounded in bytes** ([`MOST_UNSENT_BYTES`], with what each answer costs
//!   besides its size). An answer that does not fit there waits under a second bound,
//!   [`MOST_LARGE_UNSENT_BYTES`] (issue #1617). An answer that fits under neither is dropped
//!   **and the sender it was for is closed**: the answers that were queued before it are written,
//!   and then the process sees the channel close. A stream of answers has no piece missing in the
//!   middle. A fetch is also **ended in a network error** ([`EndOfStream`]), because a content
//!   process has one sender for all its fetches and does not see it close. A fetch whose answer is
//!   cut in the first process is ended so too ([`crate::resource`], issue #1656). A process that
//!   has not read what waits for it cannot use up the first process's memory. **A write that fails
//!   closes its sender too**, after the same error: on Windows a large answer that the process does
//!   not take in time is given up (`preck_process::LARGE_SEND_LIMIT`), and nothing else of its
//!   stream is written. Each copy of a sender that the process sends is a stream of its own.
//! * **What the first process holds for the process is bounded.** A sender that the process
//!   writes costs the first process three descriptors (the sender that the process wrote, the one
//!   that the first process's threads answer into, and the end that the process's router reads),
//!   and a route of the router, until the first process has dropped every copy of the sender it
//!   answers into **and every answer queued into it has been written or dropped**. A process may
//!   have [`AnswerBounds::channels`] at once, sized from the first process's limit on open
//!   descriptors, and no gate of it more than [`AnswerBounds::per_channel`] of them, so that
//!   what a page keeps waiting on one channel (hundreds of fetches in flight) does not turn away
//!   the requests of the others.
//! * **A message that carries a sender over a bound is turned away whole**: the gate reads the
//!   message to its end (every descriptor in it is taken out), and then refuses it
//!   ([`ChannelAnswers::refuse_whole`]); a message that is owed an answer (a fetch) is answered
//!   with the refusal, through the queue, never by the gate's own thread.
//! * **An IndexedDB request is never left without an answer** (#1628). A page may have any number
//!   of them under way: from three quarters of the gate's bound a request is answered with an
//!   error (`QuotaExceededError`), and the rest of the gate is for commits, aborts and the like.
//!   That rest is no guarantee: a refused request keeps its place until its error is written,
//!   so a burst of them can fill it for a moment, and a commit or abort that comes then is
//!   turned away, with the same error.
//! * **An answer owed for a message turned away keeps only the sender and what is written into
//!   it** ([`crate::Owed`], #1731), is counted in the queue's bytes with the answer's size, and
//!   its descriptor is taken from the budget ([`DescriptorBudget`]). A gate owes only so many,
//!   and with no descriptor left only the one in hand; it reads no further until the process
//!   takes them.
//!
//! **What an answer carries is counted until the process has taken it** (#532, see
//! [`crate::flight`]): on Linux the writer keeps count of the descriptors in the answers that it
//! has written and that are unread, and waits at the bound.
//!
//! Windows: a send into a pipe whose buffer is full waits as one into a socket does, and the gates
//! read and replace in the same way (since #510). The handles of a message that no gate has read
//! yet are in the first process there; the `ipc-channel` fork bounds them
//! (`MOST_IN_TRANSIT_FOR_A_CHILD`).

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::Instant;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TrySendError, unbounded};
use ipc_channel::router::RouterProxy;
use net_traits::request::RequestId;
use net_traits::{FetchResponseMsg, NetworkError, ResourceFetchTiming, ResourceTimingType};
use servo_base::generic_channel::{
    AnswerJob, AnswerOutbox, AnswerPlace, AnswerScope, AnswerScopeGuard, Carried, EndOfStream,
    LaterScope, read_answers_through, take_region_not_made,
};
use servo_url::Host;

use crate::budget::{
    DESCRIPTORS_OF_A_PROCESS, DESCRIPTORS_OF_A_SENDER, DescriptorBudget, HeldDescriptors,
    MOST_DATAGRAM_SOCKETS, MOST_PREFETCHES, MOST_WEBSOCKETS, QUEUED_REGIONS_OF_A_PROCESS, Slot,
};
use crate::flight::{
    Flight, LOOK_AGAIN, MOST_BYTES_IN_FLIGHT_OF_A_PROCESS, MOST_IN_FLIGHT_OF_A_PROCESS,
    ProcessFlight, Share,
};
use crate::ports::{MOST_WAITING_PORT_BYTES, WaitingPortMessages};

/// How many senders that a content process wrote the first process may answer into at once, at
/// the most. Each is a channel of the first process from the moment its message is read until the
/// first process has let go of it and every answer queued into it is written: **three
/// descriptors** of the first process, so this is also a bound on the descriptors that a process
/// makes the first process hold: 3,072 of the 8,192 that the first process has. A page that has
/// 400 fetches in flight at once (a gallery) holds 400 of them. The number is lower for a first
/// process with a lower limit ([`AnswerBounds::for_descriptor_limit`]).
pub const MOST_ANSWER_CHANNELS: usize = 1024;

/// How much may wait for a content process to read the answers before it, in bytes of the
/// answers and what each costs besides ([`servo_base::generic_channel::ANSWER_OVERHEAD`]). A
/// process that has not read this much has stopped reading. The answers of an honest process are
/// read as they come, by a thread that does nothing else: 20,000 answers of 64 bytes, 4,000 of
/// 64 KiB, are written without a drop.
pub const MOST_UNSENT_BYTES: usize = 32 * 1024 * 1024;

/// How much may wait **besides** [`MOST_UNSENT_BYTES`] in answers that do not fit there (issue
/// #1617). A `data:` address of 100 MiB is answered with two messages of that size, the response
/// (which names the address) and the body, and the second is made while the first is still being
/// written. An answer that comes to an empty queue is taken whatever its size. A process that does
/// not read makes the first process keep 32 MiB, and 256 MiB or one larger answer, and the ends of
/// the streams that were cut.
pub const MOST_LARGE_UNSENT_BYTES: usize = 256 * 1024 * 1024;

/// The same bound for the messages of message ports, which are counted apart: all that was kept
/// for a port ([`MOST_WAITING_PORT_BYTES`]) is handed over at once, with what is sent behind it,
/// and none of that may be dropped, nor make another answer be dropped.
pub const MOST_UNSENT_PORT_BYTES: usize = MOST_WAITING_PORT_BYTES + MOST_UNSENT_BYTES;

/// The bounds of one process's answers: [`MOST_ANSWER_CHANNELS`] and [`MOST_UNSENT_BYTES`], unless
/// the first process's limit on descriptors is lower, or a test asks for fewer, so that it does
/// not have to fill what an engine's process may fill.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AnswerBounds {
    /// How many senders that the process wrote the first process answers into at once.
    pub channels: usize,
    /// How many of them one gate (one channel of the process) may hold: less than `channels`, so
    /// that the others always have room.
    pub per_channel: usize,
    /// How many bytes of answers wait for the process to read the ones before them.
    pub unsent_bytes: usize,
    /// How many bytes more wait in answers that do not fit in `unsent_bytes`. With 0, only an
    /// answer that comes to an empty queue may be over `unsent_bytes`.
    pub large_unsent_bytes: usize,
    /// How many descriptors in written answers may be unread ([`MOST_IN_FLIGHT_OF_A_PROCESS`]),
    /// three quarters of them for the answers and an eighth for each port.
    pub in_flight: usize,
    /// How many bytes of shared memory in them ([`MOST_BYTES_IN_FLIGHT_OF_A_PROCESS`]).
    pub in_flight_bytes: usize,
}

impl AnswerBounds {
    /// The bounds for a first process that may have `limit` descriptors open: the senders of one
    /// process take at most a third of them, three descriptors each (so a limit of 8,192 gives
    /// [`MOST_ANSWER_CHANNELS`]), and one gate at most three quarters of those.
    pub fn for_descriptor_limit(limit: u64) -> AnswerBounds {
        let third = usize::try_from(limit / 8).unwrap_or(usize::MAX);
        AnswerBounds::with_channels(third.clamp(8, MOST_ANSWER_CHANNELS))
    }

    /// The bounds for a process that may have `channels` senders open (three quarters of them in
    /// one gate).
    pub fn with_channels(channels: usize) -> AnswerBounds {
        AnswerBounds {
            channels,
            per_channel: (channels * 3 / 4).max(1),
            unsent_bytes: MOST_UNSENT_BYTES,
            large_unsent_bytes: MOST_LARGE_UNSENT_BYTES,
            in_flight: MOST_IN_FLIGHT_OF_A_PROCESS,
            in_flight_bytes: MOST_BYTES_IN_FLIGHT_OF_A_PROCESS,
        }
    }
}

impl Default for AnswerBounds {
    /// For the limit on descriptors that this process has now: the first process raises it when
    /// it starts in several processes (`preck_process::raise_own_limit`), so that it is 8,192
    /// (or the hard limit, if lower) when a content process's record is made.
    fn default() -> AnswerBounds {
        AnswerBounds::for_descriptor_limit(
            preck_process::soft_limit().unwrap_or(preck_process::FIRST_PROCESS_DESCRIPTORS),
        )
    }
}

/// What the threads that answer, and the process's own threads, share.
#[derive(Default)]
struct Counters {
    /// Senders that the process wrote and that the first process still answers into, or has an
    /// answer queued into.
    open: AtomicUsize,
    /// Answers in the queue or being written.
    unsent: AtomicUsize,
    /// Bytes of answers in the queue or being written.
    unsent_bytes: AtomicUsize,
    /// The part of those bytes that is under the queue's bound.
    bounded_bytes: AtomicUsize,
    /// The part that is under the bound of the large answers.
    large_bytes: AtomicUsize,
    /// The same of the messages of message ports.
    unsent_port_bytes: AtomicUsize,
    /// The first site that the process was given: what it leaves behind when it is closed is
    /// charged to the later processes of that site.
    site: OnceLock<Host>,
    /// Answers dropped because the queue was full.
    dropped: AtomicUsize,
    /// Messages dropped alone, for lack of room for their shared memory.
    dropped_alone: AtomicUsize,
    /// Answers that the writer has written (or found nobody to read).
    written: AtomicUsize,
    /// Senders that were not admitted, because the process had too many already (the message
    /// that carried one was turned away, and so nothing is owed for it but its refusal).
    turned_away: AtomicUsize,
    /// Descriptors that the first process holds for the process, out of the budget of all
    /// content processes.
    descriptors: Arc<AtomicUsize>,
    /// Prefetches and WebSockets that are under way.
    prefetches: Arc<AtomicUsize>,
    websockets: Arc<AtomicUsize>,
    datagram_sockets: Arc<AtomicUsize>,
    /// The messages that wait for ports (check 56).
    port_messages: Arc<WaitingPortMessages>,
    /// What the process's queues have written and it has not taken.
    flight: Arc<ProcessFlight>,
}

/// Counts a sender that the process wrote until the first process lets go of it and nothing is
/// queued into it any more.
struct Open {
    counters: Arc<Counters>,
    channel: Arc<AtomicUsize>,
    /// Its descriptors in the budget, given back with it.
    _descriptors: HeldDescriptors,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.counters.open.fetch_sub(1, Ordering::Relaxed);
        self.channel.fetch_sub(1, Ordering::Relaxed);
    }
}

/// What an answer in the queue still holds: its place in the counts, given back when it has been
/// written or when it is dropped without being written.
///
/// A region of shared memory is counted once for **each queued answer** that holds it, also when
/// several hold the same one (a font's, through its `Arc`) and the first process has one
/// descriptor for them all: the count is never under what is held, and may be over it.
struct Charge {
    counters: Arc<Counters>,
    bytes: usize,
    part: Part,
    port_messages: bool,
    /// The shared memory of the answer, held until the answer is written.
    _regions: HeldRegions,
}

/// Where the shared memory of a queued answer is counted, a descriptor of the first process for
/// each piece: all of it in the process's allowance, or all of it in the shared budget.
#[derive(Default)]
struct HeldRegions {
    _allowed: Option<Allowed>,
    _descriptors: Option<HeldDescriptors>,
}

/// A process's own allowance for queued shared memory ([`QUEUED_REGIONS_OF_A_PROCESS`]), which
/// its queues have together. It is in the budget from the start of the process until the last
/// queue and the last queued answer that uses it are gone.
struct Allowance {
    /// One lock for both counts: the queues share the allowance, each with a lock of its own.
    used: Mutex<InUse>,
    budget: Arc<DescriptorBudget>,
}

/// What is taken of an [`Allowance`].
#[derive(Clone, Copy, Default)]
struct InUse {
    all: usize,
    /// The part of `all` that posted messages and messages of ports hold: at most
    /// [`MOST_REGIONS_OF_PAGE_MESSAGES`].
    of_pages: usize,
}

/// How much of the allowance posted messages (broadcasts too) and messages of ports have
/// together: a page, which may be another one, chooses what they carry, so the rest is left for
/// a form's body and for other answers, whose loss stops a port or closes a sender.
const MOST_REGIONS_OF_PAGE_MESSAGES: usize = QUEUED_REGIONS_OF_A_PROCESS / 2;

impl Allowance {
    fn new(budget: Arc<DescriptorBudget>) -> Arc<Allowance> {
        budget.charge(QUEUED_REGIONS_OF_A_PROCESS);
        Arc::new(Allowance {
            used: Mutex::default(),
            budget,
        })
    }

    /// `regions` of the allowance for a message, if it has them left; `of_a_page` for a posted
    /// message or a message of a port. What does not fit changes neither count.
    fn take(self: &Arc<Self>, regions: usize, of_a_page: bool) -> Option<Allowed> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let mut after = *used;
        after.all = after
            .all
            .checked_add(regions)
            .filter(|all| *all <= QUEUED_REGIONS_OF_A_PROCESS)?;
        if of_a_page {
            after.of_pages = after
                .of_pages
                .checked_add(regions)
                .filter(|of_pages| *of_pages <= MOST_REGIONS_OF_PAGE_MESSAGES)?;
        }
        *used = after;
        Some(Allowed {
            allowance: Arc::clone(self),
            regions,
            of_a_page,
        })
    }
}

impl Drop for Allowance {
    fn drop(&mut self) {
        self.budget.release(QUEUED_REGIONS_OF_A_PROCESS);
    }
}

/// A part of an [`Allowance`], given back when dropped.
struct Allowed {
    allowance: Arc<Allowance>,
    regions: usize,
    of_a_page: bool,
}

impl Drop for Allowed {
    fn drop(&mut self) {
        let mut used = self
            .allowance
            .used
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        used.all -= self.regions;
        if self.of_a_page {
            used.of_pages -= self.regions;
        }
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.counters.unsent.fetch_sub(1, Ordering::Relaxed);
        self.counters
            .waiting_bytes(self.port_messages)
            .fetch_sub(self.bytes, Ordering::Relaxed);
        if let Some(part) = self.counters.part(self.part) {
            part.fetch_sub(self.bytes, Ordering::Relaxed);
        }
    }
}

/// Which bound an answer waits under.
#[derive(Clone, Copy)]
enum Part {
    /// The queue's bound.
    Bounded,
    /// The bound of the large answers.
    Large,
    /// Neither: port messages, and the end of a stream that was cut.
    Neither,
}

impl Counters {
    fn part(&self, part: Part) -> Option<&AtomicUsize> {
        match part {
            Part::Bounded => Some(&self.bounded_bytes),
            Part::Large => Some(&self.large_bytes),
            Part::Neither => None,
        }
    }

    /// The count that an answer's bytes are in.
    fn waiting_bytes(&self, port_messages: bool) -> &AtomicUsize {
        if port_messages {
            &self.unsent_port_bytes
        } else {
            &self.unsent_bytes
        }
    }
}

/// The queue of one kind of thing that waits for a content process, and the thread that writes it:
/// the answers into the senders that the process wrote (one for the process), and the messages
/// into one of the ports that it reads (one for each port, see [`ProcessSender`]). Each has a
/// writer of its own, so that what one is stopped by is never in front of what another has to
/// write: a script port that is full must not hold up the answer that a script waits for.
struct Outbox {
    counters: Arc<Counters>,
    label: String,
    /// What the queue holds, for the log and the thread's name.
    what: &'static str,
    log: bool,
    unsent_bytes_bound: usize,
    large_bytes_bound: usize,
    /// Where the shared memory of what is queued is counted first, and the budget above it.
    allowance: Arc<Allowance>,
    /// The counts of the process's answers, which hold its share of the budget and its site: a
    /// port's queue counts its shared memory there, and the rest in `counters`.
    process: Arc<Counters>,
    /// `None` once the process is gone: nothing more is queued.
    queue: Mutex<Option<Sender<AnswerJob>>>,
    /// The writer's end, until the thread that takes it is started.
    writer: Mutex<Option<Receiver<AnswerJob>>>,
    /// What the writer has written and is not taken yet.
    flight: Arc<Flight>,
}

impl Outbox {
    #[expect(clippy::too_many_arguments)]
    fn new(
        label: &str,
        what: &'static str,
        log: bool,
        unsent_bytes_bound: usize,
        large_bytes_bound: usize,
        allowance: Arc<Allowance>,
        process: Option<Arc<Counters>>,
        share: Share,
    ) -> Arc<Outbox> {
        let (queue, writer) = unbounded();
        let counters = Arc::new(Counters::default());
        let process = process.unwrap_or_else(|| Arc::clone(&counters));
        let flight = Arc::new(Flight::new(
            share,
            Arc::clone(&allowance.budget),
            Arc::clone(&process.flight),
            label.to_owned(),
            log,
        ));
        Arc::new(Outbox {
            flight,
            process,
            counters,
            label: label.to_owned(),
            what,
            log,
            unsent_bytes_bound,
            large_bytes_bound,
            allowance,
            queue: Mutex::new(Some(queue)),
            writer: Mutex::new(Some(writer)),
        })
    }
}

impl AnswerOutbox for Outbox {
    fn submit(
        &self,
        job: AnswerJob,
        bytes: usize,
        regions: usize,
        lone: bool,
        carried: Option<Carried>,
    ) -> bool {
        self.enqueue(job, bytes, regions, false, lone, carried)
    }

    fn submit_port_messages(
        &self,
        job: AnswerJob,
        bytes: usize,
        regions: usize,
        carried: Option<Carried>,
    ) -> bool {
        self.enqueue(job, bytes, regions, true, true, carried)
    }

    fn submit_end(&self, job: AnswerJob, bytes: usize) -> bool {
        // The writer is there: an end comes after an answer that was not queued.
        let queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(queue) = queue.as_ref() else {
            return false;
        };
        self.push(
            queue,
            job,
            bytes,
            Part::Neither,
            false,
            HeldRegions::default(),
        )
    }
}

impl Outbox {
    /// Put `job` into the queue; it keeps `regions` pieces of shared memory until it is written.
    ///
    /// `lone`: without room for its `regions` the job is dropped alone and the queue goes on,
    /// which is `true` here: the caller has nothing to close.
    #[expect(clippy::fn_params_excessive_bools)]
    fn enqueue(
        &self,
        job: AnswerJob,
        bytes: usize,
        regions: usize,
        port_messages: bool,
        lone: bool,
        carried: Option<Carried>,
    ) -> bool {
        // The writer thread is started by the first answer, and not before: a process that is
        // never answered into a sender of its own costs nothing.
        if let Some(receiver) = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let flight = Arc::clone(&self.flight);
            let spawned = thread::Builder::new()
                .name(format!("Gate:{}", self.what))
                .spawn(move || {
                    // On Windows a `send` of the first process to a child otherwise returns
                    // before the message is written. This thread serves one child only, and
                    // ends its stream when a write fails, so it waits for each write.
                    #[cfg(windows)]
                    ipc_channel::platform::broker::let_sends_of_this_thread_wait();
                    // Ends when the queue has no sender any more (the process is gone and the
                    // first process has dropped every sender that it answers into) and nothing
                    // that was written is unread: what is in flight stays counted until then,
                    // wherever the receiving end has got to.
                    // The look is by the clock and not by a quiet queue: jobs that come less than
                    // `LOOK_AGAIN` apart must not put it off.
                    let mut looked = Instant::now();
                    loop {
                        let job = if flight.is_empty() {
                            receiver.recv().map_err(|_| RecvTimeoutError::Disconnected)
                        } else {
                            receiver.recv_timeout(LOOK_AGAIN.saturating_sub(looked.elapsed()))
                        };
                        match job {
                            Ok(job) => job(),
                            Err(RecvTimeoutError::Timeout) => {},
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                        if looked.elapsed() >= LOOK_AGAIN {
                            flight.look();
                            looked = Instant::now();
                        }
                    }
                    while !flight.is_empty() {
                        thread::sleep(LOOK_AGAIN);
                        flight.look();
                    }
                });
            if let Err(error) = spawned {
                eprintln!(
                    "preck-broker: content process {}: the first process could not start a thread \
                     that writes its {}: {error}",
                    self.label, self.what
                );
                *self.queue.lock().unwrap_or_else(PoisonError::into_inner) = None;
                return false;
            }
        }
        let queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(queue) = queue.as_ref() else {
            return false;
        };
        // An answer that fits under the queue's bound waits there, and one that does not, under
        // the bound of the large answers. An answer that comes to an empty queue is taken whatever
        // its size: a process that has read all it was sent must be able to receive one answer,
        // large as it is (the first process made it, and holds it already). Port messages are
        // counted apart, under their own bound.
        //
        // Room is taken only under the lock of the queue, so none is taken between the look and
        // the count. The writer only gives room back.
        let waiting = self.counters.waiting_bytes(port_messages);
        let held = waiting.load(Ordering::Relaxed);
        let fits = |counter: &AtomicUsize, bound: usize| {
            counter.load(Ordering::Relaxed).saturating_add(bytes) <= bound
        };
        let part = if port_messages {
            (held == 0 || fits(waiting, MOST_UNSENT_PORT_BYTES)).then_some(Part::Neither)
        } else if self.large_bytes_bound == 0 {
            (held == 0 || fits(waiting, self.unsent_bytes_bound)).then_some(Part::Bounded)
        } else if fits(&self.counters.bounded_bytes, self.unsent_bytes_bound) {
            Some(Part::Bounded)
        } else {
            (held == 0 || fits(&self.counters.large_bytes, self.large_bytes_bound))
                .then_some(Part::Large)
        };
        let Some(part) = part else {
            self.note_dropped(format_args!(
                "it has not read the {held} bytes that wait for it, and {bytes} more do not fit"
            ));
            return false;
        };
        let held = match self.hold_regions(regions, lone || port_messages) {
            Ok(held) => held,
            // The job is dropped here, and the queue takes what comes after it.
            Err(reason) if lone => {
                self.note_dropped_alone(&reason);
                return true;
            },
            Err(reason) => {
                self.note_dropped(format_args!("{reason}"));
                return false;
            },
        };
        let job = match carried {
            None => job,
            Some(carried) => {
                let flight = Arc::clone(&self.flight);
                Box::new(move || {
                    let in_total = flight.make_room(&carried);
                    job();
                    flight.written(carried, in_total);
                })
            },
        };
        self.push(queue, job, bytes, part, port_messages, held)
    }

    /// Count `regions` pieces of shared memory that are about to be queued: in the process's
    /// allowance (`of_a_page` as in [`Allowance::take`]), or else in the shared budget; or why
    /// neither takes them.
    fn hold_regions(&self, regions: usize, of_a_page: bool) -> Result<HeldRegions, String> {
        let mut held = HeldRegions::default();
        if regions == 0 {
            return Ok(held);
        }
        held._allowed = self.allowance.take(regions, of_a_page);
        if held._allowed.is_none() {
            let budget = &self.allowance.budget;
            let left = self
                .process
                .site
                .get()
                .map_or(0, |site| budget.left_by(site));
            held._descriptors = Some(budget.take(&self.process.descriptors, left, regions)?);
        }
        Ok(held)
    }

    /// Count a message that is dropped alone: the queue goes on. Only the first is logged: a
    /// page chooses how many there are.
    fn note_dropped_alone(&self, reason: &str) {
        if self.counters.dropped_alone.fetch_add(1, Ordering::Relaxed) == 0 && self.log {
            eprintln!(
                "preck-broker: content process {}: one of its {} is dropped, and only that one \
                 (later ones are not logged): {reason}",
                self.label, self.what
            );
        }
    }

    /// Put `job` into the queue, which has been found to have room for it.
    fn push(
        &self,
        queue: &Sender<AnswerJob>,
        job: AnswerJob,
        bytes: usize,
        part: Part,
        port_messages: bool,
        regions: HeldRegions,
    ) -> bool {
        if let Some(counter) = self.counters.part(part) {
            counter.fetch_add(bytes, Ordering::Relaxed);
        }
        self.counters.unsent.fetch_add(1, Ordering::Relaxed);
        self.counters
            .waiting_bytes(port_messages)
            .fetch_add(bytes, Ordering::Relaxed);
        let charge = Charge {
            counters: Arc::clone(&self.counters),
            bytes,
            part,
            port_messages,
            _regions: regions,
        };
        let counters = Arc::clone(&self.counters);
        let sent = queue.try_send(Box::new(move || {
            job();
            counters.written.fetch_add(1, Ordering::Relaxed);
            drop(charge);
        }));
        match sent {
            Ok(()) => true,
            // The queue has no end of its own (its bound is the bytes); a writer that is gone
            // drops the job, and the charge with it.
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                self.note_dropped(format_args!("the thread that writes them is gone"));
                false
            },
        }
    }

    fn note_dropped(&self, reason: std::fmt::Arguments<'_>) {
        if self.counters.dropped.fetch_add(1, Ordering::Relaxed) == 0 && self.log {
            eprintln!(
                "preck-broker: content process {}: one of its {} is dropped, and what comes after \
                 it: {reason}",
                self.label, self.what
            );
        }
    }
}

/// The scope of one content process: what its gates read their messages inside, so that the
/// senders in them are answered into without waiting (see the module). A gate reads inside the
/// scope of its own channel ([`Answers::channel`]).
pub struct Answers {
    counters: Arc<Counters>,
    outbox: Arc<Outbox>,
    bounds: AnswerBounds,
    label: String,
    log: bool,
    /// How many senders each gate holds (see [`AnswerBounds::per_channel`]).
    channels: Mutex<HashMap<&'static str, Arc<AtomicUsize>>>,
    /// A thread of the process's own that reads the answers of the first process's threads and
    /// puts them into the queue. Made with the first sender.
    router: OnceLock<RouterProxy>,
    closed: AtomicBool,
    /// What all content processes together may hold.
    budget: Arc<DescriptorBudget>,
}

impl Answers {
    pub(crate) fn new(
        label: &str,
        log: bool,
        bounds: AnswerBounds,
        budget: Arc<DescriptorBudget>,
    ) -> Answers {
        // The rest of DESCRIPTORS_OF_A_PROCESS is charged by the allowance.
        budget.charge(DESCRIPTORS_OF_A_PROCESS - QUEUED_REGIONS_OF_A_PROCESS);
        let share = Share::of_answers(bounds.in_flight, bounds.in_flight_bytes);
        let outbox = Outbox::new(
            label,
            "answers",
            log,
            bounds.unsent_bytes,
            bounds.large_unsent_bytes,
            Allowance::new(Arc::clone(&budget)),
            None,
            share,
        );
        Answers {
            counters: Arc::clone(&outbox.counters),
            outbox,
            bounds,
            label: label.to_owned(),
            log,
            channels: Mutex::new(HashMap::new()),
            router: OnceLock::new(),
            closed: AtomicBool::new(false),
            budget,
        }
    }

    /// The process holds `site` (the first one counts, see [`DescriptorBudget`]).
    pub(crate) fn set_site(&self, site: &Host) {
        let _ = self.counters.site.set(site.clone());
    }

    /// Take `cost` more descriptors from the budget for what the first process holds for this
    /// process besides the senders (what watches an answer), until the value is dropped; or why
    /// not.
    pub(crate) fn hold_descriptors(&self, cost: usize) -> Result<HeldDescriptors, String> {
        let left = self
            .counters
            .site
            .get()
            .map_or(0, |site| self.budget.left_by(site));
        self.budget.take(&self.counters.descriptors, left, cost)
    }

    /// What this process has waiting for ports.
    pub(crate) fn waiting_port_messages(&self) -> &Arc<WaitingPortMessages> {
        &self.counters.port_messages
    }

    /// A place for one more prefetch of this process (see [`crate::budget::MOST_PREFETCHES`]).
    pub(crate) fn prefetch_slot(&self) -> Option<Slot> {
        Slot::take(&self.counters.prefetches, MOST_PREFETCHES)
    }

    /// A place for one more datagram socket of this process.
    pub(crate) fn datagram_slot(&self) -> Option<Slot> {
        Slot::take(&self.counters.datagram_sockets, MOST_DATAGRAM_SOCKETS)
    }

    /// A place for one more WebSocket of this process.
    pub(crate) fn websocket_slot(&self) -> Option<Slot> {
        Slot::take(&self.counters.websockets, MOST_WEBSOCKETS)
    }

    /// Descriptors that the first process holds for this process, as the budget counts them.
    pub fn descriptors(&self) -> usize {
        self.counters.descriptors.load(Ordering::Relaxed)
    }

    /// The scope of the gate of `channel`: the one that a gate reads its messages inside, and
    /// that it asks for the refusal of a message that was turned away. The same value for the
    /// same name.
    pub fn channel(self: &Arc<Self>, channel: &'static str) -> ChannelAnswers {
        let count = Arc::clone(
            self.channels
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(channel)
                .or_default(),
        );
        ChannelAnswers(Arc::new(ChannelScope {
            answers: Arc::clone(self),
            channel,
            count,
        }))
    }

    /// The scope of `channel`, for a sender that is replaced by a rule and not by a read (the body
    /// of a request).
    pub fn scope_of(self: &Arc<Self>, channel: &'static str) -> Arc<dyn AnswerScope> {
        Arc::clone(&self.channel(channel).0) as Arc<dyn AnswerScope>
    }

    /// The process is gone: no sender is replaced from now on, and nothing more is queued. What
    /// is in the queue is still written (into senders whose receiving end has gone, which is a
    /// failure that ends the writer's work quickly).
    pub(crate) fn close(&self) {
        if !self.closed.load(Ordering::Relaxed) {
            if let Some(site) = self.counters.site.get() {
                self.budget.leave(site, &self.counters.descriptors);
            }
            let flight = &self.counters.flight;
            let most = flight.most_descriptors.load(Ordering::Relaxed);
            if most > 0 && self.log {
                eprintln!(
                    "preck-broker: content process {}: at most {most} descriptors and {} bytes of \
                     shared memory that it was sent were unread at once; waited for it {} times",
                    self.label,
                    flight.most_bytes.load(Ordering::Relaxed),
                    flight.waited.load(Ordering::Relaxed)
                );
            }
        }
        self.closed.store(true, Ordering::Relaxed);
        *self
            .outbox
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The bounds that this process's answers are under.
    pub fn bounds(&self) -> AnswerBounds {
        self.bounds
    }

    /// Senders that the process wrote and that the first process still answers into (or has an
    /// answer queued into).
    pub fn open_channels(&self) -> usize {
        self.counters.open.load(Ordering::Relaxed)
    }

    /// Answers that wait for the process to read the ones before them (and the one that is
    /// being written).
    pub fn unsent(&self) -> usize {
        self.counters.unsent.load(Ordering::Relaxed)
    }

    /// The bytes of those answers, with what each costs besides its size.
    pub fn unsent_bytes(&self) -> usize {
        self.counters.unsent_bytes.load(Ordering::Relaxed)
    }

    /// The bytes of the port messages that wait in the same queue, counted apart.
    pub fn unsent_port_bytes(&self) -> usize {
        self.counters.unsent_port_bytes.load(Ordering::Relaxed)
    }

    /// Answers that were dropped, because the process had not read the ones before them.
    pub fn dropped(&self) -> usize {
        self.counters.dropped.load(Ordering::Relaxed) +
            self.counters.dropped_alone.load(Ordering::Relaxed)
    }

    /// Senders that were turned away because the process had too many already. The message that
    /// carried one was refused whole, so no answer is owed for it but its refusal.
    pub fn turned_away(&self) -> usize {
        self.counters.turned_away.load(Ordering::Relaxed)
    }

    /// Answers that the writer has written, or found nobody to read.
    pub fn written(&self) -> usize {
        self.counters.written.load(Ordering::Relaxed)
    }

    /// Descriptors in the answers and messages that have been written and that the process has
    /// not taken. Linux only: 0 elsewhere.
    pub fn in_flight(&self) -> usize {
        self.counters.flight.descriptors.load(Ordering::Relaxed)
    }

    /// The bytes of the shared memory among them.
    pub fn in_flight_bytes(&self) -> usize {
        self.counters.flight.bytes.load(Ordering::Relaxed)
    }

    /// The most that [`Answers::in_flight`] has been.
    pub fn most_in_flight(&self) -> usize {
        self.counters
            .flight
            .most_descriptors
            .load(Ordering::Relaxed)
    }

    /// How often a writer waited for the process to take what it had been sent.
    pub fn waited(&self) -> usize {
        self.counters.flight.waited.load(Ordering::Relaxed)
    }

    /// Put `job` into the queue of answers, **without waiting**: it is written into what the
    /// process wrote by the thread that serves this process only. `bytes` is what it holds.
    /// `false` if the process holds too much already.
    pub fn submit(&self, job: AnswerJob, bytes: usize) -> bool {
        self.outbox.submit(job, bytes, 0, false, None)
    }
}

impl Drop for Answers {
    /// Ends the router on a thread of its own. Dropping a `RouterProxy` waits for the router's
    /// thread to answer, and the last holder of the answers may be that very thread (a route
    /// that has the scope for a moment while the record is dropped elsewhere), which would wait
    /// for itself for ever.
    fn drop(&mut self) {
        self.budget
            .release(DESCRIPTORS_OF_A_PROCESS - QUEUED_REGIONS_OF_A_PROCESS);
        let Some(router) = self.router.take() else {
            return;
        };
        if let Err(error) = thread::Builder::new()
            .name("Gate:end:answers".to_owned())
            .spawn(move || drop(router))
        {
            eprintln!(
                "preck-broker: content process {}: no thread to end the router of its answers: \
                 {error}",
                self.outbox.label
            );
        }
    }
}

/// The scope of one gate of one content process (see [`Answers::channel`]).
#[derive(Clone)]
pub struct ChannelAnswers(Arc<ChannelScope>);

/// What a gate's reads and the senders that a rule replaces are admitted by.
struct ChannelScope {
    answers: Arc<Answers>,
    channel: &'static str,
    count: Arc<AtomicUsize>,
}

impl ChannelAnswers {
    /// Until the guard is dropped, the thread that calls this replaces every sender that it reads
    /// from a message (see the module). A gate calls it around each read of its channel, and
    /// asks the guard ([`AnswerScopeGuard::turned_away`]) afterwards.
    pub fn reading(&self) -> AnswerScopeGuard {
        let scope: Arc<dyn AnswerScope> = Arc::clone(&self.0) as Arc<dyn AnswerScope>;
        read_answers_through(&scope)
    }

    /// Whether the senders that the first process answers into for this gate, the one of the
    /// message in hand with them, leave less than a quarter of [`AnswerBounds::per_channel`] free.
    /// A rule then answers a request with an error, so that the messages that end what the
    /// requests belong to (a commit, an abort) still find room.
    pub(crate) fn nearly_full(&self) -> bool {
        let most = self.0.answers.bounds.per_channel;
        self.0.count.load(Ordering::Relaxed) > most - most / 4
    }

    /// The process's answers, for what a rule answers (a refusal).
    pub fn answers(&self) -> &Arc<Answers> {
        &self.0.answers
    }

    /// The name of the channel that this is the scope of.
    pub fn name(&self) -> &'static str {
        self.0.channel
    }

    /// A message that a sender in it turned away, read whole: write what the process is owed for
    /// it (`answer`, for a message that was asked something) through the queue, and count the
    /// message as refused, with the name of the bound in the reason. The thread that reads is
    /// never the one that waits for the process.
    pub fn refuse_whole(
        &self,
        record: &crate::record::ProcessRecord,
        message: &'static str,
        why: &str,
        answer: Option<(AnswerJob, usize)>,
    ) {
        if let Some((answer, bytes)) = answer {
            // If the queue is full the process is not reading, and gets nothing: its channel
            // closes when the job is dropped.
            let _ = self.0.answers.submit(answer, bytes);
        }
        record.refuse_asked(self.0.channel, message, why.to_owned());
    }
}

/// Why a sender that is read after the process is gone is turned away.
pub(crate) const PROCESS_HAS_ENDED: &str = "the process has ended";

/// The response and the end that end the fetch `id` in a network error, for one whose answer
/// was cut.
pub(crate) fn broken_off(id: RequestId) -> (FetchResponseMsg, FetchResponseMsg) {
    (
        FetchResponseMsg::ProcessResponse(id, Err(NetworkError::ConnectionFailure)),
        FetchResponseMsg::ProcessResponseEOF(
            id,
            // With this error a `fetch` whose response the page has does not take what arrived
            // for the whole body.
            Err(NetworkError::BrokenOff),
            ResourceFetchTiming::new(ResourceTimingType::Error),
        ),
    )
}

impl AnswerScope for ChannelScope {
    fn admit(&self) -> Result<AnswerPlace, String> {
        let answers = &self.answers;
        if answers.closed.load(Ordering::Relaxed) {
            return Err(PROCESS_HAS_ENDED.to_owned());
        }
        // Count first, and undo if it is too many: two senders read at once must not both pass.
        if self.count.fetch_add(1, Ordering::Relaxed) >= answers.bounds.per_channel {
            self.count.fetch_sub(1, Ordering::Relaxed);
            answers.counters.turned_away.fetch_add(1, Ordering::Relaxed);
            return Err(format!(
                "the {} gate already has {} senders that the first process answers into \
                 (bound per gate, of {} for the process)",
                self.channel, answers.bounds.per_channel, answers.bounds.channels
            ));
        }
        if answers.counters.open.fetch_add(1, Ordering::Relaxed) >= answers.bounds.channels {
            answers.counters.open.fetch_sub(1, Ordering::Relaxed);
            self.count.fetch_sub(1, Ordering::Relaxed);
            answers.counters.turned_away.fetch_add(1, Ordering::Relaxed);
            return Err(format!(
                "the process already has {} senders that the first process answers into \
                 (bound for the process)",
                answers.bounds.channels
            ));
        }
        let descriptors = match answers.hold_descriptors(DESCRIPTORS_OF_A_SENDER) {
            Ok(descriptors) => descriptors,
            Err(why) => {
                answers.counters.open.fetch_sub(1, Ordering::Relaxed);
                self.count.fetch_sub(1, Ordering::Relaxed);
                answers.counters.turned_away.fetch_add(1, Ordering::Relaxed);
                return Err(why);
            },
        };
        let keep: Arc<dyn Any + Send + Sync> = Arc::new(Open {
            counters: Arc::clone(&answers.counters),
            channel: Arc::clone(&self.count),
            _descriptors: descriptors,
        });
        let outbox: Arc<dyn AnswerOutbox> = Arc::clone(&answers.outbox) as Arc<dyn AnswerOutbox>;
        Ok(AnswerPlace { keep, outbox })
    }

    fn router(&self) -> Result<&RouterProxy, String> {
        let router = &self.answers.router;
        if let Some(router) = router.get() {
            return Ok(router);
        }
        let new = RouterProxy::try_new()
            .map_err(|error| format!("the first process could not make a router: {error}"))?;
        // Another thread may have made it first; this one is then ended by its drop.
        Ok(router.get_or_init(|| new))
    }

    fn end_of_stream(&self, answers: TypeId) -> Option<Box<dyn Any>> {
        if answers != TypeId::of::<FetchResponseMsg>() {
            return None;
        }
        Some(Box::new(EndOfStream::<FetchResponseMsg> {
            messages: |lost| broken_off(lost.request_id()),
            is_response: |message| matches!(message, FetchResponseMsg::ProcessResponse(..)),
            is_end: |message| matches!(message, FetchResponseMsg::ProcessResponseEOF(..)),
            is_acceptance: |message| matches!(message, FetchResponseMsg::Accepted(..)),
        }))
    }

    fn later(&self) -> LaterScope {
        let answers = Arc::downgrade(&self.answers);
        let (channel, count) = (self.channel, Arc::clone(&self.count));
        Box::new(move || {
            let scope = ChannelScope {
                answers: answers.upgrade()?,
                channel,
                count: Arc::clone(&count),
            };
            Some(Arc::new(scope) as Arc<dyn AnswerScope>)
        })
    }
}

/// A sender of the first process into a channel that a content process reads (its script port, its
/// hang monitor's control port), whose sends **never wait for the process** (the second review of
/// #511, item 5). A plain send into such a channel waits once the process's socket is full, and the
/// thread that sends is the constellation's: a process that stopped reading its script port (taken
/// over, or a script thread stuck in a loop) would stop it after a few hundred frames of
/// `TickAllAnimations`, and with it every page.
///
/// The message is put into a queue of the port's own, bounded in bytes as the answers' queue is
/// (so a large message waits its turn under [`MOST_LARGE_UNSENT_BYTES`]),
/// and a thread of the first process that serves that port only writes it, in the order in which
/// it was queued. **The queue and the writer are not the answers'**: a script port that is full
/// (a page whose script runs for seconds while an animation ticks) stops its own writer, and the
/// answer that the script is waiting for, written by the answers' writer, still arrives; with one
/// writer for both, the writer would wait for the script and the script for the answer, for ever.
/// A message that is an event of its own (a `postMessage` or a broadcast, which says so when it is measured:
/// `note_lone_message`) and whose shared memory finds room neither in the part of the process's
/// own allowance that such messages have (half of it, with the messages of ports) nor in its
/// share of the descriptor budget is dropped alone, and the sender goes on (the answers' queue
/// does the same with a message of a port). When the process has not read what waits for it, or
/// the shared memory of any other message finds no room, the
/// message is not sent and **the sender stops**: this and every later send fails with
/// [`SendError::Disconnected`](servo_base::generic_channel::SendError::Disconnected), as for a
/// process that is gone, and a message that was sent after one that was dropped never reaches the
/// process (a stream with a piece missing is worse than one that ends). A lone message whose
/// shared memory cannot be made or copied when it is written (no descriptor is left) is dropped
/// alone (#532). Any other write that fails, of any other message for that reason too, stops
/// the sender in the same way, and what is queued behind it is not written: on Windows a large
/// message that the process does not take in time is given up (`preck_process::LARGE_SEND_LIMIT`).
pub struct ProcessSender<T: serde::Serialize> {
    outbox: Arc<Outbox>,
    sender: servo_base::generic_channel::GenericSender<T>,
    /// A message did not fit in the queue. Those before it are still written.
    stopped: AtomicBool,
    /// A write has failed. Nothing is written after it.
    failed: Arc<AtomicBool>,
}

impl<T: serde::Serialize + Send + 'static> ProcessSender<T> {
    /// A sender into `sender`, a port of the process that `record` stands for, which it reads;
    /// `port` names the port, for the log and for the thread that writes it.
    pub fn new(
        record: &crate::record::ProcessRecord,
        port: &'static str,
        sender: servo_base::generic_channel::GenericSender<T>,
    ) -> ProcessSender<T> {
        let answers = record.answers();
        ProcessSender {
            outbox: Outbox::new(
                &answers.label,
                port,
                answers.log,
                answers.bounds.unsent_bytes,
                answers.bounds.large_unsent_bytes,
                Arc::clone(&answers.outbox.allowance),
                Some(Arc::clone(&answers.counters)),
                Share::of_a_port(answers.bounds.in_flight, answers.bounds.in_flight_bytes),
            ),
            sender,
            stopped: AtomicBool::new(false),
            failed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Send `message` without waiting for the process.
    pub fn send(&self, message: T) -> Result<(), servo_base::generic_channel::SendError> {
        use servo_base::generic_channel::SendError;
        if self.stopped.load(Ordering::Relaxed) || self.failed.load(Ordering::Relaxed) {
            return Err(SendError::Disconnected);
        }
        // The shared memory in it (the body of a form that was sent) is counted while the message
        // waits, as an answer's is.
        let measured = servo_base::generic_channel::measure_answer(&message);
        let sender = self.sender.clone();
        let carried = sender.carried(&measured);
        let failed = Arc::clone(&self.failed);
        let counters = Arc::clone(&self.outbox.counters);
        let lone = measured.lone;
        let queued = self.outbox.enqueue(
            Box::new(move || {
                // A process that is gone, that closed its port, or that did not take a large
                // message in time: the stream ends here.
                // What an earlier send of this thread left is not this message's.
                take_region_not_made();
                if !failed.load(Ordering::Relaxed) && sender.send(message).is_err() {
                    if take_region_not_made() && lone {
                        // Nothing of it was written (`GenericSharedMemory` has logged why),
                        // and it may be missed: it is dropped alone.
                        counters.dropped_alone.fetch_add(1, Ordering::Relaxed);
                    } else {
                        failed.store(true, Ordering::Relaxed);
                    }
                }
            }),
            measured.bytes,
            measured.regions,
            false,
            measured.lone,
            carried,
        );
        if queued {
            Ok(())
        } else {
            self.stopped.store(true, Ordering::Relaxed);
            Err(SendError::Disconnected)
        }
    }

    /// Messages that wait for the process to read the ones before them (and the one that is being
    /// written).
    pub fn unsent(&self) -> usize {
        self.outbox.counters.unsent.load(Ordering::Relaxed)
    }

    /// Messages that were dropped, alone or with what came after them.
    pub fn dropped(&self) -> usize {
        self.outbox.counters.dropped.load(Ordering::Relaxed) +
            self.outbox.counters.dropped_alone.load(Ordering::Relaxed)
    }

    /// Messages that the writer has written, or found nobody to read.
    pub fn written(&self) -> usize {
        self.outbox.counters.written.load(Ordering::Relaxed)
    }
}
