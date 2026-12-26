// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Names of `mozjs` for issue 3 of `docs/design/boa-swap/milestone-4.md` (tracing and the DOM traits):
//! `Rootable` and `Traceable` at `js::rust`, and `Initialize` at `js::gc`. Each submodule is re-exported, with a
//! glob, by the module of `js` of the same name (decision D4), so a name added here is found at the path that
//! `mozjs` gives it.
//!
//! # `Traceable` for `Rc<T>` and the other types of `std`
//!
//! `mozjs` has `Traceable for Rc<T>` (and for `RefCell<T>`, `Duration`, `Instant` and other types of `std`), and
//! `script` relies on it: in `RootedTraceableBox<Rc<..>>` and in the fields of structs that derive
//! `JSTraceable`. On Boa the trait is `boa_gc::Trace`, and neither the trait nor `Rc` is this crate's, so Rust's
//! orphan rule does not let the stand-in write the impl. They are in `boa_gc` itself, in the topic `gc-std-types`
//! of the fork (`core/gc/src/std_types.rs`): `Rc<T>`, `Arc<T>`, `RefCell<T>`, `Duration`, `Range<u64>`,
//! `JoinHandle<()>`, `Cell<T>` without `T: Default`, and, behind the feature `crossbeam-channel` of `boa_gc` (turned
//! on in the root `Cargo.toml`), crossbeam's `Sender<T>`. The rule for a shared owner, from the milestone-2 check
//! (section 3, item 5): a handle must be reached by one traced path only, so an `Rc<T>` or an `Arc<T>` reports its
//! contents when it is the only owner (`strong_count` is 1) and nothing when it is shared. A shared owner's handles
//! then count as held from outside and stay alive; `script_tracing.rs` tests it, with `gc-stress`.
//!
//! What this module adds on top of the fork is `Rootable for VecDeque<T>`, a trait of the stand-in.

use std::collections::VecDeque;

/// A `VecDeque` of traceable values can sit in a rooting slot, as a `Vec` can (`ReadRequest`s and
/// `ReadIntoRequest`s of the streams are held in one).
impl<T: crate::boa::gc::Traceable> crate::boa::gc::Rootable for VecDeque<T> {}

/// Re-exported by `js::jsapi`.
pub mod jsapi {}
/// Re-exported by `js::rust::wrappers2`.
pub mod wrappers2 {}
/// Re-exported by `js::glue`.
pub mod glue {}
/// Re-exported by `js::jsval`.
pub mod jsval {}
/// Re-exported by `js::rust`.
pub mod rust {
    // `mozjs`'s `js::rust` re-exports everything of its `gc` (`pub use crate::gc::*`), `Rootable` and `Traceable`
    // among them. The stand-in's `js::rust` names only what code used when it was written.
    pub use crate::boa::gc::{Rootable, Traceable};
}
/// Re-exported by `js::gc`.
pub mod gc {
    /// A pointer with several owners, each of which the collector counts: what an `Rc` is where what it holds
    /// has handles of the collector (a `Heap`, a `Dom`). An `Rc` with more than one owner reports nothing (see the
    /// module's documentation), so those handles are roots and a cycle through them is never freed. A `Shared` is
    /// an allocation of the collector: each owner holds a `Gc` of it and reports that, and the contents are
    /// traced once. `mozjs` has no such name: `script` writes `Rc` there.
    pub type Shared<T> = boa_gc::Gc<T>;

    /// A GC-safe default for a type, if there is one. `mozjs`'s `js::gc::Initialize`, which a type that is
    /// held in a rooting slot implements (`Slottable` of `htmlslotelement.rs`). Boa's rooting slots start from
    /// a value that the caller gives, so nothing in the stand-in calls it; it is here so that the impls of
    /// `script` compile unchanged.
    pub trait Initialize: Sized {
        /// Creates a default value. If there is no meaningful default possible, returns `None`.
        ///
        /// # Safety
        ///
        /// The default must not be a value that can be meaningfully collected.
        unsafe fn initial() -> Option<Self>;
    }

    impl<T> Initialize for Option<T> {
        unsafe fn initial() -> Option<Self> {
            Some(None)
        }
    }
}
