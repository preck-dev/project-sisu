// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::dom`: DOM objects in Boa's collector. Part 1, the handles.
//!
//! This is issue 8 of `docs/design/boa-swap/milestone-2.md`, and the start of the memory model
//! that the plan describes (`docs/design/boa-swap.md`, 4.1). On SpiderMonkey the model is in
//! `script_bindings` (`root.rs` for what is here). That crate does not build on Boa before
//! milestone 3, so the model is written here, where it can be tested, and `script_bindings`
//! gets thin versions over it later (decision D1). Nothing here has a counterpart under the
//! feature `spidermonkey`.
//!
//! # The model
//!
//! A DOM object is a Rust struct in an allocation of Boa's collector, put there by
//! [`Dom::new`]. A derived struct starts with its parent, as in Servo. [`Dom<T>`] and
//! [`DomRoot<T>`] are two names for one thing, a counted handle to the allocation (decision
//! D3). Boa finds its roots by counting: a handle is a root unless the `Trace` of an object in
//! the collector reports it. So a handle on the stack is a root, a handle in a traced field
//! keeps its target alive only while its owner is alive, and a handle in a field that a struct
//! forgets to trace is a leak, never a dangling pointer.
//!
//! [`DomStruct`] and [`Inherits`] are the promises that a struct makes for this to be sound.
//! They are `unsafe` traits. `#[dom_struct]` writes the first (issue 10, `macros.rs`); the binding
//! generator will write the second.
//!
//! # A handle is a `Gc<T>`, not a pointer to the value
//!
//! Milestone 2 left this open (section 3, last item): a handle could point at the value, as a
//! `Dom<T>` does on SpiderMonkey, with the handle of the collector made again from that pointer
//! (`Gc::from_ref`) whenever the count has to change or the collector asks. That would keep
//! `DomSlice::as_ref_slice` as it is. It was measured, with
//! `preck/js/examples/dom_handles.rs`, which has the other representation in it and prints both
//! side by side:
//!
//! ```sh
//! cargo run --release -p preck-js --no-default-features --features boa --example dom_handles
//! ```
//!
//! The figures are in `docs/design/boa-swap/dom-handles.md`. In short, in a release build: a
//! clone-and-drop pair costs about 2 ns with a `Gc<T>` and about 3 ns with the pointer; a
//! dereference costs the same with both, and next to nothing more than through a bare pointer;
//! a collection takes a sixth to a half longer with the pointer, because tracing a handle then
//! counts it up and down again; and `as_ref_slice` on eight handles costs about 10 ns here
//! against 2 ns there.
//!
//! So the handle is a `Gc<T>`:
//!
//! - Cloning, dropping, tracing and finalizing are Boa's own code for its own handle. The other
//!   representation does address arithmetic of ours in each of them, and is slower in each.
//! - A debug build refuses to dereference a handle while the collector is freeing objects,
//!   because `Gc` asserts it. A `Drop` of a DOM object that reads another one through a handle
//!   is found there, where a pointer would read freed memory without a word.
//! - `as_ref_slice` has a counterpart that allocates ([`DomSlice`]). It has 17 callers in
//!   Servo: where touch, pointer, gamepad and XR input events are made, in `execCommand`, and
//!   where children are inserted and replaced.
//!
//! # Not in a `Drop`
//!
//! The collector frees the objects of a collection in no promised order, so when the `Drop` of
//! a DOM object runs, what its handles point at may be freed already. A `Drop` must not
//! dereference a handle, clone it, or make one with `from_ref`. In a debug build Boa's handle
//! asserts that. Servo has a guard of the same kind for the objects that are finalized when a
//! runtime ends (`script_bindings/inheritance.rs`, in `Castable::is`).
//!
//! # 64-bit targets only
//!
//! `Gc::from_ref` exists on 64-bit targets only (on a 32-bit target the place of the value in
//! its allocation depends on its alignment), and so does this module.
//!
//! # Wrappers, worlds and the reflector (issue 9)
//!
//! A DOM object starts with a [`Reflector`], which holds the object's wrappers: the page world's
//! in a slot of its own, made when the object is reflected ([`MaybeUnreflectedDom`], decision
//! D4), and the other worlds' in a small table, made when a script in that world first asks.
//! A world is a realm with a number and a table of prototypes in its host data
//! ([`install_world`]); [`wrap`] gives the wrapper for the world of the current realm. A wrapper
//! holds a handle to the DOM object and the realm it was made in; the DOM object holds its
//! wrappers. The design is in `docs/design/boa-swap/dom-wrappers.md`.
//!
//! # The cells (issue 11)
//!
//! The cells that DOM objects keep their handles in are `MutDom`, `MutNullableDom` and
//! `DomOnceCell` (`mutable.rs`, with `UnrootedDom`) and `DomRefCell` (`cell.rs`). They have the
//! methods and the names of `script_bindings/dom.rs` and `cell.rs`. A cell reports what it holds
//! to the collector, and a `DomRefCell` that is borrowed mutably while a collection runs is left
//! out of the tracing, so that what it holds is kept alive as roots until the borrow ends. Both
//! files say why, and `preck/js/tests/dom_cells.rs` tests it. The design is in
//! `docs/design/boa-swap/dom-cells.md`.
//!
//! # Weak references (issue 12)
//!
//! [`WeakRef`], [`MutableWeakRef`], [`WeakRefVec`] and [`DOMTracker`] are in `weak.rs`, on
//! Boa's `WeakGc`. The design is in `docs/design/boa-swap/weak-refs.md`.
//!
//! # `Trusted<T>` (issue 13)
//!
//! A reference that may cross threads and keeps its object alive (`trusted.rs`). Its table is on
//! the owning thread, holds strong handles, and is swept by a call of the script thread's own
//! ([`sweep_trusted`]), because Boa has no callback before a collection. The file explains it.
//!
//! # Leaving a thread in order (issue 14)
//!
//! [`shut_down_thread`] is the one function that a script thread calls before it ends. It drops
//! the thread's tables, runs a collection, calls `shutdown()` of `collector-control`, and
//! returns a [`Teardown`]: the count of live DOM objects at that point, and the type of each. A
//! thread in the test mode ([`set_test_mode`]) fails if the count is above zero, and
//! [`testing::on_a_thread_of_its_own`] is the helper that every test of this module ends with.
//! `teardown.rs` has the order, the crash that it prevents, and what the caller must have
//! dropped.
//!
//! # Collecting at every allocation (issue 15)
//!
//! [`collect_at_every_allocation`] puts the calling thread in the mode in which every allocation
//! runs a full collection first (a threshold of 0 and the growth rule off), and the Cargo
//! feature `gc-stress` makes it the default of every thread that [`testing`] starts. The command
//! that runs every test of this module in it is
//! `cargo test -p preck-js --no-default-features --features boa,gc-stress`. `stress.rs` says
//! what the mode finds, what it does not, and what it costs.
//!
//! # What is not here yet
//!
//! Nothing of milestone 2's DOM model is left. (`#[dom_struct]` and `JSTraceable` on Boa's
//! `Trace`, issue 10, are in `macros.rs` and in `js::custom_trace!`.)

mod cell;
mod conversions;
mod handed;
mod handle;
mod inherit;
pub mod interface;
mod late_interfaces;
mod live;
mod macros;
mod mutable;
mod named_properties;
pub mod observable_array;
pub mod proxy;
mod reflector;
mod slice;
mod stress;
mod teardown;
mod trusted;
mod weak;
mod window_proxy;
mod world;
mod wrap;

pub use self::cell::{DomRefCell, Ref, RefCell, RefMut};
pub(crate) use self::handed::check_call;
pub use self::handed::{leave_calls_unchecked, value_for_script};
pub use self::handle::{Dom, DomRoot, MAX_ALIGN};
pub use self::inherit::{DomStruct, Inherits};
pub use self::late_interfaces::{LateInterfaces, defer_interfaces};
pub use self::live::{live_objects, live_wrappers};
pub use self::mutable::{DomOnceCell, MutDom, MutNullableDom, UnrootedDom};
pub use self::named_properties::{WindowNamedGetter, new_named_properties_object};
pub(crate) use self::proxy::is_legacy_platform_object;
pub use self::reflector::{
    AssociatedMemory, AssociatedMemorySize, DomObject, HasPrototype, PAGE_WORLD,
    PrototypeInitializer, Reflector, ReflectorBase, rooted_heap_handle,
};
pub use self::slice::{DomSlice, RefSlice};
pub use self::stress::{
    collect_at_every_allocation, collecting_at_every_allocation, gc_stress_feature, start_thread,
    without_collecting_at_every_allocation,
};
pub use self::teardown::{
    LiveType, Teardown, set_test_mode, shut_down_thread, test_mode, testing, thread_is_alive,
};
pub use self::trusted::{Trusted, destruct_trusted, sweep_trusted, trusted_entries};
pub use self::weak::{
    DOMTracker, MutableWeakRef, WeakRef, WeakRefEntry, WeakRefVec, WeakReferenceable,
};
#[cfg(target_pointer_width = "64")]
pub(crate) use self::window_proxy::type_error as window_type_error;
pub use self::window_proxy::{
    CrossOriginKind, CrossOriginProperty, WindowAccessCheck, check_window_access,
    create_window_checked_handler, is_window_proxy, new_window_proxy_object, reuse_window_proxy,
    set_cross_origin_properties, set_window_access_check, set_window_child_count_hook,
    set_window_child_hook, set_window_named_child_hook, set_window_proxy_target,
    window_proxy_global, window_proxy_object, window_proxy_target,
};
pub(crate) use self::window_proxy::{
    is_unreachable_window_proxy, is_window_guarded, outer_object, proxied_global,
};
pub use self::world::{
    ContextAccess, install_world, set_world_document, set_world_exposure,
    set_world_interface_object, set_world_policy, set_world_principals, set_world_prototype,
    set_world_unforgeable_holder, world_document, world_exposure, world_interface_object,
    world_number, world_policy, world_principals, world_prototype, world_proxy_handler,
    world_unforgeable_holder,
};
pub use self::wrap::{
    MaybeUnreflectedDom, existing_wrapper, isolated_global_of, reflect_dom_object,
    reflect_dom_object_with_proto, unwrap_dom, unwrap_dom_of_script, unwrap_dom_value, wrap,
    wrap_object, wrap_object_with_proto, wrap_with_proto, wrapper_realm, wrapper_world,
};
#[cfg(target_pointer_width = "64")]
pub(crate) use self::wrap::{
    PendingGlobal, error_stack, global_object, is_error_wrapper, set_error_stack,
};
