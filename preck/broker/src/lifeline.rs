// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The lifeline of a child process, and the end of the process (issue #771).
//!
//! The same thread ends a child that was told to end and runs on, and one that breaks the rules
//! too often (issue #844).
//!
//! A lifeline is a channel whose sending end a child holds and never writes to. It closes when the
//! child ends. A child that has been taken over can close it and run on, send into it, or begin a
//! message and never finish it. None of these may hold up the first process's own thread or the
//! router that every process shares, so each child has two threads of its own: one reads the
//! lifeline, and one watches that reader, ends the child and collects it.
//!
//! The child's number stays its own until what the first process keeps under it has been let go:
//! the system may give the number of a collected child to the next child that is started.

use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use log::{debug, error, info, warn};
use preck_process::ChildProcess;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{GenericReceiver, ReceiveError, TryReceiveError};

use crate::record::ProcessRecord;

/// The name of the lifeline in a refusal.
pub const CHANNEL: &str = "lifeline";

/// The times that [`watch`] goes by. The engine uses the default.
#[derive(Clone, Copy, Debug)]
pub struct LifelineTimes {
    /// How long one wait of the reading thread lasts. After each, it says that it is waiting.
    pub tick: Duration,
    /// The reading thread waits for a message no longer than `tick`. If it has said nothing for
    /// this long, twice in a row, a message has begun and has not been finished. (Twice, so that
    /// a computer that was asleep is not taken for that.)
    pub silence: Duration,
    /// How long a child may go on running after its lifeline has closed.
    pub grace: Duration,
    /// How long a child may go on running after it was told to end
    /// ([`ProcessRecord::why_to_end`]). The pages of an honest one have to unload in it.
    pub end_grace: Duration,
}

impl Default for LifelineTimes {
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(5),
            silence: Duration::from_secs(10),
            grace: Duration::from_secs(10),
            end_grace: Duration::from_secs(30),
        }
    }
}

/// What the reading thread has to say.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LifelineRead {
    /// Nothing has come for a tick.
    Waiting,
    /// The child has closed the lifeline.
    Closed,
    /// The child has broken the rule of the lifeline, and how.
    Broken(&'static str),
}

/// What one wait for a message of the lifeline says about the child. A child never writes into
/// its lifeline, so only a channel that has closed is a closing.
#[doc(hidden)]
pub fn what_was_read<T>(read: Result<T, TryReceiveError>) -> LifelineRead {
    match read {
        Err(TryReceiveError::Empty) => LifelineRead::Waiting,
        Err(TryReceiveError::ReceiveError(ReceiveError::Disconnected)) => LifelineRead::Closed,
        Ok(_) | Err(TryReceiveError::ReceiveError(ReceiveError::DeserializationFailed(_))) => {
            LifelineRead::Broken("a message was sent into it")
        },
        Err(TryReceiveError::ReceiveError(ReceiveError::Io(_))) => {
            LifelineRead::Broken("a message could not be read")
        },
    }
}

/// Watch the child `process`, whose lifeline is `lifeline`, on threads of its own. When the child
/// is to be collected, `release` is called, which lets go of what is kept under the child's
/// number; then the child is collected, and `ended` is called.
///
/// The child is ended if it sends anything into its lifeline (a refusal, kept in `record`), if it
/// has more threads than it may have (looked at each [`tick`](LifelineTimes::tick)), if it
/// is still running [`grace`](LifelineTimes::grace) after its lifeline closed, if `record` says
/// that it has to be ([`ProcessRecord::why_to_end`], looked at about once a
/// [`tick`](LifelineTimes::tick)), or if it cannot be watched.
pub fn watch<T, R, F>(
    process: ChildProcess,
    lifeline: GenericReceiver<T>,
    record: Option<Arc<ProcessRecord>>,
    times: LifelineTimes,
    release: R,
    ended: F,
) where
    T: Serialize + for<'de> Deserialize<'de> + Send + 'static,
    R: FnOnce() + Send + 'static,
    F: FnOnce() + Send + 'static,
{
    let read = move || read_lifeline(&lifeline, times.tick);
    watch_reading(process, read, record, times, release, ended);
}

/// One reading of `lifeline`: it returns after a `tick` without a message, unless a message has
/// begun. Then it says nothing until the message is whole or the channel fails, so that the
/// silence is noticed. (On Windows a wait ends at its time also with part of a message there.)
#[doc(hidden)]
pub fn read_lifeline<T>(lifeline: &GenericReceiver<T>, tick: Duration) -> LifelineRead
where
    T: Serialize + for<'de> Deserialize<'de>,
{
    loop {
        let read = what_was_read(lifeline.try_recv_timeout(tick));
        if read != LifelineRead::Waiting || !lifeline.has_begun_message() {
            return read;
        }
    }
}

/// [`watch`], with the reading of the lifeline given by the caller, for the tests.
#[doc(hidden)]
pub fn watch_reading<L, R, F>(
    process: ChildProcess,
    read: L,
    record: Option<Arc<ProcessRecord>>,
    times: LifelineTimes,
    release: R,
    ended: F,
) where
    L: FnMut() -> LifelineRead + Send + 'static,
    R: FnOnce() + Send + 'static,
    F: FnOnce() + Send + 'static,
{
    let pid = process.pid();
    // The process is handed over only once the thread is there, so that it is still here to be
    // ended if there is none.
    let (hand_over, handed_over) = mpsc::channel::<(ChildProcess, R, F)>();
    let unwatched = record.clone();
    let spawned = thread::Builder::new()
        .name(format!("Lifeline:{pid}"))
        .spawn(move || {
            let Ok((process, release, ended)) = handed_over.recv() else {
                return;
            };
            end_with_lifeline(process, read, record.as_deref(), times, release);
            // Before `ended`, which tells the constellation.
            if let Some(record) = &record {
                record.process_ended();
            }
            ended();
        });
    match spawned {
        Ok(_) => {
            let _ = hand_over.send((process, release, ended));
        },
        Err(error) => {
            error!("Could not watch process {pid}, so it is ended: {error}");
            let mut process = process;
            release();
            process.kill();
            if let Some(record) = &unwatched {
                record.process_ended();
            }
            ended();
        },
    }
}

/// Whether the child has more threads than its lockdown lets it have, which is said in the log.
fn has_too_many_threads(process: &ChildProcess) -> bool {
    let Some((threads, limit)) = process.threads_over_limit() else {
        return false;
    };
    warn!(
        "Process {} has {threads} threads, more than the {limit} that it may have; it is ended",
        process.pid()
    );
    true
}

/// Wait until `done` says that the wait is over, or until the child has more threads than it may
/// have (issue #1236). `done` is given `tick` to wait in, after which the threads are counted.
/// The caller ends the child. This is the watch over the threads of a child that has no
/// lifeline, as a media process has none.
pub fn wait_within_thread_limit(
    process: &ChildProcess,
    tick: Duration,
    mut done: impl FnMut(Duration) -> bool,
) {
    while !done(tick) {
        if has_too_many_threads(process) {
            return;
        }
    }
}

/// Wait until the child has to be ended or has closed its lifeline, then end and collect it.
///
/// `ChildProcess::kill`, `wait` and `exit_status` all collect the child, so `release` comes before
/// any of them.
fn end_with_lifeline<L, R>(
    mut process: ChildProcess,
    mut read: L,
    record: Option<&ProcessRecord>,
    times: LifelineTimes,
    release: R,
) where
    L: FnMut() -> LifelineRead + Send + 'static,
    R: FnOnce(),
{
    let pid = process.pid();
    let (say, heard) = mpsc::channel();
    let reader = thread::Builder::new()
        .name(format!("LifelineRead:{pid}"))
        .spawn(move || {
            loop {
                let said = read();
                let go_on = said == LifelineRead::Waiting;
                if say.send(said).is_err() || !go_on {
                    break;
                }
            }
        });
    if let Err(error) = reader {
        error!("Could not watch process {pid}, so it is ended: {error}");
        release();
        process.kill();
        return;
    }

    let mut silent = 0;
    let refusal = loop {
        if let Some(why) = record.and_then(|record| record.why_to_end(times.end_grace)) {
            warn!("Process {pid} is ended: {why}");
            release();
            process.kill();
            return;
        }
        match heard.recv_timeout(times.silence) {
            Ok(LifelineRead::Waiting) => {
                silent = 0;
                // Once a tick: a lifeline of an honest process says nothing else.
                if has_too_many_threads(&process) {
                    release();
                    process.kill();
                    return;
                }
            },
            Ok(LifelineRead::Closed) => break None,
            Ok(LifelineRead::Broken(reason)) => break Some(reason),
            // The reading thread has gone without a word: it panicked.
            Err(RecvTimeoutError::Disconnected) => {
                break Some("the reading of the lifeline failed");
            },
            Err(RecvTimeoutError::Timeout) => {
                silent += 1;
                if silent == 2 {
                    break Some("a message was begun in it and not finished");
                }
            },
        }
    };

    match refusal {
        Some(reason) => {
            match record {
                Some(record) => record.refuse(CHANNEL, "anything", reason.to_owned()),
                None => warn!("Process {pid} broke the rule of its lifeline: {reason}"),
            }
            // After the refusal, which is made on a record that is still open.
            release();
            // This ends the reading thread as well, if it still waits for the rest of a message.
            process.kill();
        },
        None => {
            let closed = Instant::now();
            // This look does not collect the child, unlike `exit_status`.
            while !process.has_ended() {
                if closed.elapsed() >= times.grace {
                    warn!(
                        "Process {pid} closed its lifeline and still ran {:?} later; it is ended",
                        times.grace
                    );
                    release();
                    process.kill();
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            // What an honest process takes (the measurement of issue #844 reads this line).
            if let Some(since) = record.and_then(ProcessRecord::told_to_end) {
                debug!(
                    "Process {pid} ended {:?} after it was told to",
                    since.elapsed()
                );
            }
            release();
            // Why a page was lost (issue #1882): the signal or the code that the process ended
            // with. An end as it should be is no warning.
            if let Some(status) = process.wait() {
                if status.success() {
                    info!(target: "preck::window", "Process {pid} ended ({status})");
                } else {
                    warn!("Process {pid} ended ({status})");
                }
            }
        },
    }
}
