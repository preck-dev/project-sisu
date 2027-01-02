// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A process that crashes while the allocator's lock is held still ends (issue #2863).
//!
//! The crash handler is compiled into this program, whose allocator has a lock that the test can
//! hold: the handler then waits for ever at the first thing that it allocates. This program has a
//! `main` of its own, because a lockdown is entered by a process with one thread.

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[allow(dead_code)]
#[path = "../backtrace.rs"]
mod backtrace;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[allow(dead_code, unused_imports)]
#[path = "../crash_handler.rs"]
mod crash_handler;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod linux {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::ffi::c_void;
    use std::io::Read;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Duration, Instant};
    use std::{env, thread};

    use preck_process::{ChildKind, CompilerLockdown, LinuxLockdown, Lockdown};

    use crate::crash_handler;

    /// Set for the second run of this program, which is the one that crashes: how it is locked
    /// down.
    const CRASH: &str = "PRECK_TEST_CRASH";

    /// The lock of the allocator, which is not given to the thread that holds it a second time.
    static ALLOCATOR_LOCK: Mutex<()> = Mutex::new(());

    struct Locking;

    // SAFETY: each call is the system allocator's, under a lock.
    unsafe impl GlobalAlloc for Locking {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if BUSY_MILLISECONDS.load(Ordering::SeqCst) != 0 {
                work(BUSY_MILLISECONDS.swap(0, Ordering::SeqCst));
            }
            let _lock = ALLOCATOR_LOCK.lock();
            // SAFETY: as the caller of this function promises.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            let _lock = ALLOCATOR_LOCK.lock();
            // SAFETY: as the caller of this function promises.
            unsafe { System.dealloc(pointer, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: Locking = Locking;

    /// How long the next allocation keeps its thread working, once. Zero for not at all.
    static BUSY_MILLISECONDS: AtomicU64 = AtomicU64::new(0);

    /// Use this much processor time on this thread, and no memory.
    fn work(milliseconds: u64) {
        let used = || {
            // SAFETY: a time of zeros is a valid value, which the system writes.
            unsafe {
                let mut time: libc::timespec = std::mem::zeroed();
                libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time);
                Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
            }
        };
        let end = used().saturating_add(Duration::from_millis(milliseconds));
        while used() < end {
            std::hint::spin_loop();
        }
    }

    /// Whether `malloc` is held too. Rust's standard library takes some of its memory from the
    /// system's allocator and not from [`ALLOCATOR`], a thread's record for one.
    #[cfg(target_env = "gnu")]
    static MALLOC_HELD: AtomicBool = AtomicBool::new(false);

    /// Takes the place of the C library's `malloc` in this program.
    ///
    /// # Safety
    ///
    /// As `malloc`.
    #[cfg(target_env = "gnu")]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn malloc(size: libc::size_t) -> *mut c_void {
        unsafe extern "C" {
            fn __libc_malloc(size: libc::size_t) -> *mut c_void;
        }
        while MALLOC_HELD.load(Ordering::SeqCst) {
            // SAFETY: waits for a signal, and takes nothing.
            unsafe { libc::pause() };
        }
        // SAFETY: as the caller of this function promises.
        unsafe { __libc_malloc(size) }
    }

    /// Crash as a process does whose allocator aborts: on the thread that holds its lock.
    fn crash(lockdown: &str) {
        crash_handler::install();
        let (lockdown, then) = lockdown.split_once(", ").unwrap_or((lockdown, "waits"));
        match lockdown {
            "none" => {},
            "no limit" => return crash_without_a_limit(),
            "content" => LinuxLockdown::new()
                .enter(ChildKind::Content)
                .expect("the lockdown of a content process"),
            "compiler" => CompilerLockdown::new()
                .enter(ChildKind::Compiler)
                .expect("the lockdown of the compiler"),
            other => panic!("no lockdown is called {other}"),
        }
        // The lock stays held, so that the handler waits for ever, unless the test asks for a
        // handler that works: for a while, or for ever.
        let _held = match then {
            "waits" => Some(ALLOCATOR_LOCK.lock()),
            "works" => {
                BUSY_MILLISECONDS.store(3_000, Ordering::SeqCst);
                None
            },
            "never stops working" => {
                crash_handler::TRACE_TIME_LIMIT_SECONDS.store(4, Ordering::SeqCst);
                BUSY_MILLISECONDS.store(u64::MAX, Ordering::SeqCst);
                None
            },
            other => panic!("the handler cannot be made to do: {other}"),
        };
        // SAFETY: `raise` takes a number and reads no memory of ours.
        unsafe { libc::raise(libc::SIGSEGV) };
    }

    /// Crash where the system gave no stack for the time limit, on a thread that Rust did not
    /// start: such a thread's record is made, in memory, when its name is first asked for.
    fn crash_without_a_limit() {
        crash_handler::LIMIT_STACK.store(std::ptr::null_mut(), Ordering::SeqCst);

        extern "C" fn crashing(_: *mut c_void) -> *mut c_void {
            let _held = ALLOCATOR_LOCK.lock();
            #[cfg(target_env = "gnu")]
            MALLOC_HELD.store(true, Ordering::SeqCst);
            // SAFETY: `raise` takes a number and reads no memory of ours.
            unsafe { libc::raise(libc::SIGSEGV) };
            std::ptr::null_mut()
        }

        // SAFETY: a thread with the usual attributes, which is waited for and takes nothing.
        unsafe {
            let mut foreign: libc::pthread_t = std::mem::zeroed();
            let made = libc::pthread_create(
                &mut foreign,
                std::ptr::null(),
                crashing,
                std::ptr::null_mut(),
            );
            assert_eq!(made, 0, "a thread");
            libc::pthread_join(foreign, std::ptr::null_mut());
        }
    }

    /// Run this program again to crash under `lockdown`. It must end with the signal of the
    /// crash. Gives what it wrote and how long it took.
    fn crashed_run(lockdown: &str) -> (String, Duration) {
        let mut command = Command::new(env::current_exe().expect("this program"));
        command
            .env(CRASH, lockdown)
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if lockdown == "compiler" {
            // The limits that the lockdown of the compiler reads from its environment.
            CompilerLockdown::new()
                .prepare(ChildKind::Compiler, &mut command)
                .expect("the limits of the compiler");
        }
        let started = Instant::now();
        let mut child = command.spawn().expect("the second run");
        while child.try_wait().expect("its state").is_none() {
            // Under the 20 seconds that nextest gives a test.
            if started.elapsed() > Duration::from_secs(12) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the crashed process did not end");
            }
            thread::sleep(Duration::from_millis(20));
        }
        let took = started.elapsed();
        let status = child.wait().expect("its state");
        let mut error = Vec::new();
        child
            .stderr
            .take()
            .expect("its output")
            .read_to_end(&mut error)
            .expect("its output");
        let error = String::from_utf8_lossy(&error).into_owned();
        assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}\n{error}");
        assert!(error.contains("Caught signal 11"), "{error}");
        (error, took)
    }

    fn without_a_lockdown() {
        let (error, took) = crashed_run("none");
        // The handler did wait for the lock: it is the time limit that ended the process.
        assert!(took >= Duration::from_secs(2), "{took:?}\n{error}");
    }

    fn under_the_lockdown() {
        let (error, took) = crashed_run("content");
        assert!(error.contains("preck-lockdown: "), "{error}");
        assert!(took >= Duration::from_secs(2), "{took:?}\n{error}");
    }

    /// A trace that takes longer than a waiting thread is given is written to its end, as long as
    /// the thread works: here under a lockdown and without one.
    fn a_trace_that_takes_long_is_written() {
        for lockdown in ["none, works", "content, works"] {
            let (error, took) = crashed_run(lockdown);
            assert!(took >= Duration::from_secs(3), "{took:?}\n{error}");
            // The frame of this program's `main`, by its name or its place.
            assert!(
                error.matches("crash_while_allocating").count() >= 3,
                "{lockdown}\n{error}"
            );
        }
    }

    /// A handler that works for ever is ended too, by the limit on the whole.
    fn a_handler_that_never_stops_working_is_ended() {
        let (_, took) = crashed_run("content, never stops working");
        assert!(took >= Duration::from_secs(4), "{took:?}");
    }

    /// The compiler's lockdown allows no second thread, so there is no time limit: the trace is
    /// then written without a thing that allocates, to its last frame.
    fn under_a_lockdown_without_threads() {
        let (error, _) = crashed_run("compiler");
        // The frame of this program's `main`, by its place.
        assert!(
            error.matches("crash_while_allocating-").count() >= 3,
            "{error}"
        );
    }

    /// Without a time limit nothing may allocate, the thread's name included.
    fn without_a_time_limit() {
        crashed_run("no limit");
    }

    pub fn main() {
        if let Ok(lockdown) = env::var(CRASH) {
            crash(&lockdown);
            return;
        }

        let tests: [(&str, fn()); 6] = [
            ("without_a_lockdown", without_a_lockdown),
            ("under_the_lockdown", under_the_lockdown),
            (
                "a_trace_that_takes_long_is_written",
                a_trace_that_takes_long_is_written,
            ),
            (
                "a_handler_that_never_stops_working_is_ended",
                a_handler_that_never_stops_working_is_ended,
            ),
            (
                "under_a_lockdown_without_threads",
                under_a_lockdown_without_threads,
            ),
            ("without_a_time_limit", without_a_time_limit),
        ];
        // nextest asks for the list, and then runs one test by its name; `cargo test` runs the
        // program with the filters that it was given. None of the tests is ignored.
        let mut arguments = env::args().skip(1);
        let (mut list, mut ignored, mut exact) = (false, false, false);
        let mut filters = Vec::new();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--list" => list = true,
                "--ignored" => ignored = true,
                "--exact" => exact = true,
                "--format" => _ = arguments.next(),
                flag if flag.starts_with('-') => {},
                _ => filters.push(argument),
            }
        }
        for (name, test) in tests {
            let chosen = filters.is_empty() ||
                filters.iter().any(|filter| {
                    if exact {
                        name == filter
                    } else {
                        name.contains(filter.as_str())
                    }
                });
            if ignored || !chosen {
                continue;
            }
            if list {
                println!("{name}: test");
            } else {
                test();
                println!("test {name} ... ok");
            }
        }
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn main() {
    linux::main();
}

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
fn main() {}
