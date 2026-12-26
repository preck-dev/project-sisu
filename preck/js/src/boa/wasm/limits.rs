// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a page may make WebAssembly take (`docs/design/boa-swap/milestone-8.md`, section 7).
//! The numbers are fixed until a content process has a memory budget of its own.

use std::sync::atomic::{AtomicUsize, Ordering};

use wasmtime::ResourceLimiter;

/// Bytes of one module. Compiling runs on the script's thread and nothing can interrupt it.
pub const MODULE_BYTES: usize = 16 * 1024 * 1024;

/// Bytes of all linear memories of a realm, and of the process.
const REALM_MEMORY: usize = 2 << 30;
const PROCESS_MEMORY: usize = 4 << 30;
/// Memories of a realm, and of the process. Each reserves 4 GiB of address space.
const REALM_MEMORIES: usize = 100;
const PROCESS_MEMORIES: usize = 1_000;
const TABLES: usize = 100;
/// Bytes of the heap of references of a store, which is a realm's. Each reference that Wasm
/// holds to a value of script takes some of it, and it counts as bytes of memory too.
pub(super) const REFERENCE_HEAP: u64 = 16 << 20;
const TABLE_ELEMENTS: usize = 10_000_000;
const INSTANCES: usize = 1_000;
/// Globals that are not a module's own: each stays in the store.
const GLOBALS: usize = 100_000;

static MEMORY_IN_USE: AtomicUsize = AtomicUsize::new(0);
static MEMORIES_IN_USE: AtomicUsize = AtomicUsize::new(0);

/// What the store of one realm has taken. Wasmtime does not say when a memory or a store is
/// freed, so the share of the process is given back when this goes, with the store.
#[derive(Default)]
pub(super) struct Limits {
    taken: Taken,
    /// The bytes of the growth that was allowed last and may still fail.
    growing: usize,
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
        }
        fits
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
        let fits = maximum.is_none_or(|maximum| desired <= maximum) &&
            self.taken.memory.saturating_add(more) <= REALM_MEMORY &&
            take(&MEMORY_IN_USE, more, PROCESS_MEMORY);
        if fits {
            self.taken.memory += more;
            self.growing = more;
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
        let fits = maximum.is_none_or(|maximum| desired <= maximum) &&
            self.taken.table_elements.saturating_add(more) <= TABLE_ELEMENTS;
        if fits {
            self.taken.table_elements += more;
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
