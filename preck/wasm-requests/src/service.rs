// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The first process's side: it starts a compiler for each compile, holds its wall time and its
//! limit on threads, and ends it. It keeps neither end of the channel between the asker and the
//! compiler, and reads nothing that a compiler says.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};
use ipc_channel::ipc;
use log::{debug, warn};
use preck_process::{ChildKind, Confinement, Launcher, Lockdown};
use preck_wasm_compiler::{Reply, Task};
use servo_base::generic_channel::{self, GenericReceiver, GenericSender};

use crate::{CompilerChannels, CompilerRequest};

/// The file name of the compiler's program, beside the browser's.
pub const PROGRAM: &str = if cfg!(windows) {
    "preck-wasm-compiler.exe"
} else {
    "preck-wasm-compiler"
};

/// How many compilers run at once, for the whole browser.
const MOST_RUNNING: usize = 2;
/// The longest that a compiler lives.
const WALL_TIME: Duration = Duration::from_secs(180);
/// How often the threads of a running compiler are counted.
const THREADS_LOOK: Duration = Duration::from_millis(100);
/// How long each step of a compiler's start may take.
const START_TIMEOUT: Duration = Duration::from_secs(15);

/// What compilers are started with.
pub struct Setup {
    /// The compiler's program.
    pub program: PathBuf,
    /// The longest that a compiler lives.
    pub wall_time: Duration,
}

impl Setup {
    pub fn new(program: PathBuf) -> Setup {
        Setup {
            program,
            wall_time: WALL_TIME,
        }
    }
}

struct Waiting {
    requester: u64,
    share: u64,
    number: u64,
    reply: GenericSender<Option<CompilerChannels>>,
}

struct Running {
    /// The service's own name for this compiler. The asker's `number` is free again as soon as
    /// it has said `Stop`, which may be before the process is gone.
    serial: u64,
    requester: u64,
    share: u64,
    number: u64,
    /// Taking this away ends the compiler. The entry stays until the process is gone.
    end: Option<Sender<()>>,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Waiting>,
    running: Vec<Running>,
    /// How many have been started.
    started: u64,
}

impl State {
    /// The next compile to start: the first one whose share has none running, and else the
    /// first. So a share gets a second compiler only while no other waits for its first. What
    /// else waits of its share then goes behind the others: a share has one turn, however many
    /// processes and compiles of it wait.
    fn next(&mut self) -> Option<Waiting> {
        if self.running.len() >= MOST_RUNNING {
            return None;
        }
        let place = self
            .waiting
            .iter()
            .position(|waiting| {
                !self
                    .running
                    .iter()
                    .any(|running| running.share == waiting.share)
            })
            .unwrap_or(0);
        let next = self.waiting.remove(place)?;
        let (same, mut others): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|waiting| waiting.share == next.share);
        others.extend(same);
        self.waiting = others;
        Some(next)
    }

    /// Counts a compiler that was started, and returns what to say when it is gone.
    fn started(&mut self, requester: u64, share: u64, number: u64, end: Sender<()>) -> u64 {
        let serial = self.started;
        self.started += 1;
        self.running.push(Running {
            serial,
            requester,
            share,
            number,
            end: Some(end),
        });
        serial
    }

    /// The process of the compiler `serial` is gone.
    fn ended(&mut self, serial: u64) {
        self.running.retain(|running| running.serial != serial);
    }

    /// Drops the waiting compiles that `of` names, and ends the running ones that it names.
    fn end(&mut self, of: impl Fn(u64, u64) -> bool) {
        self.waiting
            .retain(|waiting| !of(waiting.requester, waiting.number));
        for running in &mut self.running {
            if of(running.requester, running.number) {
                running.end = None;
            }
        }
    }
}

struct Shared {
    setup: Setup,
    state: Mutex<State>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Starts what starts the compilers, and returns where to ask it. `None` if it could not be
/// started.
pub fn start(setup: Setup) -> Option<GenericSender<CompilerRequest>> {
    let (sender, receiver) = generic_channel::channel()?;
    thread::Builder::new()
        .name("WasmCompilers".to_owned())
        .spawn(move || serve(setup, receiver))
        .ok()?;
    Some(sender)
}

fn serve(setup: Setup, requests: GenericReceiver<CompilerRequest>) {
    let shared = Arc::new(Shared {
        setup,
        state: Mutex::default(),
    });
    while let Ok(request) = requests.recv() {
        let mut state = shared.state();
        match request {
            CompilerRequest::Start {
                requester,
                share,
                number,
                reply,
            } => {
                debug!("A compile is asked for: process {requester}, share {share}");
                state.waiting.push_back(Waiting {
                    requester,
                    share,
                    number,
                    reply,
                });
            },
            CompilerRequest::Stop { requester, number } => {
                state.end(|of, numbered| of == requester && numbered == number)
            },
            CompilerRequest::Gone { requester } => state.end(|of, _| of == requester),
        }
        drop(state);
        fill(&shared);
    }
    shared.state().end(|_, _| true);
}

/// Starts waiting compiles while there is room.
fn fill(shared: &Arc<Shared>) {
    let mut state = shared.state();
    while let Some(Waiting {
        requester,
        share,
        number,
        reply,
    }) = state.next()
    {
        let (end, ended) = unbounded();
        let of_thread = shared.clone();
        let failed = reply.clone();
        // The thread learns its serial once it is counted, after its start.
        let (serial_sender, serial) = bounded::<u64>(1);
        // The thread lives as long as the compiler: on Linux a child is killed when the thread
        // that started it ends.
        let spawned = thread::Builder::new()
            .name("WasmCompiler".to_owned())
            .spawn(move || {
                let Ok(serial) = serial.recv() else { return };
                run(&of_thread.setup, reply, ended);
                of_thread.state().ended(serial);
                fill(&of_thread);
            });
        match spawned {
            Ok(_) => {
                let _ = serial_sender.send(state.started(requester, share, number, end));
            },
            Err(error) => {
                warn!("No thread to start a WebAssembly compiler with: {error}");
                let _ = failed.send(None);
            },
        }
    }
}

#[cfg(any(
    windows,
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
fn lockdown() -> Option<Arc<dyn Lockdown>> {
    Some(Arc::new(preck_process::CompilerLockdown::new()))
}

/// Without a lockdown no compiler is started.
#[cfg(not(any(
    windows,
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
)))]
fn lockdown() -> Option<Arc<dyn Lockdown>> {
    None
}

/// One compiler, from its start to its end. `ended` closes when it is no longer wanted.
fn run(setup: &Setup, reply: GenericSender<Option<CompilerChannels>>, ended: Receiver<()>) {
    let started = (|| {
        let lockdown = lockdown()?;
        let (to_compiler, from_requester) = ipc::channel::<Vec<u8>>().ok()?;
        let (to_requester, from_compiler) = ipc::channel::<Reply>().ok()?;
        let process = Launcher::new()
            .program(Some(setup.program.clone()))
            .lockdown(Some(lockdown))
            .start_timeout(START_TIMEOUT)
            .spawn(
                ChildKind::Compiler,
                Confinement::LockedDown,
                Task {
                    from_requester,
                    to_requester,
                },
            )
            .map_err(|error| warn!("{error}"))
            .ok()?;
        let from_compiler = GenericReceiver::from_ipc(from_compiler);
        Some((process, (to_compiler, from_compiler)))
    })();
    let Some((mut process, channels)) = started else {
        let _ = reply.send(None);
        return;
    };
    let gone = process.end_watch().and_then(|end| {
        let (watching, gone) = bounded::<()>(0);
        thread::Builder::new()
            .name("WasmCompilerEnd".to_owned())
            .spawn(move || {
                end.wait();
                drop(watching);
            })?;
        Ok(gone)
    });
    match gone {
        // The asker's ends leave this process with the answer: it keeps neither.
        Ok(gone) => {
            if reply.send(Some(channels)).is_ok() {
                let asked = Instant::now();
                let mut unread = false;
                loop {
                    let left = setup.wall_time.saturating_sub(asked.elapsed());
                    if left.is_zero() {
                        break;
                    }
                    select! {
                        recv(gone) -> _ => break,
                        recv(ended) -> _ => break,
                        default(left.min(THREADS_LOOK)) => {
                            match (process.threads(), process.thread_limit()) {
                                (Some(threads), Some(limit)) if threads > limit => {
                                    warn!(
                                        "A WebAssembly compiler has {threads} threads, more \
                                         than the {limit} that it may have; it is ended"
                                    );
                                    break;
                                },
                                // It goes on: the wall time and its job still hold. A compiler
                                // that has just ended has no number either, and is no news.
                                (None, Some(_)) if !unread && !process.has_ended() => {
                                    unread = true;
                                    warn!(
                                        "The threads of a WebAssembly compiler cannot be \
                                         counted; their limit is not held while that lasts"
                                    );
                                },
                                _ => {},
                            }
                        },
                    }
                }
            }
        },
        Err(error) => {
            warn!("Cannot watch a WebAssembly compiler: {error}");
            let _ = reply.send(None);
        },
    }
    process.kill();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each asker is given as its share and its process.
    fn state(running: &[(u64, u64)], waiting: &[(u64, u64)]) -> State {
        State {
            running: running
                .iter()
                .map(|&(share, requester)| Running {
                    serial: 0,
                    requester,
                    share,
                    number: 0,
                    end: None,
                })
                .collect(),
            waiting: waiting
                .iter()
                .map(|&(share, requester)| Waiting {
                    requester,
                    share,
                    number: 1,
                    reply: generic_channel::channel().unwrap().0,
                })
                .collect(),
            started: 0,
        }
    }

    /// An asker may use a number again while the process of the first compile under it is
    /// still there.
    #[test]
    fn one_of_two_compilers_with_the_same_number_ends() {
        let mut state = State::default();
        let first = state.started(1, 1, 1, unbounded().0);
        state.end(|requester, number| (requester, number) == (1, 1));
        state.started(1, 1, 1, unbounded().0);
        state.ended(first);
        assert_eq!(state.running.len(), 1);
    }

    #[test]
    fn a_second_compiler_only_while_no_other_share_waits() {
        let next = |running: &[u64], waiting: &[u64]| {
            let alone =
                |shares: &[u64]| -> Vec<_> { shares.iter().map(|&share| (share, share)).collect() };
            state(&alone(running), &alone(waiting))
                .next()
                .map(|waiting| waiting.share)
        };
        assert_eq!(next(&[1], &[1, 2]), Some(2));
        assert_eq!(next(&[1], &[1, 1]), Some(1));
        assert_eq!(next(&[], &[3, 4]), Some(3));
        assert_eq!(next(&[1, 1], &[2]), None);
    }

    /// Issue #2070: the processes of one share are one asker.
    #[test]
    fn a_share_of_several_processes_is_one_asker() {
        // Another process of the share that has a compiler is not a new asker.
        let mut held = state(&[(1, 1)], &[(1, 2), (9, 3)]);
        assert_eq!(held.next().map(|waiting| waiting.requester), Some(3));

        // Share 1 asked from three processes before share 9 did: 9 comes after one of them.
        let mut state = state(&[], &[(1, 1), (1, 2), (1, 4), (9, 3)]);
        let mut order = Vec::new();
        while let Some(waiting) = state.next() {
            order.push(waiting.requester);
            // Each compile ends before the next, so none of its share is running.
            state.running.clear();
        }
        assert_eq!(order, [1, 3, 2, 4]);
    }
}
