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
    use std::sync::atomic::{AtomicBool, Ordering};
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
        let _held = ALLOCATOR_LOCK.lock();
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

        let tests: [(&str, fn()); 4] = [
            ("without_a_lockdown", without_a_lockdown),
            ("under_the_lockdown", under_the_lockdown),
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
