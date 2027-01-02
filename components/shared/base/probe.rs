/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Job only (issue #2638): what is alive, for a memory report in one process.

use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};

pub static SCRIPT_THREADS: AtomicIsize = AtomicIsize::new(0);
pub static WORKERS: AtomicIsize = AtomicIsize::new(0);
pub static DOCUMENTS: AtomicIsize = AtomicIsize::new(0);
/// Web views and pipelines as the constellation had them when it was last asked.
pub static CONSTELLATION: Mutex<String> = Mutex::new(String::new());

/// Counts one as long as it lives.
pub struct Alive(&'static AtomicIsize);

impl Alive {
    pub fn new(count: &'static AtomicIsize) -> Alive {
        count.fetch_add(1, Ordering::SeqCst);
        Alive(count)
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Lines of the report: the counts, the constellation's pipelines, and every heap of the process.
pub fn lines(pid: u32) -> String {
    let mut text = String::new();
    for (name, count) in [
        ("script-threads", &SCRIPT_THREADS),
        ("workers", &WORKERS),
        ("documents", &DOCUMENTS),
    ] {
        text += &format!(
            "{pid}\t{}\tprobe-count/{name}\n",
            count.load(Ordering::SeqCst)
        );
    }
    if let Ok(constellation) = CONSTELLATION.lock() {
        text += &constellation;
    }
    text += &heaps(pid);
    text
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn heaps(pid: u32) -> String {
    #[repr(C)]
    struct Summary {
        cb: u32,
        allocated: usize,
        committed: usize,
        reserved: usize,
        max_reserve: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessHeap() -> isize;
        fn GetProcessHeaps(count: u32, heaps: *mut isize) -> u32;
        fn HeapSummary(heap: isize, flags: u32, summary: *mut Summary) -> i32;
    }
    let mut handles = [0isize; 512];
    // SAFETY: the array has the length that is passed.
    let count = unsafe { GetProcessHeaps(512, handles.as_mut_ptr()) } as usize;
    // SAFETY: no argument.
    let process_heap = unsafe { GetProcessHeap() };
    let mut text = format!("{pid}\t{count}\tprobe-count/heaps\n");
    for &heap in handles.iter().take(count) {
        let mut summary = Summary {
            cb: size_of::<Summary>() as u32,
            allocated: 0,
            committed: 0,
            reserved: 0,
            max_reserve: 0,
        };
        // SAFETY: a heap of this process, and a summary whose size is set.
        let result = unsafe { HeapSummary(heap, 0, &mut summary) };
        let which = if heap == process_heap {
            "process"
        } else {
            "other"
        };
        if result == 0 {
            text += &format!("{pid}\t0\tprobe-heap/{which}/failed\n");
            continue;
        }
        text += &format!(
            "{pid}\t{}\tprobe-heap/{which}/allocated\n",
            summary.allocated
        );
        text += &format!(
            "{pid}\t{}\tprobe-heap/{which}/committed\n",
            summary.committed
        );
    }
    text
}

#[cfg(not(windows))]
fn heaps(_pid: u32) -> String {
    String::new()
}
