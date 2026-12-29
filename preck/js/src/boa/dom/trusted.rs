// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Trusted<T>`: a reference to a DOM object that may cross threads and keeps its object alive
//! (issue 13 of `docs/design/boa-swap/milestone-2.md`). Servo's counterpart is
//! `components/script_bindings/refcounted.rs`, and the design is the same.
//!
//! # The design, as it was and as it is
//!
//! A `Trusted<T>` holds an atomically counted pointer, and a table on the thread that owns the
//! object, keyed on the object's address, holds one counted handle to the object for as long as
//! any `Trusted` to it is alive. The `Arc` count decides. On SpiderMonkey the table's values are
//! weak counts and the collector walks the table, as a root, in a callback that runs before each
//! collection; entries whose count is zero are pruned there. **Boa has no such callback**
//! (milestone 2, section 3, item 6), so the table is not walked by the collector here:
//!
//! - The table holds **strong handles** (a [`DomRoot`] each). The table lives in a thread-local,
//!   outside the collector's heap, so each handle is a root, and the object survives every
//!   collection for as long as its entry is in the table.
//! - When the count of an entry reaches zero, on any thread, the last `Trusted` to go tells the
//!   owning thread: it puts the entry's key on the owner's list of dead entries and sets a flag
//!   (an atomic that the owner reads without a lock).
//! - The owning thread **sweeps**: it reads the flag, takes the list and, for each key, drops
//!   the handle if the count is still zero. A sweep runs at each [`Trusted::new`], and at each
//!   turn of the event loop through [`sweep_trusted`], which the script thread calls. An object
//!   whose last `Trusted` was dropped is therefore freed by the first collection that follows
//!   the next sweep.
//! - A handle is **never dropped on another thread**: it is not `Send`, it lives in the table,
//!   and only the table's thread removes entries from it. A `Trusted` on the other thread holds
//!   only the counted pointer, which holds the address and a way to tell the owner.
//!
//! # Races, and why they are harmless
//!
//! - *The count reaches zero, and the owner makes a `Trusted` to the same object before it has
//!   swept.* [`Trusted::new`] finds the entry, sees that its count cannot be raised, and makes a
//!   new counted pointer in the same entry, with the handle it already has. The dead key that
//!   arrives afterwards finds a count above zero, and nothing is dropped.
//! - *The count reaches zero after the sweep has read it.* The key is put on the list after the
//!   count is zero, so a sweep that did not see it sees the key at the next one.
//! - *A key arrives for an entry that has been removed.* Nothing is found, and nothing happens.
//!
//! # The end of a thread
//!
//! The thread-local that holds the table does not drop its handles when the thread ends: that
//! would give the handles back at a point among the thread's other destructors that is not
//! promised, possibly after the heap has been freed (the crash that the plan describes in 4.1).
//! The table's entries are left to the heap's own teardown instead. The orderly way is
//! [`destruct_trusted`], which a thread calls before it ends; [`shut_down_thread`] (issue 14) does
//! it as one step of the thread's shutdown. It empties the table, and a `Trusted` that was
//! made before it refuses to [`root`](Trusted::root) afterwards, because its object is no longer
//! kept.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use boa_gc::{Finalize, Trace, empty_trace};

use super::handle::DomRoot;
use super::inherit::DomStruct;

/// What other threads know of the thread that owns a table: a number that names it, and the
/// way to tell it that an entry's count is zero.
struct Owner {
    /// Names the thread. Not an address, because the thread-local of a thread that has ended
    /// may be at the same address as that of one that starts later.
    id: u64,
    /// Starts at 0, and goes up by one in [`destruct_trusted`]. A `Trusted` made in an earlier
    /// epoch has lost its entry.
    epoch: AtomicU64,
    /// Set after a key was put on `dead`, cleared by the sweep that takes the list.
    dirty: AtomicBool,
    /// The keys of the entries whose count has reached zero, since the last sweep.
    dead: Mutex<Vec<usize>>,
}

impl Owner {
    fn tell_dead(&self, key: usize) {
        // A poisoned list is still a list: it only holds numbers.
        self.dead
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(key);
        // After the push, so that a sweep that reads the flag finds the key.
        self.dirty.store(true, Ordering::Release);
    }
}

/// The counted part of a `Trusted<T>`: the address of the object, void so that `Trusted<T>` may
/// be sent whatever `T` is. When the last `Arc` to it goes, on any thread, the owner is told.
struct TrustedReference {
    address: Address,
    owner: Arc<Owner>,
    /// The owner's epoch when this was made.
    epoch: u64,
}

impl Drop for TrustedReference {
    fn drop(&mut self) {
        self.owner.tell_dead(self.address.key());
    }
}

/// The address of a DOM object, void. It is only read as a pointer by [`Trusted::root`], on the
/// thread that owns the object, and is only a number everywhere else.
#[derive(Clone, Copy)]
struct Address(*const ());

// SAFETY: see above: nothing but `Trusted::root` dereferences it, and that checks the thread.
unsafe impl Send for Address {}
// SAFETY: as above.
unsafe impl Sync for Address {}

impl Address {
    fn key(self) -> usize {
        self.0.addr()
    }
}

/// An entry of the table: the weak side of the counted pointer, and the handle that keeps the
/// object alive while the count is above zero.
struct Live {
    count: Weak<TrustedReference>,
    // The handle is `DomRoot<T>` for the `T` of the first `Trusted` made to the object. Any
    // other type of a `Trusted` to the same object (its parent, say) shares the entry, and a
    // handle is given back the same way whatever type it is read as. It is held to be dropped,
    // and only on this thread.
    _handle: Box<dyn Any>,
}

/// The table of one thread.
struct LiveReferences {
    owner: Arc<Owner>,
    table: RefCell<HashMap<usize, Live>>,
}

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

impl LiveReferences {
    fn new() -> LiveReferences {
        LiveReferences {
            owner: Arc::new(Owner {
                id: NEXT_OWNER.fetch_add(1, Ordering::Relaxed),
                epoch: AtomicU64::new(0),
                dirty: AtomicBool::new(false),
                dead: Mutex::new(Vec::new()),
            }),
            table: RefCell::new(HashMap::new()),
        }
    }

    /// Drops the handle of each entry whose count is zero and that the owner was told of. The
    /// handles are dropped after the table is let go of, so that nothing that a drop does can
    /// find it borrowed.
    fn sweep(&self) -> usize {
        if !self.owner.dirty.swap(false, Ordering::Acquire) {
            return 0;
        }
        let keys = std::mem::take(
            &mut *self
                .owner
                .dead
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        let mut removed = Vec::new();
        {
            let mut table = self.table.borrow_mut();
            for key in keys {
                // Not `upgrade`: a pointer made here and dropped again could be the last, and
                // would tell the owner a second time.
                if table
                    .get(&key)
                    .is_some_and(|live| live.count.strong_count() == 0)
                {
                    removed.extend(table.remove(&key));
                }
            }
        }
        let count = removed.len();
        drop(removed);
        count
    }

    fn addref<T: DomStruct>(&self, object: &T) -> Arc<TrustedReference> {
        self.sweep();
        let address = Address(std::ptr::from_ref(object).cast());
        let epoch = self.owner.epoch.load(Ordering::Acquire);
        let new_reference = || {
            Arc::new(TrustedReference {
                address,
                owner: Arc::clone(&self.owner),
                epoch,
            })
        };
        let mut table = self.table.borrow_mut();
        match table.entry(address.key()) {
            Entry::Occupied(mut entry) => match entry.get().count.upgrade() {
                Some(reference) => reference,
                None => {
                    // Its count reached zero and the sweep has not come yet. The handle is
                    // still there, and is the one that keeps the object.
                    let reference = new_reference();
                    entry.get_mut().count = Arc::downgrade(&reference);
                    reference
                },
            },
            Entry::Vacant(entry) => {
                let reference = new_reference();
                entry.insert(Live {
                    count: Arc::downgrade(&reference),
                    _handle: Box::new(DomRoot::from_ref(object)),
                });
                reference
            },
        }
    }
}

thread_local! {
    // Not dropped when the thread ends, see the end of the documentation of the module.
    static LIVE_REFERENCES: ManuallyDrop<LiveReferences> = ManuallyDrop::new(LiveReferences::new());
}

/// A safe wrapper around a pointer to a DOM object that can be sent to other threads for use in
/// asynchronous operations. The object lives at least as long as the last outstanding
/// `Trusted<T>` to it, wherever that is.
///
/// Make it with [`Trusted::new`] on the thread that owns the object, send it, and call
/// [`root`](Trusted::root) on the same thread to get a usable handle. Dropping it, or the last
/// of its clones, is allowed on any thread; the object is given back by the owner's next sweep
/// ([`sweep_trusted`]).
pub struct Trusted<T: DomStruct> {
    /// The address of the object, counted. Void, so that `Trusted<T>` may be sent whatever
    /// `T` is.
    refcount: Arc<TrustedReference>,
    // A `*const T` so that it is neither `Send` nor `Sync` by itself; the first is promised
    // below, and the second is not.
    phantom: PhantomData<*const T>,
}

impl<T: DomStruct> fmt::Debug for Trusted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("...")
    }
}

// SAFETY: a `Trusted<T>` holds an address and a counted pointer, which is atomic. It never
// dereferences the address on its own: `root` does, on the thread that owns the object, and
// checks that it is on that thread. Dropping it on another thread only tells the owner. This is
// the promise that Servo's `Trusted` makes, whatever `T` is.
unsafe impl<T: DomStruct> Send for Trusted<T> {}

impl<T: DomStruct> Trusted<T> {
    /// Makes a `Trusted<T>` from an object of the calling thread. The object is kept alive for
    /// as long as this or one of its clones is. It also sweeps the table of this thread.
    ///
    /// Servo's `Trusted::new`.
    pub fn new(object: &T) -> Trusted<T> {
        let refcount = LIVE_REFERENCES.with(|live| live.addref(object));
        Trusted {
            refcount,
            phantom: PhantomData,
        }
    }

    /// A usable handle to the object.
    ///
    /// # Panics
    /// On a thread other than the one that made the first `Trusted` to the object (the thread
    /// that owns it), or after [`destruct_trusted`] has emptied that thread's table.
    pub fn root(&self) -> DomRoot<T> {
        let owner = &self.refcount.owner;
        assert!(
            LIVE_REFERENCES.with(|live| live.owner.id == owner.id),
            "js::dom::Trusted::root: this is not the thread that owns the object"
        );
        assert!(
            owner.epoch.load(Ordering::Acquire) == self.refcount.epoch,
            "js::dom::Trusted::root: the table of this thread was emptied since this was made"
        );
        // SAFETY: the address is of a `T`, from `Trusted::new`, in an allocation that the table
        // of this thread holds a handle to: the entry stays while a counted pointer to it is
        // alive (a sweep drops it only when the count is zero), and this one is, and the table
        // has not been emptied (the check above). The object is on this thread, as the first
        // check says, so no other thread frees it.
        DomRoot::from_ref(unsafe { &*self.refcount.address.0.cast::<T>() })
    }
}

impl<T: DomStruct> Clone for Trusted<T> {
    fn clone(&self) -> Trusted<T> {
        Trusted {
            refcount: Arc::clone(&self.refcount),
            phantom: PhantomData,
        }
    }
}

impl<T: DomStruct> Finalize for Trusted<T> {
    boa_gc::empty_finalize!();
}

// SAFETY: a `Trusted` holds no handle of the collector: its handle is in the table, which is
// outside the heap and is not reported by anything. Reporting nothing is what Servo's does too.
unsafe impl<T: DomStruct> Trace for Trusted<T> {
    empty_trace!();
}

/// The sweep of the calling thread's table: drops the handle of each entry whose last `Trusted`
/// has been dropped, wherever it was dropped, and returns how many. The script thread calls it
/// at each turn of its event loop; [`Trusted::new`] calls it as well.
///
/// It is cheap when there is nothing to do: one atomic read.
pub fn sweep_trusted() -> usize {
    LIVE_REFERENCES.with(|live| live.sweep())
}

/// The number of entries in the calling thread's table: objects that a `Trusted` keeps alive,
/// or that one did until its last was dropped and the next sweep has not come. For tests and
/// for the count at the end of a thread (issue 14).
#[must_use]
pub fn trusted_entries() -> usize {
    LIVE_REFERENCES.with(|live| live.table.borrow().len())
}

/// Empties the calling thread's table, and with it the handles that keep objects alive for the
/// `Trusted` that exist. Called once, before the thread ends. A `Trusted` made before it can no
/// longer be [rooted](Trusted::root), and panics if it is.
///
/// Servo's `LiveDOMReferences::destruct`.
pub fn destruct_trusted() {
    LIVE_REFERENCES.with(|live| {
        live.owner.epoch.fetch_add(1, Ordering::AcqRel);
        let table = std::mem::take(&mut *live.table.borrow_mut());
        drop(table);
        // The keys of the entries that are gone: nothing is left to sweep.
        live.owner
            .dead
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    });
}
