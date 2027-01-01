/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Selecting the default global allocator for Servo, and exposing common
//! allocator introspection APIs for memory profiling.

use std::os::raw::c_void;

#[cfg(not(feature = "allocation-tracking"))]
#[global_allocator]
static ALLOC: Allocator = Allocator;

#[cfg(feature = "allocation-tracking")]
#[global_allocator]
static ALLOC: crate::tracking::AccountingAlloc<Allocator> =
    crate::tracking::AccountingAlloc::with_allocator(Allocator);

#[cfg(feature = "allocation-tracking")]
mod tracking;

pub fn is_tracking_unmeasured() -> bool {
    cfg!(feature = "allocation-tracking")
}

pub fn dump_unmeasured(_writer: impl std::io::Write) {
    #[cfg(feature = "allocation-tracking")]
    ALLOC.dump_unmeasured_allocations(_writer);
}

pub fn disable_unmeasured_tracking() {
    #[cfg(feature = "allocation-tracking")]
    ALLOC.disable();
}

pub struct HeapReport {
    pub path: &'static str,
    pub size: Option<usize>,
}

pub use crate::platform::*;

type EnclosingSizeFn = unsafe extern "C" fn(*const c_void) -> usize;

/// To be called when a page has finished loading, and when a page goes. Once neither has happened in this
/// process for ten seconds, and at the latest a minute after the first that waits, the pages of freed memory
/// are given back to the system, where the C library keeps them: glibc's `free` gives back little but the
/// end of a heap, so what a page freed stays with the process. Does nothing elsewhere.
///
/// The C library's allocator is that of the whole program without the feature `use-jemalloc`, and that of
/// the C and C++ libraries with it.
pub fn give_free_memory_back_later() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    TRIM.ask();
}

/// Whether a call of [`give_free_memory_back_later`] is still to be answered. For the tests.
pub fn free_memory_waits_to_be_given_back() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    return TRIM.is_waiting();
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    false
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
static TRIM: delayed::Delayed<fn()> = delayed::Delayed::new(
    std::time::Duration::from_secs(10),
    std::time::Duration::from_secs(60),
    give_free_memory_back,
);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_free_memory_back() {
    // SAFETY: `malloc_trim` may be called at any time, from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod delayed {
    use std::sync::{Mutex, PoisonError};
    use std::thread;
    use std::time::{Duration, Instant};

    #[derive(Clone, Copy)]
    struct Waiting {
        /// When the action runs, unless it is asked for again before.
        due: Instant,
        /// Asking again does not put it off beyond this.
        latest: Instant,
    }

    /// An action that runs once it has not been asked for during `quiet`, and at the latest `bound` after
    /// the first time that it was, on a thread of its own, which ends with it.
    pub(crate) struct Delayed<A> {
        quiet: Duration,
        bound: Duration,
        action: A,
        waiting: Mutex<Option<Waiting>>,
    }

    impl<A: Fn() + Sync> Delayed<A> {
        pub(crate) const fn new(quiet: Duration, bound: Duration, action: A) -> Self {
            Self {
                quiet,
                bound,
                action,
                waiting: Mutex::new(None),
            }
        }

        pub(crate) fn ask(&'static self) {
            let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            if let Some(waiting) = waiting.as_mut() {
                waiting.due = (now + self.quiet).min(waiting.latest);
                return;
            }
            *waiting = Some(Waiting {
                due: now + self.quiet,
                latest: now + self.bound,
            });
            let thread = thread::Builder::new()
                .name("MemoryTrim".to_owned())
                .spawn(move || self.wait_and_run());
            if let Err(error) = thread {
                log::warn!("No thread to give freed memory back: {error}");
                *waiting = None;
            }
        }

        pub(crate) fn is_waiting(&self) -> bool {
            self.waiting
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
        }

        fn wait_and_run(&self) {
            loop {
                let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
                let Some(Waiting { due, .. }) = *waiting else {
                    return;
                };
                let left = due.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    // Cleared before the action: what is asked for from now on gets a run of its own.
                    *waiting = None;
                    break;
                }
                drop(waiting);
                thread::sleep(left);
            }
            (self.action)();
        }
    }
}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod delayed_tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    use super::delayed::Delayed;

    /// Long enough for a busy machine.
    const PATIENCE: Duration = Duration::from_secs(20);

    /// A `Delayed` whose action sends the time at which it ran.
    fn delayed(
        quiet: Duration,
        bound: Duration,
    ) -> (&'static Delayed<impl Fn() + Sync>, Receiver<Instant>) {
        let (sender, receiver) = channel();
        let action = move || sender.send(Instant::now()).unwrap();
        (
            Box::leak(Box::new(Delayed::new(quiet, bound, action))),
            receiver,
        )
    }

    #[test]
    fn two_loads_give_one_run() {
        let quiet = Duration::from_millis(200);
        let (delayed, runs) = delayed(quiet, PATIENCE);
        delayed.ask();
        delayed.ask();
        runs.recv_timeout(PATIENCE).unwrap();
        assert!(runs.recv_timeout(quiet * 3).is_err());
    }

    #[test]
    fn a_load_puts_the_run_off() {
        let quiet = Duration::from_millis(500);
        let (delayed, runs) = delayed(quiet, PATIENCE);
        delayed.ask();
        std::thread::sleep(quiet / 2);
        let second = Instant::now();
        delayed.ask();
        let ran = runs.recv_timeout(PATIENCE).unwrap();
        assert!(ran >= second + quiet, "ran {:?} after", ran - second);
    }

    #[test]
    fn a_load_after_a_run_gives_another() {
        let (delayed, runs) = delayed(Duration::from_millis(50), PATIENCE);
        delayed.ask();
        runs.recv_timeout(PATIENCE).unwrap();
        delayed.ask();
        runs.recv_timeout(PATIENCE).unwrap();
    }

    #[test]
    fn loads_that_never_pause_do_not_put_the_run_off_beyond_the_bound() {
        let (delayed, runs) = delayed(Duration::from_secs(2), Duration::from_secs(3));
        let began = Instant::now();
        while runs.try_recv().is_err() {
            assert!(began.elapsed() < PATIENCE, "no run while loads go on");
            delayed.ask();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod trim_tests {
    /// The resident memory of this process, in bytes.
    fn resident() -> usize {
        let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
        let pages: usize = statm.split_whitespace().nth(1).unwrap().parse().unwrap();
        // SAFETY: `sysconf` only reads.
        pages * unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize
    }

    #[test]
    fn freed_memory_between_blocks_in_use_goes_back_to_the_system() {
        const SIZE: usize = 32 * 1024;
        // 128 MiB in blocks that are too small to be mapped one by one.
        let blocks: Vec<*mut libc::c_void> = (0..4096)
            .map(|_| {
                // SAFETY: the block is written within its size.
                unsafe {
                    let block = libc::malloc(SIZE);
                    assert!(!block.is_null());
                    libc::memset(block, 1, SIZE);
                    block
                }
            })
            .collect();
        // Every eighth block stays, so that the holes are not at the end of the heap.
        for (index, &block) in blocks.iter().enumerate() {
            if index % 8 != 7 {
                // SAFETY: allocated above and freed once.
                unsafe { libc::free(block) };
            }
        }
        let before = resident();
        super::give_free_memory_back();
        let after = resident();
        for block in blocks.iter().skip(7).step_by(8) {
            // SAFETY: allocated above and not freed yet.
            unsafe { libc::free(*block) };
        }
        assert!(
            before.saturating_sub(after) > 64 * 1024 * 1024,
            "resident before {before}, after {after}"
        );
    }
}

/// # Safety
/// No restrictions. The passed pointer is never dereferenced.
/// This function is only marked unsafe because the MallocSizeOfOps APIs
/// requires an unsafe function pointer.
#[cfg(feature = "allocation-tracking")]
unsafe extern "C" fn enclosing_size_impl(ptr: *const c_void) -> usize {
    let (adjusted, size) = crate::ALLOC.enclosing_size(ptr);
    if size != 0 {
        crate::ALLOC.note_allocation(adjusted, size);
    }
    size
}

#[expect(non_upper_case_globals)]
#[cfg(feature = "allocation-tracking")]
pub static enclosing_size: Option<EnclosingSizeFn> = Some(crate::enclosing_size_impl);

#[expect(non_upper_case_globals)]
#[cfg(not(feature = "allocation-tracking"))]
pub static enclosing_size: Option<EnclosingSizeFn> = None;

#[cfg(jemalloc_enabled)]
mod platform {
    use std::ffi::CStr;
    use std::mem::size_of_val;
    use std::os::raw::c_void;
    use std::ptr;

    use tikv_jemalloc_sys::mallctl;
    pub use tikv_jemallocator::Jemalloc as Allocator;

    pub fn heap_reports() -> Vec<crate::HeapReport> {
        vec![
            crate::HeapReport {
                path: "jemalloc-heap-allocated",
                size: jemalloc_stat(c"stats.allocated"),
            },
            crate::HeapReport {
                path: "jemalloc-heap-active",
                size: jemalloc_stat(c"stats.active"),
            },
            crate::HeapReport {
                path: "jemalloc-heap-mapped",
                size: jemalloc_stat(c"stats.mapped"),
            },
        ]
    }

    fn jemalloc_stat(value_name: &CStr) -> Option<usize> {
        // Before we request the measurement of interest, we first send an "epoch"
        // request. Without that jemalloc gives cached statistics(!) which can be
        // highly inaccurate.
        let epoch_c_name = c"epoch";
        let mut epoch: u64 = 0;
        let epoch_ptr = &raw mut epoch;
        let mut epoch_len = size_of_val(&epoch);

        let mut value: usize = 0;
        let value_ptr = &raw mut value;
        let mut value_len = size_of_val(&value);

        // Using the same values for the `old` and `new` parameters is enough
        // to get the statistics updated.
        let rv = unsafe {
            mallctl(
                epoch_c_name.as_ptr(),
                epoch_ptr.cast(),
                &mut epoch_len,
                epoch_ptr.cast(),
                epoch_len,
            )
        };
        if rv != 0 {
            return None;
        }

        let rv = unsafe {
            mallctl(
                value_name.as_ptr(),
                value_ptr.cast(),
                &mut value_len,
                ptr::null_mut(),
                0,
            )
        };
        if rv != 0 {
            return None;
        }

        Some(value)
    }

    /// Get the size of a heap block.
    ///
    /// # Safety
    ///
    /// Passing a non-heap allocated pointer to this function results in undefined behavior.
    pub unsafe extern "C" fn usable_size(ptr: *const c_void) -> usize {
        let size = unsafe { tikv_jemallocator::usable_size(ptr) };
        #[cfg(feature = "allocation-tracking")]
        crate::ALLOC.note_allocation(ptr, size);
        size
    }

    /// Memory allocation APIs compatible with libc
    pub mod libc_compat {
        pub use tikv_jemalloc_sys::{free, malloc, realloc};
    }
}

#[cfg(all(not(windows), not(jemalloc_enabled)))]
mod platform {
    pub use std::alloc::System as Allocator;
    use std::os::raw::c_void;

    /// Get the size of a heap block.
    ///
    /// # Safety
    ///
    /// Passing a non-heap allocated pointer to this function results in undefined behavior.
    pub unsafe extern "C" fn usable_size(ptr: *const c_void) -> usize {
        #[cfg(target_vendor = "apple")]
        unsafe {
            let size = libc::malloc_size(ptr);
            #[cfg(feature = "allocation-tracking")]
            crate::ALLOC.note_allocation(ptr, size);
            size
        }

        #[cfg(not(target_vendor = "apple"))]
        unsafe {
            let size = libc::malloc_usable_size(ptr as *mut _);
            #[cfg(feature = "allocation-tracking")]
            crate::ALLOC.note_allocation(ptr, size);
            size
        }
    }

    pub mod libc_compat {
        pub use libc::{free, malloc, realloc};
    }

    pub fn heap_reports() -> Vec<crate::HeapReport> {
        Vec::new()
    }
}

#[cfg(windows)]
mod platform {
    pub use std::alloc::System as Allocator;
    use std::os::raw::c_void;

    use windows_sys::Win32::Foundation::FALSE;
    use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapSize, HeapValidate};

    /// Get the size of a heap block.
    ///
    /// # Safety
    ///
    /// Passing a non-heap allocated pointer to this function results in undefined behavior.
    pub unsafe extern "C" fn usable_size(mut ptr: *const c_void) -> usize {
        unsafe {
            let heap = GetProcessHeap();

            if HeapValidate(heap, 0, ptr) == FALSE {
                ptr = *(ptr as *const *const c_void).offset(-1)
            }

            let size = HeapSize(heap, 0, ptr) as usize;
            #[cfg(feature = "allocation-tracking")]
            crate::ALLOC.note_allocation(ptr, size);
            size
        }
    }

    pub fn heap_reports() -> Vec<crate::HeapReport> {
        Vec::new()
    }
}
