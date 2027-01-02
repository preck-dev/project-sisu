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

/// One line on standard error, with the wall time in milliseconds and the thread.
pub fn log(line: &str) {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis());
    eprintln!("PROBE {ms} {:?} {line}", std::thread::current().id());
}

/// Private bytes of the process.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn private_bytes() -> usize {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        peak_paged_pool: usize,
        paged_pool: usize,
        peak_non_paged_pool: usize,
        non_paged_pool: usize,
        pagefile: usize,
        peak_pagefile: usize,
        private: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut counters = Counters::default();
    let size = size_of::<Counters>() as u32;
    // SAFETY: the structure has the size that is passed.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    counters.private
}

#[cfg(not(windows))]
pub fn private_bytes() -> usize {
    0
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
    // Job only: when `PRECK_PROBE_DIR\compact` is there, give each heap's free memory back first.
    if std::env::var_os("PRECK_PROBE_DIR")
        .is_some_and(|dir| std::path::Path::new(&dir).join("compact").exists())
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn HeapCompact(heap: isize, flags: u32) -> usize;
        }
        for &heap in handles.iter().take(count) {
            // SAFETY: a heap of this process.
            unsafe { HeapCompact(heap, 0) };
        }
    }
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
