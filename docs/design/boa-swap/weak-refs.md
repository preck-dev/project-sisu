<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# `js::dom`: weak references

- **Issue:** [#144](https://github.com/Preckster/project-sisu/issues/144), issue 12 of [milestone 2](milestone-2.md)
- **Code:** `preck/js/src/boa/dom/weak.rs` (the module), `preck/js/tests/weak_refs.rs` and one test in `dom_wrappers.rs` (the tests), `preck/js/examples/weak_refs.rs` (the measurement)
- **Date:** 11 December 2026

Servo's weak references are `WeakRef<T>` in `script_bindings/weakref.rs` and four users of it in `script/dom/bindings/weakref.rs`: `MutableWeakRef`, `WeakRefVec` (with `WeakRefEntry`) and `DOMTracker`. On SpiderMonkey a `WeakRef` is the `Weak` of an `Rc`, and a DOM object can have one only if it is in an `Rc` (`weakReferenceable` in `Bindings.conf`, 117 interfaces). On Boa the DOM object is in the collector ([`dom-handles.md`](dom-handles.md)), and a weak reference is Boa's `WeakGc`. This page says what the Boa versions offer beside Servo's, what is different, what 100,000 of them cost, and why `WeakRangeVec` needs no version of its own.

## In brief

| Question | Answer |
| --- | --- |
| What is a `WeakRef<T>` on Boa? | A `WeakGc<T>` (an ephemeron in the collector's list, 8 bytes to hold) and the address of the object it was made from (8 bytes): 16 bytes. |
| Which objects can have one? | Every DOM object, and a parent type of a derived object. `WeakReferenceable` is **kept as a marker** all the same (section 2, first row). |
| What does it cost? | 47 ns to make and 16 bytes in the collector, then 5 ns for each collection that it takes part in. 100,000 of them: 4.7 ms, 1.6 MB, and about 0.5 ms more for every collection (section 3). |
| What is different from Servo? | Dead references are not dropped from a list when it is traced, `unrooted` gives a handle, and two dead references of one address are equal (section 2). |
| `WeakRangeVec`? | Needs no Boa version (section 4). |
| Does the fork need a change? | No (section 5). |

## 1. What is there beside Servo's

| Servo | `js::dom` | Difference |
| --- | --- | --- |
| `WeakReferenceable` (trait, with `downgrade`) | `WeakReferenceable` | Kept as a marker, section 2. `downgrade` does not panic for a parent type. |
| `WeakRef::new(&T)`, `downgrade` | Same | Makes a counted handle with `Gc::from_ref`, makes the ephemeron from it, and gives the handle back. |
| `WeakRef::root` | Same | An upgrade of the ephemeron, as a `DomRoot<T>`. |
| `WeakRef::unrooted(no_gc)` | Same | Returns a `DomRoot<T>`, not an `UnrootedDom`. Section 2. |
| `WeakRef::is_alive` | Same | Whether the collector has freed the object. An object that nothing refers to is alive until a collection frees it. |
| `PartialEq`, `PartialEq<T>`, `Eq`, `Hash`, `Clone` | Same | Section 2. |
| `JSTraceable for WeakRef` (does nothing) | Boa's `Trace` | Hands the call on to the `WeakGc`, which marks its ephemeron and not the object. So a weak reference in a traced field is not a root, and when the field's owner is swept the ephemeron's count is given back. |
| `MutableWeakRef` (`new`, `set`, `root`) | Same, over a `GcRefCell` | A dead reference stays in the cell until it is replaced. |
| `WeakRefVec` (`new`, `update`, `retain_alive`, and a `Vec`'s methods) and `WeakRefEntry` | Same | Plus a `push` that cleans up now and then, section 2. |
| `DOMTracker` (`new`, `track`, `for_each`) | Same | Its list is in a `GcRefCell`, which is what `DomRefCell` is made on ([issue 11](milestone-2.md)); the field's type changes with that issue. |
| `MallocSizeOf` for all of them | None | `preck-js` does not depend on `malloc_size_of`; milestone 3's `weakref.rs` writes them. They are 0 in Servo as well. |

## 2. What is decided

**`WeakReferenceable` is kept as a marker.** The binding generator writes `impl WeakReferenceable for X {}` for every interface marked `weakReferenceable` (`codegen.py:7929`), and `script` has 180 bounds `T: WeakReferenceable`. With the trait kept, the generated code and every bound compile on both engines as they are. A blanket impl for every `DomStruct` would also allow every object to be weakly referenced, and it would conflict with the generated impls, so the generator would have to stop writing them (a change to `codegen.py` and 117 lines of `Bindings.conf` that do nothing on Boa). The marker costs nothing: the trait is not `unsafe`, because nothing here depends on it. What does not carry over is the generator's check that a derived interface of a weak-referenceable one is marked too (`codegen.py:10235`), which exists because an `Rc` is allocated as its leaf type; it is harmless on Boa.

**Two references to one object are equal, dead or alive.** `WeakGc` does not do this (its `PartialEq` upgrades both and is false when either is dead, even for the same reference, and its `Hash` of a dead reference is the hash of its own address, which is not what it was while alive). Servo's does: two `Weak`s of one `Rc` are equal for as long as either exists, and hash by the address of the allocation. Code depends on it: `WeakRangeVec::remove` and the sets and maps of weak references that Servo's `script` keeps. So a `WeakRef` holds the address it was made from (8 bytes), equality is the address and whether the object is alive, and the hash is the address. Two cases differ from Servo's, because the collector keeps no identity for a freed object: a dead reference and a live one of the same address (the address was reused) are not equal, which is right; two dead references of the same address are equal even if they were made from two different objects freed one after the other at that address, which Servo cannot confuse, because a `Weak` keeps the allocation. Nothing in Servo's use of a dead reference depends on telling them apart: it is skipped, and dropped from its list. The test `a_dead_reference_does_not_come_back_to_life` allocates until the address of a freed object is reused (it was, in the run of the pull request) and checks that the dead reference is not the new object's.

**`unrooted` returns a handle.** Servo's returns an `UnrootedDom<'a, T>`, a reference valid for as long as the `NoGC` token is, which is issue 11's type. A reference would not be sound here yet: Boa's collector also runs when an allocation passes its threshold, which `NoGC` does not stop, and the object of a weak reference may have no owner but the collector. So `unrooted` takes the token (so that calls read as Servo's) and returns a `DomRoot<T>`: a count up and down, 5 ns. When `UnrootedDom` exists, this is the one function to change; `WeakRangeVec::for_each`, which is the user (`callback(&range)`), reads the same.

**A list cleans itself when it is used, not when it is traced.** Servo's `MutableWeakRef`, `WeakRefVec` and `DOMTracker` drop their dead references in `JSTraceable::trace`. On Boa that cannot work: when `trace` runs, the collection has not yet found out which objects are dead (that is what it does after marking), and a `trace` that changes a list is not what Boa's `Trace` is for. So:

- `WeakRefVec::update` and `retain_alive` drop the dead references, as in Servo, and `DOMTracker::for_each` goes through `update`.
- `WeakRefVec::push` (which hides `Vec::push`) looks for dead references when the list has reached 16 elements, and then when it has reached twice what was left. A list that only grows (the ranges of a document, the WebGL objects of a context) is never longer than twice its live references plus 16, and a push costs a constant amount on average. The test `a_weak_reference_vector_that_only_grows_stays_short` pushes 20,000 short-lived objects, with a collection every hundred, into a list that holds ten for good: it never passes 160 elements, where the bound is 238, and ends with ten after a last clean-up.
- `MutableWeakRef` holds its dead reference until it is set again or its owner goes; the reference is an ephemeron, 16 bytes, and `root` says `None`.

**No leaf-type restriction.** Servo's `downgrade` asserts that the object's prototype id is `T`'s (`Rc::from_raw` needs the exact type), so `WeakRef<Node>` of an element panics. `Gc::from_ref` finds the allocation from a parent reference ([`dom-handles.md`](dom-handles.md), section 3), so here it works, and the reference roots to the whole object. A test shows it with an element of alignment 16 and a node of alignment 8.

**In a `Drop`.** While the collector frees objects (`finalizer_safe` is false), `root` and `unrooted` give `None`: Boa's upgrade would give a handle to an object that may be freed already, and reading it asserts in a debug build (issue #1449). So a `Drop` cannot send a message through a weakly referenced owner. The WebGL objects therefore share a sender with their context that is not the collector's (`WebGLObjectSender`, issue #1671): what a `Drop` wants deleted waits there, and is sent at the global's next clean-up after a task. `WeakRef::new`, `is_alive` and `==` on a reference must not be called there. Dropping a `WeakRef` is fine.

## 3. The cost

`preck/js/examples/weak_refs.rs`; 100,000 objects of 64 bytes (80 with the header). Release build, Rust 1.99.1, Linux, AMD Ryzen 7 5800X, 11 December 2026. Each figure is the median of seven runs, each on a thread of its own, with the range in brackets.

```sh
cargo run --release -p preck-js --no-default-features --features boa --example weak_refs
```

**Bytes.**

| | In the collector | Outside it |
| --- | --- | --- |
| 100,000 objects | 8,000,000 B (80 each) | none |
| 100,000 weak references, one to each object | 1,600,000 B (16 each: the ephemeron's box and its header) | 1,600,000 B in a `Vec` (`size_of::<WeakRef<_>>()` is 16, `std::rc::Weak` is 8) |
| 100,000 weak references, all to one object | 1,600,000 B (each makes an ephemeron of its own) | as above |

A clone of a weak reference shares the ephemeron and costs no bytes in the collector.

**Time of 100,000 operations.**

| | `WeakRef` | `Rc` and `Weak`, for comparison |
| --- | --- | --- |
| make one | 4.73 ms (47 ns each) [4.46 to 4.95] | 0.38 ms (3.8 ns) |
| `root` (an upgrade) | 0.48 ms (4.8 ns) [0.46 to 0.65] | 0.38 ms (3.8 ns) |
| `is_alive` | 0.06 ms (0.6 ns) [0.04 to 0.07] | |
| clone | 0.41 ms (4.1 ns) [0.40 to 0.49] | |
| drop a clone | 0.06 ms (0.6 ns) [0.05 to 0.06] | |

**Time of one collection**, in a heap of 100,000 objects:

| | Without weak references | With 100,000 | Added |
| --- | --- | --- | --- |
| frees nothing | 0.51 ms [0.48 to 0.53] | 1.05 ms [1.00 to 1.15] | 0.54 ms (5.4 ns each) |
| frees every object | 2.18 ms [2.10 to 2.36] | 4.18 ms [3.98 to 4.29] | 2.0 ms (20 ns each) |
| frees the 100,000 ephemerons (the references are dropped, the objects stay) | | 3.83 ms [3.75 to 3.98] | |
| frees nothing, 100,000 references to one object | | 0.52 ms [0.52 to 0.54] | |

Reading it: making a weak reference costs 12 times what `Rc::downgrade` does, and almost all of it is the allocation of the ephemeron (`Dom::from_ref`, which makes a handle and drops it again, is about 2 ns of the 47). It is paid once for each weak reference that is made, and the objects that Servo makes weak references of are few for each document (the 180 occurrences are in about 25 files: ranges, WebGL objects, abort signals, media elements and the like). The collector pays 5 ns for each ephemeron in each collection, the same as for an object, and once more to free one: 20 ns when the object it points to is freed in the same collection, 33 ns when it is freed alone (the third row; the sweep of an ephemeron costs about twice what the sweep of one of these objects does, 17 ns). A page with 10,000 weak references, which is a great many, pays 50 µs a collection.

The last row is 100,000 references to one object, in a heap of that one object: 0.52 ms, which is the ephemerons alone. In the first row they add 0.54 ms to the 0.51 ms of the objects, so what an ephemeron costs in a collection does not depend on what it points at.

**What could be less.** One ephemeron for each object, kept in the reflector and cloned by `downgrade`, would make the second and later weak references of an object free (4 ns and no bytes) and would give equality and hash for nothing, dead or alive, with no address to keep. It costs 8 bytes in every DOM object that has no weak reference (800,000 B for 100,000 objects, against 1.6 MB for 100,000 objects that each have one), and the reflector changes. It is not worth it while a weak reference is one for each object, as above; the measurement shows what it would save if that changes.

**Not measured.** SpiderMonkey's cost, which is that of `Rc` and `Weak`, is the second column above, measured in the same program and not in Servo. A whole page. Memory per node beyond the above.

## 4. `WeakRangeVec` needs no version of its own

`script/dom/range/range.rs:1438` is a `DomRefCell<WeakRefVec<Range>>`, six methods over it (`as_vec`, `for_each`, `is_empty`, `push`, `remove`, and `default`), and a hand-written `JSTraceable` impl that calls `retain_alive` when it is traced. On Boa:

- Its methods are written as they are, over the `WeakRefVec` of this page and `DomRefCell` (issue 11). `as_vec` uses `root`; `for_each` uses `unrooted(no_gc)` and passes `&range` on, which a `DomRoot` dereferences to as an `UnrootedDom` does; `push` is the `push` that cleans up now and then, so the list stays short without the trace; `remove` compares with `PartialEq<T>`.
- Its `JSTraceable` impl goes, and `#[derive(JSTraceable)]` on the struct takes its place: the list is traced as its `WeakRefVec` is, which keeps the ephemerons right and cleans nothing. The cleaning that the impl did is what `push` does now.

The test `weak_range_vec_needs_no_version_of_its_own` writes the type as `range.rs` does, over `GcRefCell` in place of `DomRefCell`, held by a document, with ranges that are held by their makers: the dead range is not visited, `as_vec` and `for_each` agree, `remove` takes out the one given, and the document and its ranges are freed together. So the criterion's answer is "shown to need none"; what milestone 3 does to the file is delete the impl.

## 5. Boa's `WeakGc`, and what the fork lacks

The pinned fork (`7c4285cc62e3`) has `WeakGc`, `Ephemeron`, `WeakMap` and `Gc::new_cyclic`. Nothing is missing that changes the fork; three things are worked round here, and the page says so for a time when the fork is changed for other reasons:

- **No stable identity for a dead `WeakGc`.** `PartialEq` and `Hash` of `WeakGc` change when the object dies (section 2). `WeakRef` keeps the address. An id in the ephemeron box, or the key's address kept after the key is cleared, would let `WeakRef` be a bare `WeakGc` (8 bytes), with the same equality.
- **No way to make a `WeakGc` from a `&T`.** `WeakGc::new` takes a `&Gc<T>`. `Gc::from_ref` of the fork (topic `gc-from-ref`) makes one, and it is dropped at once.
- **No hook to clean a list after a collection.** `control` has none, so a list of `WeakGc` cleans itself when it is used (section 2). A callback after a collection would let a document drop its dead references at the right moment; it is not needed for the bound above.

`new_cyclic`, which the issue mentions, is how a `Gc<T>` that holds a weak reference to itself is made; `WeakRef::new` does not need it, because the object is already in the collector by the time its weak reference is made, as the reference comes from `&self`.

## 6. The tests

`cargo test -p preck-js --no-default-features --features boa` runs them. No new command, so no new row in `checks.md`. Each test runs on a thread of its own, with a collector of its own, and ends by checking that no DOM object and no allocation of the collector (an ephemeron is one) is left alive.

| Test (`tests/weak_refs.rs`) | What it covers |
| --- | --- |
| `a_weak_reference_to_a_held_object_is_alive_and_roots_to_a_new_handle` | Criterion 2, first part: alive, `root()` is a handle to the same object that keeps it alive when the first handle is gone. |
| `after_the_last_handle_is_dropped_and_a_collection_runs_it_is_dead` | Dead after the last handle and a collection: `is_alive` false, `root` and `unrooted` none; alive until the collection runs. |
| `a_dead_reference_does_not_come_back_to_life` | 200 objects allocated after the death (the address of the dead one is reused in the run), none revives it, none equals it, a clone of it is dead. |
| `a_weak_edge_alone_does_not_keep_its_target_alive`, `a_cycle_with_a_weak_edge_is_collected`, `a_child_does_not_keep_its_parent_alive_through_a_weak_edge` | The weak edge holds nothing; a parent that holds a child strongly and is held by it weakly is collected; the child outlives the parent. |
| `equality_and_hash_follow_the_object`, `equality_and_hash_survive_the_death_of_the_object` | Section 2: equal when made from one object, hash alike, a set finds a dead one, a dead reference equals no object. |
| `a_weak_reference_can_be_made_from_a_parent_type_and_roots_to_the_whole_object` | A `WeakRef<Node>` of an element of alignment 16. |
| `the_ephemeron_is_freed_with_the_object_that_holds_the_reference`, `an_object_that_is_swept_gives_back_its_count_of_a_shared_ephemeron` | `trace_non_roots` and `run_finalizer` of the reference, by the count of the collector's allocations. |
| `unrooted_gives_the_object_while_it_is_alive`, `a_collection_that_the_allocator_starts_changes_nothing_for_a_held_object` | `unrooted`; collections that the allocator starts by itself (2,000 allocations at a threshold of 32 KiB). |
| `a_mutable_weak_reference_follows_what_it_is_set_to`, `a_mutable_weak_reference_in_a_field_of_a_dom_object_is_traced` | `MutableWeakRef`, also as a field, with a weak self-reference. |
| `a_weak_reference_vector_drops_the_dead_when_it_is_updated`, `a_weak_reference_vector_that_only_grows_stays_short`, `a_tracker_visits_the_objects_that_are_alive` | `WeakRefVec`, its `push`, and `DOMTracker`. |
| `weak_range_vec_needs_no_version_of_its_own` | Section 4. |
| `a_weak_reference_to_a_reflected_object_does_not_keep_it_or_its_wrappers_alive` (`tests/dom_wrappers.rs`) | The wrapper case: an object with a wrapper in each of two worlds, whose wrappers hold it and which it holds. Held by script, then by the root that `root()` gave, then by nothing: the weak reference is alive, alive, dead, and the two wrappers are freed with the object. |

**Broken on purpose.** The tests were run against six deliberately broken versions of `weak.rs`, one change each, and each is caught: `WeakRef::run_finalizer` that does not hand on (one test), equality that ignores whether the object is alive (one), `push` that never looks for dead references (one), `trace_non_roots` that does not hand on (three), a hash that changes when the object dies (one), and `is_alive` that is always true (eight).

## 7. What is not here

- `MallocSizeOf` for the types of this page, and the `weakref.rs` of `script_bindings` and `script` over them: milestone 3.
- `UnrootedDom` and `DomRefCell`, which the types here will change to use: [issue 11](milestone-2.md).
- The code of the binding generator and `finalize_weak_referenceable`, which exist for the `Rc` (`DOM_WEAK_SLOT`, `WeakBox`): they have no counterpart, because the collector clears the ephemeron.
