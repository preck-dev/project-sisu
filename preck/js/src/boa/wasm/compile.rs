// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Compiling, on threads of its own (`docs/design/boa-swap/milestone-8.md`, section 7).
//!
//! Each compile is made by a compiler process of its own (issue #1990), which has the limits. A
//! process has [`THREADS`] threads that wait for one, and no more, and the script's thread only
//! waits: for `new WebAssembly.Module` where it stands, until the result or an interrupt, and
//! for the forms with a promise not at all. A compile that nobody waits for any more is not
//! started, and one that has started is ended. Those whose compiles wait are served in turn:
//! each an [`Owner`], which the engine takes to be a tab, with its workers.

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use boa_engine::error::RuntimeLimitError;
use boa_engine::{JsError, JsNativeError};

use super::limits::{Code, CodeWaiting, met};
use super::sections::Sections;
use super::{MODULE_BYTES, Module, build, throw_compile_error};
use crate::boa::context::JSContext;
use crate::boa::dom::ContextAccess;

/// The threads of the process that compile.
pub(super) const THREADS: usize = 2;

/// The bytes of all modules that wait for a thread or are being compiled. Each is a copy of the
/// page's bytes.
const WAITING_BYTES: usize = 8 * MODULE_BYTES;

/// The most of [`WAITING_BYTES`] that one owner may have. One that has nothing waiting is
/// given one module even when all of them are taken, so that no page can have the module of
/// another refused.
const OWNER_BYTES: usize = WAITING_BYTES / 2;

/// What a script's thread has: a test's compiler compiles on this thread.
const STACK_BYTES: usize = 8 * 1024 * 1024;

/// How often a thread that waits for a compile looks at its interrupt flag.
const LOOK_AT_THE_FLAG: Duration = Duration::from_millis(10);

/// Why there is no module.
#[derive(Debug)]
pub enum Refusal {
    /// The module, or what waits to be compiled, is over a limit: a `RangeError`.
    Limit(&'static str),
    /// The bytes are no module that can be compiled: a `CompileError`.
    Invalid(String),
    /// There is no room for the compiled code, unless a collection makes some. The script's
    /// thread makes it, with [`settle`].
    CodeFull(Unshared),
}

/// What a [`Refusal::Limit`] says of compiled code.
pub(super) const CODE_FULL: &str = "too much compiled code is held by this process";

/// A module that is loaded and has no share of the code that the process may hold.
pub struct Unshared {
    pub(super) inner: wasmtime::Module,
    pub(super) sections: Arc<Sections>,
    pub(super) bytes: usize,
    pub(super) _waiting: CodeWaiting,
}

impl std::fmt::Debug for Unshared {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Unshared({} bytes)", self.bytes)
    }
}

/// What a result of [`compile_off_thread`] is on the script's thread: a module that found no
/// room for its code is given it after a collection, or is refused.
///
/// The collection is why this takes the context (`boa::context`).
///
/// # Errors
/// The refusal, which is never [`Refusal::CodeFull`].
pub fn settle(_cx: &mut JSContext, result: Result<Module, Refusal>) -> Result<Module, Refusal> {
    match result {
        Err(Refusal::CodeFull(unshared)) => match Code::take_or_collect(unshared.bytes) {
            Some(code) => Ok(Module {
                inner: unshared.inner,
                sections: unshared.sections,
                code: Arc::new(code),
            }),
            None => Err(Refusal::Limit(CODE_FULL)),
        },
        result => result,
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Who asks for a compile. Compiles wait in turn by owner, and an owner has a share of what
/// may wait.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Owner(u64);

impl Owner {
    /// The owner that `key` names: the same for the same key.
    pub fn of(key: impl Hash) -> Owner {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        Owner(hasher.finish())
    }

    /// The thread that asks, for a host that has no pages.
    fn this_thread() -> Owner {
        Owner::of(thread::current().id())
    }
}

/// What waits for a thread.
#[derive(Default)]
struct Queue {
    /// The jobs of each owner, the owner whose turn is next first. None is without a job.
    owners: VecDeque<(Owner, VecDeque<Job>)>,
    /// The bytes of each owner's modules that wait or are being compiled.
    bytes: HashMap<Owner, usize>,
}

impl Queue {
    fn push(&mut self, owner: Owner, job: Job) {
        match self.owners.iter_mut().find(|(of, _)| *of == owner) {
            Some((_, jobs)) => jobs.push_back(job),
            None => self.owners.push_back((owner, VecDeque::from([job]))),
        }
    }

    /// The oldest job of the owner whose turn it is. Its next turn comes after all others'.
    fn pop(&mut self) -> Option<Job> {
        let (owner, mut jobs) = self.owners.pop_front()?;
        let job = jobs.pop_front();
        if !jobs.is_empty() {
            self.owners.push_back((owner, jobs));
        }
        job
    }
}

static QUEUE: LazyLock<Mutex<Queue>> = LazyLock::new(Mutex::default);
static SOMETHING_WAITS: Condvar = Condvar::new();

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether there is a thread to compile on. The threads are started once.
static STARTED: LazyLock<bool> = LazyLock::new(|| {
    let started = (0..THREADS)
        .filter(|_| {
            thread::Builder::new()
                .name("WasmCompile".to_owned())
                .stack_size(STACK_BYTES)
                .spawn(|| {
                    loop {
                        let mut waiting = queue();
                        let job = loop {
                            if let Some(job) = waiting.pop() {
                                break job;
                            }
                            waiting = SOMETHING_WAITS
                                .wait(waiting)
                                .unwrap_or_else(PoisonError::into_inner);
                        };
                        // The lock is let go before the job runs.
                        drop(waiting);
                        job();
                    }
                })
                .is_ok()
        })
        .count();
    started > 0
});

/// The share of [`WAITING_BYTES`] of one job, given back when the job goes.
struct Waiting(Owner, usize);

impl Waiting {
    fn take(owner: Owner, bytes: usize) -> Option<Waiting> {
        let mut queue = queue();
        let all: usize = queue.bytes.values().sum();
        let own = queue.bytes.get(&owner).copied().unwrap_or(0);
        if (own > 0 && all + bytes > WAITING_BYTES) || own + bytes > OWNER_BYTES {
            return None;
        }
        queue.bytes.insert(owner, own + bytes);
        Some(Waiting(owner, bytes))
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut queue = queue();
        if let Some(bytes) = queue.bytes.get_mut(&self.0) {
            *bytes -= self.1;
            if *bytes == 0 {
                queue.bytes.remove(&self.0);
            }
        }
    }
}

/// Compiles `bytes` for `owner` on a thread of its own and gives the result to `done`, on that
/// thread, or on this one if the module is refused before it gets there. If `wanted` says no
/// when a thread gets to it, nothing is compiled and `done` is dropped. The compiler asks it
/// again while it compiles.
pub fn compile_off_thread(
    owner: Owner,
    bytes: Vec<u8>,
    wanted: impl Fn() -> bool + Send + 'static,
    done: impl FnOnce(Result<Module, Refusal>) + Send + 'static,
) {
    if bytes.len() > MODULE_BYTES {
        return done(Err(Refusal::Limit(
            "the module is too large to be compiled",
        )));
    }
    let Some(waiting) = Waiting::take(owner, bytes.len()) else {
        return done(Err(Refusal::Limit("too much is waiting to be compiled")));
    };
    if !*STARTED {
        return done(Err(Refusal::Limit("there is no thread to compile on")));
    }
    let asker = thread::current().id();
    let job = move || {
        let _waiting = waiting;
        if !wanted() {
            return;
        }
        // A fault in loading must not take the thread along.
        let result = catch_unwind(AssertUnwindSafe(|| build(&bytes, &wanted, asker)))
            .unwrap_or_else(|_| Err(Refusal::Invalid("the compiler failed".to_owned())));
        done(result);
    };
    queue().push(owner, Box::new(job));
    SOMETHING_WAITS.notify_one();
}

/// Leaves the exception for `refusal` pending.
pub fn throw_refusal(cx: &mut JSContext, refusal: Refusal) {
    match refusal {
        // Not settled: there is no module to give.
        Refusal::CodeFull(_) => throw_refusal(cx, Refusal::Limit(CODE_FULL)),
        Refusal::Limit(message) => {
            met(message);
            cx.set_pending(JsNativeError::range().with_message(message).into());
        },
        Refusal::Invalid(message) => throw_compile_error(cx, &message),
    }
}

/// Compiles a module while the script waits, as `new WebAssembly.Module` does. A
/// `CompileError` or a `RangeError` is pending if it cannot be. An interrupt of the thread ends
/// the wait: then what is pending is the interrupt, which no script catches.
///
/// # Errors
/// If there is no module, or the wait was ended.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn compile(cx: &mut JSContext, bytes: &[u8]) -> Result<Module, ()> {
    compile_for(cx, Owner::this_thread(), bytes)
}

/// [`compile`](self::compile) for an owner that the host names.
///
/// # Errors
/// As `compile`.
#[expect(
    clippy::result_unit_err,
    reason = "the exception is pending on the context"
)]
pub fn compile_for(cx: &mut JSContext, owner: Owner, bytes: &[u8]) -> Result<Module, ()> {
    let interrupt = cx.boa_context().interrupt_flag();
    let interrupted = |cx: &mut JSContext| {
        cx.set_pending(JsError::from(RuntimeLimitError::Interrupted));
        Err(())
    };
    // Looked at before a compile starts: a thread that is to end starts none.
    if interrupt.load(Ordering::Acquire) {
        return interrupted(cx);
    }
    let abandoned = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::channel();
    let wanted = abandoned.clone();
    compile_off_thread(
        owner,
        bytes.to_vec(),
        move || !wanted.load(Ordering::Acquire),
        move |result| {
            // Nobody listens after an interrupt.
            let _ = sender.send(result);
        },
    );
    let result = loop {
        match receiver.recv_timeout(LOOK_AT_THE_FLAG) {
            Ok(result) => break result,
            Err(RecvTimeoutError::Timeout) if interrupt.load(Ordering::Acquire) => {
                abandoned.store(true, Ordering::Release);
                return interrupted(cx);
            },
            Err(RecvTimeoutError::Timeout) => {},
            Err(RecvTimeoutError::Disconnected) => {
                break Err(Refusal::Invalid("the compiler failed".to_owned()));
            },
        }
    };
    settle(cx, result).map_err(|refusal| throw_refusal(cx, refusal))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use boa_engine::Context;
    use boa_gc::Gc;

    use super::super::limits::{ALL_CODE, PROCESS_CODE};
    use super::*;
    use crate::boa::context::in_native_function;

    const EMPTY: &[u8] = b"\0asm\x01\0\0\0";

    /// The threads are the process's, so the tests that hold them run one at a time. A test
    /// that takes all the code of the process would fail their compiles, so not beside those.
    fn alone() -> [MutexGuard<'static, ()>; 2] {
        static ALONE: Mutex<()> = Mutex::new(());
        crate::boa::wasm::set_compiler(preck_wasm_compiler::InThisProcess);
        [&ALL_CODE, &ALONE].map(|lock| lock.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Holds every thread until the sender that is returned is dropped.
    fn hold_every_thread() -> mpsc::Sender<()> {
        let (release, released) = mpsc::channel::<()>();
        let released = Arc::new(Mutex::new(released));
        let (started, starts) = mpsc::channel();
        for _ in 0..THREADS {
            let (released, started) = (released.clone(), started.clone());
            compile_off_thread(
                Owner::of("held"),
                EMPTY.to_vec(),
                move || {
                    started.send(()).unwrap();
                    let _ = released.lock().unwrap().recv();
                    false
                },
                |_| unreachable!(),
            );
        }
        for _ in 0..THREADS {
            starts.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        release
    }

    fn compile_in(context: &mut Context, bytes: &[u8]) -> Result<bool, JsError> {
        in_native_function(context, |cx| compile(cx, bytes).is_ok())
    }

    #[test]
    fn an_interrupt_ends_the_wait() {
        let _alone = alone();
        let release = hold_every_thread();
        let flag = Arc::new(AtomicBool::new(false));
        let mut context = Context::default();
        context.set_interrupt_flag(flag.clone());
        let asking = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            let asked = Instant::now();
            flag.store(true, Ordering::Release);
            asked
        });
        let ended = compile_in(&mut context, EMPTY);
        let now = Instant::now();
        let asked = asking.join().unwrap();
        assert!(now.duration_since(asked) < Duration::from_millis(100));
        // What is no value: script cannot catch it.
        assert!(
            ended
                .unwrap_err()
                .to_string()
                .contains("the host interrupted")
        );
        drop(release);
    }

    #[test]
    fn no_compile_starts_on_a_thread_that_is_interrupted() {
        let _alone = alone();
        let mut context = Context::default();
        context.set_interrupt_flag(Arc::new(AtomicBool::new(true)));
        assert!(compile_in(&mut context, EMPTY).is_err());
    }

    #[test]
    fn a_compile_waits_for_a_thread_and_one_that_is_not_wanted_is_not_made() {
        let _alone = alone();
        let release = hold_every_thread();
        let (sender, receiver) = mpsc::channel();
        let not_wanted = sender.clone();
        compile_off_thread(
            Owner::this_thread(),
            EMPTY.to_vec(),
            || false,
            move |result| {
                not_wanted.send(("not wanted", result.is_ok())).unwrap();
            },
        );
        compile_off_thread(
            Owner::this_thread(),
            EMPTY.to_vec(),
            || true,
            move |result| {
                sender.send(("wanted", result.is_ok())).unwrap();
            },
        );
        assert!(
            receiver.recv_timeout(Duration::from_millis(200)).is_err(),
            "compiled while every thread is held"
        );
        drop(release);
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(10)).unwrap(),
            ("wanted", true)
        );
        // Both senders are gone: the other was dropped, not called.
        assert!(receiver.recv_timeout(Duration::from_secs(10)).is_err());
    }

    #[test]
    fn what_waits_has_a_limit_and_is_given_back() {
        let _alone = alone();
        let release = hold_every_thread();
        let (sender, receiver) = mpsc::channel();
        let large = vec![0; MODULE_BYTES];
        for _ in 0..=OWNER_BYTES / MODULE_BYTES {
            let sender = sender.clone();
            compile_off_thread(
                Owner::this_thread(),
                large.clone(),
                || true,
                move |result| {
                    sender.send(result.map(|_| ())).unwrap();
                },
            );
        }
        // What is over the limit is refused at once, while every thread is held.
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(10)).unwrap(),
            Err(Refusal::Limit(_))
        ));
        drop(release);
        drop(sender);
        while receiver.recv_timeout(Duration::from_secs(60)).is_ok() {}
        // Everything was given back: a module of the largest size is taken again.
        let (sender, receiver) = mpsc::channel();
        compile_off_thread(
            Owner::this_thread(),
            large,
            || true,
            move |result| {
                sender.send(result.map(|_| ())).unwrap();
            },
        );
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(60)).unwrap(),
            Err(Refusal::Invalid(_))
        ));
    }

    /// With all that may wait taken, one who has nothing waiting is still given a module.
    #[test]
    fn one_who_has_nothing_waiting_is_not_refused() {
        let _alone = alone();
        let release = hold_every_thread();
        let (refusals, refused) = mpsc::channel();
        let (done, all_gone) = mpsc::channel::<()>();
        let ask = |name: &'static str, bytes: usize| {
            let (refusals, done) = (refusals.clone(), done.clone());
            compile_off_thread(
                Owner::of(name),
                vec![0; bytes],
                || false,
                move |_| {
                    let _done = done;
                    refusals.send(name).unwrap();
                },
            );
        };
        for name in ["first", "second"] {
            for _ in 0..OWNER_BYTES / MODULE_BYTES {
                // A little less: the jobs that hold the threads have bytes too.
                ask(name, MODULE_BYTES - 1024);
            }
        }
        ask("third", 1 << 20);
        assert!(refused.try_recv().is_err());
        // But only one: the next is over.
        ask("third", 1 << 20);
        assert_eq!(refused.try_recv(), Ok("third"));
        drop(release);
        // The jobs give their bytes back before the next test.
        drop(done);
        assert_eq!(
            all_gone.recv_timeout(Duration::from_secs(10)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    /// Code that a removed frame holds: garbage that no collection has taken yet.
    #[derive(boa_gc::Trace, boa_gc::Finalize)]
    struct Held {
        #[unsafe_ignore_trace]
        _code: Code,
    }

    #[test]
    fn code_that_is_garbage_is_collected_before_a_module_is_refused() {
        let _alone = alone();
        let mut context = Context::default();
        let held = Gc::new(Held {
            _code: Code::take(PROCESS_CODE).expect("all of it"),
        });
        // While it is held, the module is refused.
        let refused = compile_in(&mut context, EMPTY).expect_err("all the code is held");
        assert!(refused.to_string().contains(CODE_FULL), "{refused}");
        drop(held);
        assert!(Code::take(1).is_none(), "not collected yet");
        assert!(matches!(compile_in(&mut context, EMPTY), Ok(true)));
    }

    /// The room in which code waits is the asking thread's, not the compile thread's.
    #[test]
    fn a_thread_without_room_for_waiting_code_does_not_take_it_from_another() {
        let _alone = alone();
        let _held = Code::take(PROCESS_CODE).expect("all of it");
        let _room = CodeWaiting::take(thread::current().id(), preck_wasm_compiler::ARTIFACT_BYTES)
            .expect("this thread's room");
        let ask = || {
            let (sender, receiver) = mpsc::channel();
            compile_off_thread(
                Owner::this_thread(),
                EMPTY.to_vec(),
                || true,
                move |result| sender.send(result).unwrap(),
            );
            receiver.recv_timeout(Duration::from_secs(10)).unwrap()
        };
        assert!(matches!(ask(), Err(Refusal::Limit(CODE_FULL))));
        thread::scope(|scope| {
            scope.spawn(|| assert!(matches!(ask(), Err(Refusal::CodeFull(_)))));
        });
    }

    /// One owner cannot take all that may wait, and its jobs do not all go before another's.
    #[test]
    fn owners_are_served_in_turn() {
        let _alone = alone();
        let release = hold_every_thread();
        let (order, ordered) = mpsc::channel();
        let (refusals, refused) = mpsc::channel();
        let ask = |name: &'static str| {
            let (order, refusals) = (order.clone(), refusals.clone());
            compile_off_thread(
                Owner::of(name),
                vec![0; OWNER_BYTES / 8],
                move || {
                    order.send(name).unwrap();
                    // So that two threads say the order of the queue.
                    thread::sleep(Duration::from_millis(100));
                    false
                },
                move |_| refusals.send(name).unwrap(),
            );
        };
        // This owner queues until it is refused.
        let mut queued = 0;
        while refused.try_recv().is_err() {
            ask("first");
            queued += 1;
        }
        queued -= 1;
        // Another is still taken, and comes before the rest of the first one's.
        ask("second");
        assert!(refused.try_recv().is_err());
        drop(release);
        let served: Vec<_> = (0..=queued)
            .map(|_| ordered.recv_timeout(Duration::from_secs(10)).unwrap())
            .collect();
        let place = served.iter().position(|name| *name == "second");
        assert!(place < Some(3), "served in the order {served:?}");
    }
}
