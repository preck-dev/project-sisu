// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a content process may say to the profilers, to the hang monitor's receiver and to the
//! constellation's namespace counter (check 31, F8 of `docs/design/process-broker.md`).
//!
//! Each of these is a channel that every content process was given a copy of, and that the first
//! process read without asking who sent. Each rule has no wildcard arm.
//!
//! * **The memory profiler** ([`check_memory`]). `Exit` stops the profiler for everybody; `Report`
//!   asks for the report of the whole browser; `RegisterReporter` with a name that is taken
//!   **panics the profiler's thread**, which ends all memory reporting; and `UnregisterReporter`
//!   takes any reporter away by its name. A process may register the reporters that a content
//!   process makes (by the names that it makes them with, each once, and not many) and unregister
//!   those. The reporters of a process that the constellation collects are all unregistered
//!   ([`unregister_reporters`]).
//! * **The time profiler** ([`check_time`]). `Exit`, `Print` and `Get` are the first process's own.
//!   `Time` and `BlockedLayoutQuery` pass: they are what a content process sends it, and the
//!   profiler exists only when the browser is started to profile.
//! * **The hang monitor** ([`check_hang`]). The constellation writes each alert to its log. An alert
//!   names a script event loop, and a process may speak only for its own; and not more than
//!   [`MOST_HANG_ALERTS`] a minute.
//! * **The namespace request** ([`check_namespace`]). The constellation gives a number from a
//!   counter of 32 bits to each request. A process is given [`NAMESPACE_RATE`] of them, and a
//!   request over the rate waits until the window allows it.
//!
//! [`MOST_HANG_ALERTS`]: crate::record::MOST_HANG_ALERTS

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use background_hang_monitor_api::{HangAlert, MonitoredComponentId, MonitoredComponentType};
use crossbeam_channel::Sender;
use profile_traits::{mem, time};
use servo_base::generic_channel::{self, GenericSender};
use servo_base::id::PipelineNamespaceRequest;

use crate::Refused;
use crate::admit::NamespaceAsked;
use crate::answers::PROCESS_HAS_ENDED;
use crate::gate::failed;
use crate::record::{NAMESPACE_RATE, NamespaceRate, ProcessRecord};

pub const MEMORY_PROFILER: &str = "memory-profiler";
pub const TIME_PROFILER: &str = "time-profiler";
pub const HANG_MONITOR: &str = "hang-monitor";
pub const NAMESPACE: &str = "namespace";

/// **Check 31, what is not a content process's to send.**
fn first_process_only(message: &'static str) -> Result<(), Refused> {
    Err(Refused::new(
        message,
        "only the first process sends this message".to_owned(),
    ))
}

// ---------------------------------------------------------------------------------------------
// The memory profiler.

/// The names that the gates have let a process register, for all the processes of the first
/// process. A name of the memory profiler must be unique, and the profiler panics at a second
/// registration of one: so a name that one process holds is refused to every other, here, before
/// the profiler sees it. A name is let go when the process that registered it unregisters it.
static REPORTER_NAMES: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

fn reporter_names() -> std::sync::MutexGuard<'static, HashSet<String>> {
    REPORTER_NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// How long the gate waits for the constellation to tell the record the process's number, when the
/// process registers its system reporter before the constellation has returned from starting it.
const PROCESS_ID_WAIT: Duration = Duration::from_secs(10);

/// Let go of a reporter name that a process held, when the first process is done with the process
/// and has taken the reporter out of the profiler itself (`system-content-<number>`): the name is
/// the number that the system gave the process, and the system gives it again to a later process.
/// Call it after the profiler was told, so that a registration of the name that follows reaches
/// the profiler after the removal.
pub fn release_reporter_name(name: &str) {
    reporter_names().remove(name);
}

/// The process that `record` stands for has ended or is being ended, and is about to be
/// collected: take every reporter that the process registered out of the profiler, and let their
/// names go. The record is closed
/// first, so that a registration still on its way through the gate is not passed on and none is
/// left behind (it is not counted either, if the process had the right to it). The names are let
/// go after the profiler was told, so that a registration of the same name that follows reaches
/// the profiler after the removal. A reporter of a process that is
/// gone answers nobody, and the profiler keeps its sender (a descriptor) until it is removed.
/// The record remembers the names, for the process's own `UnregisterReporter` of each, which may
/// not have been read yet.
pub fn unregister_reporters(record: &ProcessRecord, profiler: &mem::ProfilerChan) {
    record.close();
    for name in record.take_reporters() {
        profiler.send(mem::ProfilerMsg::UnregisterReporter(name.clone()));
        release_reporter_name(&name);
    }
}

/// The longest name of a reporter that a process may register.
const LONGEST_REPORTER_NAME: usize = 128;

/// Whether `rest` is what follows the prefix of a name that a content process makes: not empty,
/// not long, and made of the characters that the engine's own names are made of.
fn plain(rest: &str) -> bool {
    !rest.is_empty() &&
        rest.len() <= LONGEST_REPORTER_NAME &&
        rest.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '(' | ')'))
}

/// **Check 31, the name of a reporter.** A content process makes these reporters, by these names,
/// and no other (`components/servo/servo.rs`, `script_thread.rs` and the worker globals):
///
/// * `system-content-<its process number>`: the number that the system gave **this** process,
///   which the constellation told the record when it started it (no other number, and none while
///   the record has not got it);
/// * `script-reporter-<its script event loop>`, which is the one the first process started it
///   for (so that it cannot be the name of another process's script thread);
/// * `dedicated-worker-reporter-<the worker>`, `shared-worker-reporter-<the worker>` and
///   `service-worker-reporter-<number>`, each one for a worker that the process runs.
///
/// A name that is not of these (`system-main`, `paint`, `canvas`, `system-fonts`, the net's, the
/// storage's) is the first process's.
fn name_may_be_made_by(record: &ProcessRecord, name: &str) -> Result<(), String> {
    if let Some(rest) = name.strip_prefix("system-content-") {
        if rest.is_empty() || rest.len() > 10 || !rest.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("{name:?} is not a number after `system-content-`"));
        }
        // The number is the process's own, as the system gave it: a process that registered
        // the name of a process that is not started yet would take it from that process, whose
        // own registration would then be refused.
        return match record.wait_for_process_id(PROCESS_ID_WAIT) {
            Some(own) if rest == own.to_string() => Ok(()),
            Some(own) => Err(format!(
                "{name:?} is not the system reporter of the process, which is number {own}"
            )),
            None => Err(format!(
                "{name:?}: the first process does not know the process's number"
            )),
        };
    }
    if let Some(rest) = name.strip_prefix("script-reporter-") {
        return match record.event_loop() {
            Some(own) if rest == format!("{own:?}") => Ok(()),
            Some(own) => Err(format!("{name:?} is not the reporter of {own:?}, its own")),
            None => Err(format!(
                "{name:?}: it runs no script thread that it was started for"
            )),
        };
    }
    for prefix in [
        "dedicated-worker-reporter-",
        "shared-worker-reporter-",
        "service-worker-reporter-",
    ] {
        if let Some(rest) = name.strip_prefix(prefix) {
            return if plain(rest) {
                Ok(())
            } else {
                Err(format!("{name:?} is not a name that a worker is given"))
            };
        }
    }
    Err(format!(
        "{name:?} is not a name that a content process makes"
    ))
}

/// A message of the memory profiler that was read after the record was closed, and turned away
/// for the sender in it ([`crate::gate::Late`]). An honest one is a `RegisterReporter` of a name
/// that the process may register: it was on its way when the process was collected. Its name is
/// remembered, for the `UnregisterReporter` that follows it.
pub(crate) fn late_memory(record: &ProcessRecord, message: &mut mem::ProfilerMsg) -> bool {
    match message {
        mem::ProfilerMsg::RegisterReporter(name, _) => {
            name_may_be_made_by(record, name).is_ok() &&
                !reporter_names().contains(name) &&
                record.note_late_reporter(name)
        },
        mem::ProfilerMsg::UnregisterReporter(_) |
        mem::ProfilerMsg::Exit |
        mem::ProfilerMsg::Report(_) => check_memory(record, message).is_ok(),
    }
}

/// What the rule would do with `message`, with nothing used up: [`memory_rule`] is what passes it
/// on (or, for the late unregistration of a collected reporter, drops it without a refusal). A
/// name stays taken after the process that registered it is lost, because its reporter stays in
/// the profiler, until the constellation takes `system-content-…` out when it collects the
/// process and lets the name go ([`release_reporter_name`]).
pub fn check_memory(record: &ProcessRecord, message: &mem::ProfilerMsg) -> Result<(), Refused> {
    match message {
        mem::ProfilerMsg::RegisterReporter(name, _) => {
            name_may_be_made_by(record, name)
                .map_err(|reason| Refused::new("RegisterReporter", reason))?;
            if reporter_names().contains(name) {
                return Err(Refused::new(
                    "RegisterReporter",
                    format!("{name:?} is registered already, and the profiler panics at a second"),
                ));
            }
            Ok(())
        },
        mem::ProfilerMsg::UnregisterReporter(name) => {
            // The second is an honest message that comes late: the process ended, and the
            // constellation collected it before its gate had read what it sent as it ended.
            // [`memory_rule`] drops it.
            if record.holds_reporter(name) || record.reporter_was_collected(name) {
                return Ok(());
            }
            Err(Refused::new(
                "UnregisterReporter",
                format!("{name:?} is not a reporter that it registered"),
            )
            .asked_by_a_page_if(record.has_refused_a_reporter()))
        },
        mem::ProfilerMsg::Exit => first_process_only("Exit"),
        mem::ProfilerMsg::Report(_) => first_process_only("Report"),
    }
}

pub fn memory_rule(
    record: &Arc<ProcessRecord>,
    message: mem::ProfilerMsg,
) -> Option<mem::ProfilerMsg> {
    let refused = match check_memory(record, &message) {
        Ok(()) => match &message {
            mem::ProfilerMsg::RegisterReporter(name, _) => {
                // Take the name in one step with the look at it: two processes that register the
                // same name at once must not both pass.
                if !reporter_names().insert(name.clone()) {
                    Some(Refused::new(
                        "RegisterReporter",
                        format!(
                            "{name:?} is registered already, and the profiler panics at a second"
                        ),
                    ))
                } else if let Err(reason) = record.add_reporter(name) {
                    reporter_names().remove(name);
                    // The process was collected between the gate's read and here.
                    if record.note_late_reporter(name) {
                        return None;
                    }
                    Some(Refused::asked_by_a_page("RegisterReporter", reason))
                } else {
                    None
                }
            },
            mem::ProfilerMsg::UnregisterReporter(name) => {
                if !record.take_reporter(name) {
                    // Collected: the profiler has been told, and the name may be another
                    // process's by now, so this must neither reach it nor let the name go.
                    record.forget_collected_reporter(name);
                    return None;
                }
                reporter_names().remove(name);
                None
            },
            mem::ProfilerMsg::Exit | mem::ProfilerMsg::Report(_) => None,
        },
        Err(refused) => Some(refused),
    };
    match refused {
        None => Some(message),
        Some(refused) => {
            record.turn_away(MEMORY_PROFILER, &refused);
            None
        },
    }
}

// ---------------------------------------------------------------------------------------------
// The time profiler.

pub fn check_time(_record: &ProcessRecord, message: &time::ProfilerMsg) -> Result<(), Refused> {
    match message {
        // What a content process sends it. It exists only when the browser was started to profile
        // (`--profiler-trace-path`, `-p`), and then it keeps what it is sent.
        time::ProfilerMsg::Time(..) => Ok(()),
        time::ProfilerMsg::BlockedLayoutQuery(_) => Ok(()),
        time::ProfilerMsg::Get(..) => first_process_only("Get"),
        time::ProfilerMsg::Print => first_process_only("Print"),
        time::ProfilerMsg::Exit(_) => first_process_only("Exit"),
    }
}

pub fn time_rule(
    record: &Arc<ProcessRecord>,
    message: time::ProfilerMsg,
) -> Option<time::ProfilerMsg> {
    match check_time(record, &message) {
        Ok(()) => Some(message),
        Err(refused) => {
            record.refuse(TIME_PROFILER, refused.message, refused.reason);
            None
        },
    }
}

// ---------------------------------------------------------------------------------------------
// The hang monitor.

pub fn check_hang(record: &ProcessRecord, alert: &HangAlert) -> Result<(), Refused> {
    let (name, component) = match alert {
        HangAlert::Transient(component, _) => ("Transient", component),
        HangAlert::Permanent(component, ..) => ("Permanent", component),
    };
    let MonitoredComponentId(event_loop, kind) = component;
    match kind {
        MonitoredComponentType::Script => {},
    }
    match record.event_loop() {
        Some(own) if own == *event_loop => Ok(()),
        Some(own) => Err(Refused::new(
            name,
            format!("it reported a hang of {event_loop:?}, and it runs {own:?}"),
        )),
        None => Err(Refused::new(
            name,
            format!("it reported a hang of {event_loop:?}, and it runs no script event loop"),
        )),
    }
}

pub fn hang_rule(record: &Arc<ProcessRecord>, alert: HangAlert) -> Option<HangAlert> {
    let refused = match check_hang(record, &alert) {
        Ok(()) => match record.note_hang_alert() {
            Ok(()) => return Some(alert),
            Err(reason) => Refused::asked_by_a_page(
                match alert {
                    HangAlert::Transient(..) => "Transient",
                    HangAlert::Permanent(..) => "Permanent",
                },
                reason,
            ),
        },
        Err(refused) => refused,
    };
    record.turn_away(HANG_MONITOR, &refused);
    None
}

// ---------------------------------------------------------------------------------------------
// The namespace request.

/// **Check 31, whether a pipeline namespace may be given now.** `Err` says how long until it may:
/// the process has been given `rate.most` in the last `rate.window`. It uses nothing up.
pub fn check_namespace(record: &ProcessRecord, rate: NamespaceRate) -> Result<(), Duration> {
    record.namespace_wait(rate, false)
}

/// The longest that the namespace gate waits before it looks again whether the window allows the
/// request it holds, and whether the process is gone.
const NAMESPACE_LOOK: Duration = Duration::from_millis(200);

/// How many requests for a namespace the process's gate holds at once, waiting for the window.
/// An honest content process has **one** in flight: the thread that asks holds the process-wide
/// installer's lock until it is answered. The rest is for a process that sends more than it
/// should, and each request it sends carries a descriptor of the first process (the way back for
/// the answer), so a queue that grows is the first process running out of them.
pub const MOST_HELD_NAMESPACE_REQUESTS: usize = 4;

/// Where a namespace gate passes a request that it lets through.
pub trait NamespaceTarget: Send + 'static {
    /// Pass `request` on; `false` if nothing reads it any more.
    fn pass(&self, request: PipelineNamespaceRequest) -> bool;
}

impl NamespaceTarget for GenericSender<PipelineNamespaceRequest> {
    fn pass(&self, request: PipelineNamespaceRequest) -> bool {
        self.send(request).is_ok()
    }
}

/// The constellation's queue, which is told whose each request is (check 64).
pub(crate) struct NamedAsker {
    pub(crate) record: Arc<ProcessRecord>,
    pub(crate) asked: Sender<NamespaceAsked>,
}

impl NamespaceTarget for NamedAsker {
    fn pass(&self, request: PipelineNamespaceRequest) -> bool {
        self.asked
            .send((Arc::clone(&self.record), Ok(request)))
            .is_ok()
    }
}

/// The namespace gate of the process, at the rate [`NAMESPACE_RATE`] and holding at most
/// [`MOST_HELD_NAMESPACE_REQUESTS`].
pub fn namespace_gate(
    record: &Arc<ProcessRecord>,
    target: impl NamespaceTarget,
) -> GenericSender<PipelineNamespaceRequest> {
    namespace_gate_at(NAMESPACE_RATE, MOST_HELD_NAMESPACE_REQUESTS, record, target)
}

/// **Check 31, the rate of the namespace request.** The gate's thread reads the process's requests
/// as they come, and passes each on to `target` when the process has been given fewer than
/// `rate.most` in the last `rate.window`.
///
/// * A request over the rate is **held**, not dropped, until the window allows it. The requester,
///   a thread of the content process that holds the process-wide installer's lock, waits for the
///   answer on a channel that does not close when the gate drops the request (the installer keeps
///   a sender of its own), so a dropped request would leave every later worker of the process
///   without a start, silently. Requests behind it wait behind it, in order.
/// * The gate keeps reading while it holds (it waits **on the queue**, not asleep), and holds at
///   most `most_held` requests: a request beyond that is dropped at once, counted as refused. A
///   request that waits in the queue keeps a descriptor of the first process (its reply sender),
///   so a process that sent thousands while one was held would use up the first process's
///   descriptors, and the thread of the IPC router would panic (found by the second review of
///   #400, round 2).
/// * The gate reads the process's channel **itself**, not through the IPC router (which reads
///   every request at once into a queue of its own, and so turns each into a descriptor of the
///   first process before the gate can refuse it; found in round 5: 500 requests peaked at +500,
///   and 9,000 at the engine's limit of 8,192 panicked the router). Read directly, a request that
///   the gate has not read yet is bytes in the kernel's buffer of the channel, which cost the
///   first process nothing; the gate takes one at a time, so the descriptors it has are the ones
///   it holds (at most `most_held`) and the one it is looking at.
///   (On Windows the handles of a request that has not been read are bounded by the `ipc-channel`
///   fork: see [`gate_direct`](crate::gate_direct).)
/// * If the process is gone while requests are held, they are dropped: nobody waits.
pub fn namespace_gate_at(
    rate: NamespaceRate,
    most_held: usize,
    record: &Arc<ProcessRecord>,
    target: impl NamespaceTarget,
) -> GenericSender<PipelineNamespaceRequest> {
    let Some((sender, receiver)) = generic_channel::channel() else {
        return failed(
            record,
            "no channel for the namespace gate could be made".to_owned(),
        );
    };
    let failure = Arc::clone(record);
    let record = Arc::clone(record);
    let answers = record.answers().channel(NAMESPACE);
    let spawned = thread::Builder::new()
        .name(format!("Gate:{NAMESPACE}"))
        .spawn(move || {
            let mut held: VecDeque<PipelineNamespaceRequest> = VecDeque::new();
            loop {
                if record.is_closed() {
                    return;
                }
                // What is held for the rate is what the process has sent already (#1334).
                if record.broke_the_rules() {
                    held.clear();
                }
                // How long to wait for the next request; none if nothing is held (then block).
                let look = match held.front() {
                    None => None,
                    Some(_) => match record.namespace_wait(rate, true) {
                        Ok(()) => {
                            if let Some(request) = held.pop_front() {
                                if !target.pass(request) {
                                    // The constellation has gone: the first process is shutting
                                    // down.
                                    return;
                                }
                                record.note_passed(NAMESPACE);
                            }
                            continue;
                        },
                        Err(wait) => Some(wait.min(NAMESPACE_LOOK)),
                    },
                };
                let received = {
                    // The sender of the request is read inside the process's scope (F31): the
                    // constellation answers into one that never waits for the process.
                    let scope = answers.reading();
                    let received = match look {
                        None => match receiver.recv() {
                            Ok(received) => Ok(received),
                            Err(generic_channel::ReceiveError::Disconnected) => return,
                            // The channel itself has failed: the end, as in the other gates
                            // (`gate_direct`).
                            Err(generic_channel::ReceiveError::Io(error)) => {
                                record.note_channel_failed(NAMESPACE, &error);
                                return;
                            },
                            Err(error) => Err(error),
                        },
                        Some(look) => match receiver.try_recv_timeout(look) {
                            Ok(received) => Ok(received),
                            Err(generic_channel::TryReceiveError::Empty) => continue,
                            Err(generic_channel::TryReceiveError::ReceiveError(
                                generic_channel::ReceiveError::Disconnected,
                            )) => return,
                            Err(generic_channel::TryReceiveError::ReceiveError(
                                generic_channel::ReceiveError::Io(error),
                            )) => {
                                record.note_channel_failed(NAMESPACE, &error);
                                return;
                            },
                            Err(generic_channel::TryReceiveError::ReceiveError(error)) => {
                                Err(error)
                            },
                        },
                    };
                    match (received, scope.turned_away()) {
                        // Late: every process may ask, and this one has ended.
                        (Ok(_), Some(why)) if why == PROCESS_HAS_ENDED => return,
                        (Ok(request), Some(why)) => {
                            // Read whole; refused whole (the process has as many senders that
                            // the first process answers into as it may).
                            drop(request);
                            answers.refuse_whole(&record, "PipelineNamespaceRequest", &why, None);
                            continue;
                        },
                        (received, _) => received,
                    }
                };
                match received {
                    Ok(request) if held.len() < most_held => held.push_back(request),
                    Ok(request) => {
                        // Dropped: its reply sender closes, and the descriptor is let go.
                        drop(request);
                        record.refuse_asked(
                            NAMESPACE,
                            "PipelineNamespaceRequest",
                            format!(
                                "it sent a request for a pipeline namespace while {most_held} \
                                 were already waiting for the rate ({} in {:?}); a process has one \
                                 request in flight",
                                rate.most, rate.window
                            ),
                        );
                    },
                    Err(error) => {
                        record.refuse(NAMESPACE, "(unreadable)", error.to_string());
                    },
                }
            }
        });
    if let Err(error) = spawned {
        failure.fail_start(format!(
            "no thread for the namespace gate could be started: {error}"
        ));
    }
    sender
}
