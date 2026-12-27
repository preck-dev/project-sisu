// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a page may make WebAssembly take (`docs/design/boa-swap/milestone-8.md`, section 7).
//! The numbers are fixed until a content process has a memory budget of its own.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use wasmtime::ResourceLimiter;

/// Bytes of one module. What compiling it may take is bounded by the compiler's process.
pub const MODULE_BYTES: usize = 16 * 1024 * 1024;

/// Bytes of all linear memories of a realm, and of the process.
const REALM_MEMORY: usize = 2 << 30;
const PROCESS_MEMORY: usize = 4 << 30;
/// Bytes of the compiled code of all modules of the process. One module's is bounded by
/// `preck_wasm_compiler::ARTIFACT_BYTES`.
const PROCESS_CODE: usize = 1 << 30;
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

/// The share of [`PROCESS_CODE`] of one module's compiled code, given back when this goes: with
/// the module and every store that has an instance of it.
pub(super) struct Code(usize);

impl Code {
    pub(super) fn take(bytes: usize) -> Option<Code> {
        // Lazily: a `Code` that was never taken would give its bytes back when dropped.
        take(&CODE_IN_USE, bytes, PROCESS_CODE).then(|| Code(bytes))
    }
}

impl Drop for Code {
    fn drop(&mut self) {
        CODE_IN_USE.fetch_sub(self.0, Ordering::Relaxed);
    }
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
            take(&MEMORIES_IN_USE, memories, PROCESS_MEMORIES);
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
            take(&MEMORY_IN_USE, more, PROCESS_MEMORY);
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_code_has_a_limit_until_the_last_store_lets_it_go() {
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
}
