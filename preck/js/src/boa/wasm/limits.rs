// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a page may make WebAssembly take (`docs/design/boa-swap/milestone-8.md`, section 7).
//! The numbers are fixed until a content process has a memory budget of its own.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

use preck_wasm_compiler::ARTIFACT_BYTES;
use wasmtime::ResourceLimiter;

/// Bytes of one module. What compiling it may take is bounded by the compiler's process.
pub const MODULE_BYTES: usize = 16 * 1024 * 1024;

/// Bytes of all linear memories of a realm, and of the process.
const REALM_MEMORY: usize = 2 << 30;
const PROCESS_MEMORY: usize = 4 << 30;
/// Bytes of the compiled code of all modules of the process. One module's is bounded by
/// `preck_wasm_compiler::ARTIFACT_BYTES`.
pub(super) const PROCESS_CODE: usize = 1 << 30;
/// Memories of a realm, and of the process. Each reserves 4 GiB of address space.
const REALM_MEMORIES: usize = 100;
const PROCESS_MEMORIES: usize = 1_000;
const TABLES: usize = 100;
const TABLE_ELEMENTS: usize = 10_000_000;
const INSTANCES: usize = 1_000;
/// Globals that are not a module's own: each stays in the store.
const GLOBALS: usize = 100_000;

static MEMORY_IN_USE: AtomicUsize = AtomicUsize::new(0);
static MEMORIES_IN_USE: AtomicUsize = AtomicUsize::new(0);
static CODE_IN_USE: AtomicUsize = AtomicUsize::new(0);
/// Bytes of compiled code that is loaded, found no room in [`PROCESS_CODE`] and waits for a
/// script's thread to collect: what the modules of each thread have.
static CODE_WAITING: LazyLock<Mutex<HashMap<ThreadId, usize>>> = LazyLock::new(Mutex::default);
/// The most of it for one thread, which is what one module's code may have, and for all.
const THREAD_WAITING: usize = ARTIFACT_BYTES;
const PROCESS_WAITING: usize = 4 * THREAD_WAITING;

/// What the process may hold and the collector gives back.
#[derive(Clone, Copy)]
enum Share {
    Bytes,
    Memories,
    Code,
}

impl Share {
    /// The count of the process, and its limit.
    fn of_process(self) -> (&'static AtomicUsize, usize) {
        match self {
            Share::Bytes => (&MEMORY_IN_USE, PROCESS_MEMORY),
            Share::Memories => (&MEMORIES_IN_USE, PROCESS_MEMORIES),
            Share::Code => (&CODE_IN_USE, PROCESS_CODE),
        }
    }
}

thread_local! {
    /// For each [`Share`]: how often this thread found no room in it since the count began, and
    /// what it asked for the last time.
    static FULL: [Cell<(u32, usize)>; 3] = const { [const { Cell::new((0, 0)) }; 3] };
    /// The collections that this thread has made because of it.
    static COLLECTIONS: Cell<usize> = const { Cell::new(0) };
}

/// Takes `more` of `share` from what the process may hold. What removed frames and pages that
/// were left have of it comes back only when the collector takes their realms, so if there is
/// no room the thread's heap is collected and it is tried once more.
///
/// A page can ask in a loop. So only the 1st, 2nd, 4th, 8th, ... time that there is no room for
/// a kind of share collects, and the count begins anew only when a realm gives back some of that
/// kind and what was asked then fits ([`given_back`]). A page can make and drop realms that
/// hold something else, or less than it asks for: those do not begin the count anew.
///
/// The collection may run inside a call from Wasm (`memory.grow`), as one can at any allocation
/// of a script that Wasm has called: the state of the realm whose store runs is rooted by its
/// entry, and what a collection frees are other stores.
fn take_or_collect(share: Share, more: usize) -> bool {
    let (used, limit) = share.of_process();
    if take(used, more, limit) {
        return true;
    }
    let times = FULL.with(|full| {
        let times = full[share as usize].get().0.saturating_add(1);
        full[share as usize].set((times, more));
        times
    });
    if !times.is_power_of_two() {
        return false;
    }
    COLLECTIONS.set(COLLECTIONS.get() + 1);
    boa_gc::force_collect();
    take(used, more, limit)
}

/// Some of `share` has come back on this thread: if what was last refused now fits, the count of
/// refusals begins anew.
fn given_back(share: Share) {
    let (used, limit) = share.of_process();
    FULL.with(|full| {
        let asked = full[share as usize].get().1;
        if used.load(Ordering::Relaxed).saturating_add(asked) <= limit {
            full[share as usize].set((0, 0));
        }
    });
}

/// The collections that the limits of the process have made on this thread. For tests.
#[must_use]
pub fn collections_for_limits() -> usize {
    COLLECTIONS.get()
}

/// The share of [`PROCESS_CODE`] of one module's compiled code, given back when this goes: with
/// the module and every store that has an instance of it.
pub(super) struct Code(usize);

impl Code {
    pub(super) fn take(bytes: usize) -> Option<Code> {
        // Lazily: a `Code` that was never taken would give its bytes back when dropped.
        take(&CODE_IN_USE, bytes, PROCESS_CODE).then(|| Code(bytes))
    }

    /// [`take`](Self::take), and once more after a collection ([`take_or_collect`]). Only for
    /// the script's thread: a compile thread has no heap that holds anything.
    pub(super) fn take_or_collect(bytes: usize) -> Option<Code> {
        take_or_collect(Share::Code, bytes).then(|| Code(bytes))
    }
}

impl Drop for Code {
    fn drop(&mut self) {
        CODE_IN_USE.fetch_sub(self.0, Ordering::Relaxed);
        given_back(Share::Code);
    }
}

/// The room of one compiled module that waits for a collection, out of what the thread that
/// asked for it may have. A thread that is busy and does not come to its modules so keeps
/// no more than its own room from the others. All together stay bounded, as what is loaded and
/// not counted must.
pub(super) struct CodeWaiting(ThreadId, usize);

impl CodeWaiting {
    pub(super) fn take(asker: ThreadId, bytes: usize) -> Option<CodeWaiting> {
        let mut waiting = code_waiting();
        let all: usize = waiting.values().sum();
        let own = waiting.get(&asker).copied().unwrap_or(0);
        if own + bytes > THREAD_WAITING || all + bytes > PROCESS_WAITING {
            return None;
        }
        waiting.insert(asker, own + bytes);
        Some(CodeWaiting(asker, bytes))
    }
}

impl Drop for CodeWaiting {
    fn drop(&mut self) {
        let mut waiting = code_waiting();
        if let Some(bytes) = waiting.get_mut(&self.0) {
            *bytes -= self.1;
            if *bytes == 0 {
                waiting.remove(&self.0);
            }
        }
    }
}

fn code_waiting() -> MutexGuard<'static, HashMap<ThreadId, usize>> {
    CODE_WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the store of one realm has taken. Wasmtime does not say when a memory or a store is
/// freed, so the share of the process is given back when this goes, with the store.
#[derive(Default)]
pub(super) struct Limits {
    taken: Taken,
    /// The bytes of the growth that was allowed last and may still fail.
    growing: usize,
    /// The code of the modules that have an instance in the store, each once.
    code: Vec<Arc<Code>>,
}

/// The counts of a realm.
#[derive(Clone, Copy, Default)]
pub(super) struct Taken {
    instances: usize,
    memory: usize,
    memories: usize,
    tables: usize,
    table_elements: usize,
    globals: usize,
}

/// The bytes and the memories that the stores of the process have taken. For tests.
#[must_use]
pub fn in_use() -> (usize, usize) {
    (
        MEMORY_IN_USE.load(Ordering::Relaxed),
        MEMORIES_IN_USE.load(Ordering::Relaxed),
    )
}

/// The limits that [`met`] has written.
static WRITTEN: Mutex<Vec<&str>> = Mutex::new(Vec::new());

/// Writes to the log that a page met one of the limits, so that a run over real sites finds
/// every one, also where the page catches the `RangeError` or only sees -1 from `memory.grow`
/// (issue #2120). `what` names the limit, never anything of the page.
///
/// An error, because a content process of a release build logs nothing below that. Each limit
/// is written once per process: a page can meet one in a loop, and every line is also a
/// message to the constellation.
pub(super) fn met(what: &'static str) {
    let mut written = WRITTEN.lock().unwrap_or_else(PoisonError::into_inner);
    if !written.contains(&what) {
        written.push(what);
        log::error!("WebAssembly limit: {what}");
    }
}

/// Adds `more` to `used` if the sum stays within `limit`.
#[expect(
    clippy::incompatible_msrv,
    reason = "`fetch_update` is deprecated on the pinned toolchain"
)]
fn take(used: &AtomicUsize, more: usize, limit: usize) -> bool {
    used.try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
        used.checked_add(more).filter(|sum| *sum <= limit)
    })
    .is_ok()
}

impl Limits {
    /// Takes an instance, and the memories and tables that its module defines, before it is
    /// instantiated: `false`, and nothing is taken, if there are too many of one of them.
    pub(super) fn take_instance(&mut self, memories: usize, tables: usize) -> bool {
        let fits = self.taken.instances < INSTANCES && self.take_objects(memories, tables, 0);
        if fits {
            self.taken.instances += 1;
        } else if self.taken.instances >= INSTANCES {
            met("instances of a realm");
        }
        fits
    }

    /// Takes memories, tables and globals before they are made: `false`, and nothing is taken,
    /// if there are too many of one of them.
    pub(super) fn take_objects(&mut self, memories: usize, tables: usize, globals: usize) -> bool {
        // The process's count comes last: it is the one that would have to be given back.
        let fits = self.taken.tables.saturating_add(tables) <= TABLES &&
            self.taken.globals.saturating_add(globals) <= GLOBALS &&
            self.taken.memories.saturating_add(memories) <= REALM_MEMORIES &&
            take_or_collect(Share::Memories, memories);
        if fits {
            self.taken.tables += tables;
            self.taken.globals += globals;
            self.taken.memories += memories;
        } else {
            met("memories, tables or globals");
        }
        fits
    }

    /// Counts `code` as held for as long as the store is.
    pub(super) fn keep(&mut self, code: &Arc<Code>) {
        if !self.code.iter().any(|held| Arc::ptr_eq(held, code)) {
            self.code.push(code.clone());
        }
    }

    /// What is taken now, to go back to if an instantiation is refused.
    pub(super) fn taken(&self) -> Taken {
        self.taken
    }

    /// Gives back what was taken since `before`: for an instantiation that Wasmtime refused, of
    /// which nothing stays.
    pub(super) fn give_back(&mut self, before: Taken) {
        MEMORY_IN_USE.fetch_sub(self.taken.memory - before.memory, Ordering::Relaxed);
        MEMORIES_IN_USE.fetch_sub(self.taken.memories - before.memories, Ordering::Relaxed);
        self.taken = before;
        self.growing = 0;
    }
}

impl ResourceLimiter for Limits {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let more = desired.saturating_sub(current);
        // Over the maximum that the module or script named is no limit of ours.
        if maximum.is_some_and(|maximum| desired > maximum) {
            return Ok(false);
        }
        let fits = self.taken.memory.saturating_add(more) <= REALM_MEMORY &&
            take_or_collect(Share::Bytes, more);
        if fits {
            self.taken.memory += more;
            self.growing = more;
        } else {
            met("bytes of memory");
        }
        Ok(fits)
    }

    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        let growing = std::mem::take(&mut self.growing);
        // Wasmtime also says this of a growth over the limits of the memory's type, which it
        // never asked `memory_growing` about: nothing was taken for it.
        if !error.to_string().contains("memory type's limits") {
            MEMORY_IN_USE.fetch_sub(growing, Ordering::Relaxed);
            self.taken.memory -= growing;
        }
        Ok(())
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let more = desired.saturating_sub(current);
        if maximum.is_some_and(|maximum| desired > maximum) {
            return Ok(false);
        }
        let fits = self.taken.table_elements.saturating_add(more) <= TABLE_ELEMENTS;
        if fits {
            self.taken.table_elements += more;
        } else {
            met("elements of tables");
        }
        Ok(fits)
    }

    // Wasmtime counts the instance, memories and tables of an instantiation that it then
    // refuses, and never takes them back: its limits are out of reach, and `take_instance` holds
    // the realm to its own.
    fn instances(&self) -> usize {
        usize::MAX
    }

    fn tables(&self) -> usize {
        usize::MAX
    }

    fn memories(&self) -> usize {
        usize::MAX
    }
}

impl Drop for Limits {
    fn drop(&mut self) {
        MEMORY_IN_USE.fetch_sub(self.taken.memory, Ordering::Relaxed);
        MEMORIES_IN_USE.fetch_sub(self.taken.memories, Ordering::Relaxed);
        // The code says so itself, when the last that holds it goes.
        if self.taken.memory > 0 {
            given_back(Share::Bytes);
        }
        if self.taken.memories > 0 {
            given_back(Share::Memories);
        }
    }
}

/// Tests that take all the code of the process run one at a time.
#[cfg(test)]
pub(super) static ALL_CODE: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_code_has_a_limit_until_the_last_store_lets_it_go() {
        let _all = ALL_CODE.lock().unwrap_or_else(PoisonError::into_inner);
        let code = Arc::new(Code::take(PROCESS_CODE).expect("all of it"));
        assert!(Code::take(1).is_none());
        let mut store = Limits::default();
        store.keep(&code);
        store.keep(&code);
        assert_eq!(store.code.len(), 1);
        drop(code);
        assert!(Code::take(1).is_none(), "the store has an instance");
        drop(store);
        assert!(Code::take(1).is_some());
    }

    /// The counts of the process are shared, so these look at one realm's.
    #[test]
    fn a_growth_that_failed_gives_its_bytes_back() {
        let mut limits = Limits::default();
        assert!(limits.memory_growing(0, 1 << 20, None).unwrap());
        assert!(limits.memory_growing(1 << 20, 3 << 20, None).unwrap());
        // The reservation failed.
        limits
            .memory_grow_failed(wasmtime::format_err!("mmap failed"))
            .unwrap();
        assert_eq!(limits.taken.memory, 1 << 20);
        // And a second report of nothing gives nothing more back.
        limits
            .memory_grow_failed(wasmtime::format_err!("mmap failed"))
            .unwrap();
        assert_eq!(limits.taken.memory, 1 << 20);
    }

    #[test]
    fn a_growth_over_the_type_gives_nothing_back() {
        let mut limits = Limits::default();
        assert!(limits.memory_growing(0, 1 << 20, None).unwrap());
        // Wasmtime's words, for a growth that `memory_growing` was not asked about.
        limits
            .memory_grow_failed(wasmtime::format_err!(
                "memory growth exceeds memory type's limits"
            ))
            .unwrap();
        assert_eq!(limits.taken.memory, 1 << 20);
    }

    #[test]
    fn what_a_refused_instantiation_took_is_given_back() {
        let mut limits = Limits::default();
        assert!(limits.take_instance(1, 1));
        let before = limits.taken();
        assert!(limits.take_instance(2, 3));
        assert!(limits.memory_growing(0, 1 << 20, None).unwrap());
        limits.give_back(before);
        assert_eq!((limits.taken.memories, limits.taken.memory), (1, 0));
        assert_eq!((limits.taken.instances, limits.taken.tables), (1, 1));
    }

    #[test]
    fn code_that_comes_back_begins_the_count_anew_once_what_was_asked_fits() {
        let _all = ALL_CODE.lock().unwrap_or_else(PoisonError::into_inner);
        let large = Code::take(PROCESS_CODE - 1000).expect("there is room");
        let small = Code::take(1000).expect("the rest");
        let collections = collections_for_limits();
        // At the 1st, 2nd and 4th.
        for _ in 0..5 {
            assert!(Code::take_or_collect(2000).is_none());
        }
        assert_eq!(collections_for_limits(), collections + 3);
        // Not enough for what was asked.
        drop(small);
        assert!(Code::take_or_collect(2000).is_none());
        assert_eq!(collections_for_limits(), collections + 3);
        // A memory that comes back is another kind.
        let mut store = Limits::default();
        assert!(store.take_objects(1, 0, 0));
        drop(store);
        assert!(Code::take_or_collect(2000).is_none());
        assert_eq!(collections_for_limits(), collections + 3);
        drop(large);
        let _again = Code::take(PROCESS_CODE).expect("all of it");
        assert!(Code::take_or_collect(2000).is_none());
        assert_eq!(collections_for_limits(), collections + 4);
    }

    #[test]
    fn a_thread_that_holds_all_its_room_for_code_leaves_the_others_theirs() {
        let _all = ALL_CODE.lock().unwrap_or_else(PoisonError::into_inner);
        let thread = || {
            std::thread::spawn(|| std::thread::current().id())
                .join()
                .unwrap()
        };
        let busy = thread();
        let held = CodeWaiting::take(busy, THREAD_WAITING).expect("its room");
        assert!(CodeWaiting::take(busy, 1).is_none());
        // Three more threads have theirs, and then the process has none left.
        let others: Vec<_> = (0..3)
            .map(|_| CodeWaiting::take(thread(), THREAD_WAITING).expect("its own room"))
            .collect();
        assert!(CodeWaiting::take(thread(), 1).is_none());
        drop(held);
        assert!(CodeWaiting::take(busy, THREAD_WAITING).is_some());
        drop(others);
        assert!(code_waiting().is_empty());
    }
}
