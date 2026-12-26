<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# `js::dom`, part 1: the handles

- **Issue:** [#140](https://github.com/Preckster/project-sisu/issues/140), issue 8 of [milestone 2](milestone-2.md)
- **Code:** `preck/js/src/boa/dom/` (the module), `preck/js/tests/dom_handles.rs` and `dom_alignment.rs` (the tests), `preck/js/examples/dom_handles.rs` (the measurement)
- **Date:** 11 December 2026

This is where the memory model of the plan ([`boa-swap.md`](../boa-swap.md), 4.1) starts: DOM objects in Boa's collector, and the two handles to them. It records what the module offers beside what Servo has, the one decision that milestone 2 left to a measurement, and what the issues after it (9 to 17) can rely on.

## In brief

| Question | Answer |
| --- | --- |
| What is a `Dom<T>` on Boa? | One `Gc<T>`, Boa's own counted handle, and nothing else: 8 bytes, with room for `None` in them. `DomRoot<T>` is the same handle under its other name (decision D3). |
| `Gc<T>` or a pointer to the value? | `Gc<T>`, by the measurement in section 2. The pointer is slower where it differs (cloning and dropping, and every collection) and equal where it does not (dereferencing). |
| What does that cost? | `DomSlice::as_ref_slice` cannot reinterpret the slice any more. Its counterpart allocates (about 8 ns more for a row of eight), and its 17 callers each change by a `&` or a local variable when `script` is built on Boa. |
| What must a DOM struct promise? | Two `unsafe` traits, `DomStruct` and `Inherits<P>`, the first of which `#[dom_struct]` writes, and the second of which the binding generator will write (section 3; [`dom-structs.md`](dom-structs.md)). |
| What guards against a forgotten trace? | It is a leak here, not a dangling pointer. `js::dom::live_objects()` counts DOM objects from `Dom::new` until the collector frees them (section 4). |

## 1. What is offered, beside Servo's `root.rs`

The module is `js::dom`, under the feature `boa` and on 64-bit targets only (section 5). Line numbers are those of `components/script_bindings/root.rs`.

| `js::dom` | Servo | What is different |
| --- | --- | --- |
| `Dom::new(value)` | `MaybeUnreflectedDom::from_box` (256), as far as it takes the value over | Moves the value into the collector and returns the first handle. It is the only way in. Issue 9 puts reflecting on top of it. |
| `Dom::from_ref(&T)` | `Dom::from_ref` (198) | Counts a new handle (`Gc::from_ref`). The reference may be to the parent at the start of a derived object. |
| `Dom::as_rooted()` | `Dom::as_rooted` (206) | A clone, under the other name. |
| `Dom::as_ptr()` | `Dom::as_ptr` (216) | The address of the object, which does not move. |
| `Deref for Dom<T>` | 221 | None. |
| `Clone for Dom<T>` | 188 | Counts. |
| `PartialEq`, `PartialEq<&T>`, `Eq`, `Hash for Dom<T>` | 166, 173, 179, 182 | None: all are of the address of the object. |
| `Debug for Dom<T>` | 138 | None. |
| Boa's `Trace` and `Finalize for Dom<T>` | `JSTraceable for Dom<T>` (232) | Reports the handle to Boa, in all three methods of its `Trace`. |
| `Dom::upcast(dom)`, `Dom::downcast(dom)` | None on `Dom` | New. Functions, not methods, as on `DomRoot`, so that `.upcast()` on a handle stays the method of the object. |
| `DomRoot::from_ref(&T)` | `DomRoot::from_ref` (328) | As `Dom::from_ref`. |
| `DomRoot::as_traced()` | `DomRoot::as_traced` (338) | A clone, under the other name. |
| `DomRoot::upcast(root)`, `DomRoot::downcast(root)` | 305, 314 | The bounds are `Inherits`, not `DerivedFrom` and `Castable::is`. No handle is counted, as there. |
| `Deref for DomRoot<T>` | `Deref for Root<T>` (109) | None. |
| `Clone`, `PartialEq`, `Eq`, `Hash`, `Debug for DomRoot<T>` | 375, 358, 367, 369, 132 | None. |
| Boa's `Trace` and `Finalize for DomRoot<T>` | `JSTraceable for DomRoot<T>` (384), which does nothing | Reports the handle, as `Dom` does. See below. |
| `From<Dom<T>> for DomRoot<T>`, and back | `DomRoot::new` (42, `unsafe`) for the first | The same handle under the other name; nothing is counted. |
| `DomSlice::as_ref_slice()` for `[Dom<T>]` and `[DomRoot<T>]` | 463 to 480, for `[Dom<T>]` | Returns the references in a vector of its own (`RefSlice`, which dereferences to `[&T]`). Section 2. |
| `Inherits<P>` (`unsafe`) | `DerivedFrom` (`conversions.rs:56`) and `Castable::is` (`inheritance.rs:17`) | Section 3. |
| `DomStruct` (`unsafe`) | Part of what `DomObject` stands for | Section 3. |
| `live_objects()` | None | Section 4. |

**`DomRoot` reports its handle.** On SpiderMonkey a `DomRoot` is in the list of roots wherever it is, so its `trace` has nothing to do, and a `DomRoot` that ends up in a field of a DOM object keeps its target alive for good. Here a handle is a root only where nothing traces it. A `DomRoot` on the stack is one; a `DomRoot` in a traced field is not, and a cycle through it is collected (the test `a_domroot_in_a_traced_field_is_not_a_root`).

**Not here, and where it goes.**

| Servo, in `root.rs` | Where |
| --- | --- |
| `Dom::as_unrooted`, `DomRoot::as_unrooted` (212, 344) | Issue 11, with `UnrootedDom`. |
| `MallocSizeOf for Dom<T>` and `for DomRoot<T>` (159, 349) | `servo-malloc-size-of`, under its feature `boa` (`components/malloc_size_of/boa.rs`, issue 6 of milestone 3): `preck-js` does not depend on `malloc_size_of`, and the orphan rules put the impl in one of the two crates. |
| `MaybeUnreflectedDom`, `reflect_with`, `rooted_heap_handle` (247 to 298, 486) | Issue 9, in `js::dom` too: [`dom-wrappers.md`](dom-wrappers.md). |
| `Root<T>`, `StableTraceObject`, `RootCollection`, `STACK_ROOTS`, `trace_roots` (26 to 130, 399 to 460) | No counterpart. There is no list of roots: Boa finds them by counting. Milestone 3's version of `root.rs` leaves them out. |

## 2. A `Gc<T>`, not a pointer to the value

**The question.** Milestone 2 (section 3, last item) left it open. A `Gc<T>` points at the allocation, and the value is 16 bytes into it. On SpiderMonkey a `Dom<T>` points at the value, and `DomSlice::as_ref_slice` uses that: it reads `[Dom<T>]` as `[&T]` without touching it. A handle on Boa could do the same: hold a pointer to the value, and make Boa's handle again from it (`Gc::from_ref`, topic `gc-from-ref` of our fork) whenever the count has to change or the collector asks.

**What was measured.** `preck/js/examples/dom_handles.rs` has that other representation in it (`ValueDom`), written as well as it can be with what the collector offers, and measures it beside `js::dom::Dom`, beside a bare `Gc<T>`, and beside a copy of a pointer, which is all a `Dom<T>` costs on SpiderMonkey. The issue asks for the first two rows; the collection is there because the pointer also does its arithmetic whenever the collector traces a handle.

```sh
cargo run --release -p preck-js --no-default-features --features boa --example dom_handles
cargo run --release -p preck-js --no-default-features --features boa,dom-live-count --example dom_handles
```

Release build, Rust 1.99.1, Linux, AMD Ryzen 7 5800X, 11 December 2026, on the first commit of the pull request of the issue (`b570ca90a4a`). Each figure is the median of seven runs inside one start of the program; the range is over three starts of each of the two builds (six starts in all; where two ranges are given, three each).

| | `Dom<T>` (a `Gc<T>`) | A pointer to the value | A bare `Gc<T>` | A copy of a pointer |
| --- | --- | --- | --- | --- |
| 10 million clone-and-drop pairs | 21.3 to 21.4 ms (2.1 ns a pair); 16.4 to 16.6 ms in the build with the count | 31.6 to 31.8 ms (3.2 ns a pair); 29.7 to 30.1 ms in the build with the count | 21.2 to 22.0 ms; 16.4 to 16.6 ms in the build with the count | 6.4 to 6.6 ms |
| 10 million dereferences | 6.7 to 6.8 ms (0.67 ns each) | 6.7 to 6.8 ms | 6.7 to 6.8 ms | 6.2 to 6.3 ms |
| One collection that frees nothing, 100,000 objects with three handles each | 1.00 to 1.04 ms | 1.43 to 1.52 ms | 1.02 to 1.14 ms | |
| The same, 1,000,000 objects | 18.0 to 21.7 ms | 21.5 to 23.4 ms | 18.2 to 19.0 ms | |
| `as_ref_slice` on eight handles, and a read through each | 9.6 to 10.3 ns a call | 1.9 to 2.0 ns a call | | |

The two builds have the same code for the first four rows, and yet a clone-and-drop pair is a fifth cheaper in the build with the count, for a bare `Gc<T>` as much as for `Dom<T>`: the compiler lays the loop out differently. The comparison holds within either build. The copy of a pointer is mostly the loop itself, so the last column is what an empty measurement reads.

**What the figures say.**

- *Dereferencing costs the same.* A `Gc<T>` adds a constant to the pointer, which the processor does while it reads. Either costs 0.04 ns more than a bare pointer in this loop.
- *Cloning and dropping is half as dear again with the pointer, or more* (1.0 to 1.4 ns more a pair). `Gc::from_ref` is the only way from a value to its allocation, and it always counts a new handle; so a drop counts up once and down twice, and has to ask first whether the collector is freeing objects, as `Gc::drop` does.
- *Every collection is slower with the pointer,* by a sixth to a half, for the same reason: each traced handle is counted up and down again.
- *`Dom<T>` costs what a bare `Gc<T>` costs.* The wrapper is free.
- *`as_ref_slice` is where the pointer wins:* nothing against one allocation.

**The decision.** `Dom<T>` holds a `Gc<T>`, as the plan has it. Besides the figures:

- Cloning, dropping, tracing and finalizing a handle are then Boa's code for its own handle. With the pointer each of them is arithmetic of ours on an address, on every path that touches a handle.
- A `Gc` asserts, in a debug build, that it is not dereferenced while the collector is freeing objects. A `Drop` of a DOM object that reads another DOM object is found there. Through a pointer it would read memory that may be freed already, and say nothing.
- `Dom::as_ptr` and `LayoutDom` are not affected: the address of the value is the handle's pointer plus a constant, and reading it touches no count.

**What it costs: `as_ref_slice`.** It has a counterpart, `js::dom::DomSlice::as_ref_slice`, which returns the references in a vector of its own. The call reads as before. Of the 17 callers in `components/script`:

- 13 pass the result straight to a function that takes `&[&T]` (touch, pointer, gamepad and XR input events, and `split_the_parent` of `execCommand`). They need a `&` in front, `&row.as_ref_slice()`, which is right on SpiderMonkey as well.
- 4, all in `dom/node/node.rs` (`insert`, `replace_all` twice, `ReplaceChild`), keep the result in a variable of type `&[&Node]`. They need a local for the vector.
- The binding generator writes the call in one place (`codegen.py`, `process_arg`), as an argument, so it is of the first kind.

None of that is done here: `script` builds on Boa in milestone 4, and this issue changes no file of Servo.

## 3. What a DOM struct promises

Two `unsafe` traits, in `preck/js/src/boa/dom/inherit.rs`. Nobody is meant to write them by hand outside tests. `#[dom_struct]` writes `DomStruct`, since issue 10 ([`dom-structs.md`](dom-structs.md)). It does not write `Inherits<P>`: the binding generator will, for every pair of an interface and one of its ancestors, as it writes `DerivedFrom` on SpiderMonkey, because only it knows which interfaces derive from which.

**`DomStruct`** is for every struct that lives in the collector as a DOM object. It promises that the struct is `#[repr(C)]`; that its alignment is at most 16; and that a `&Self` is only handed out for a value that is in the collector.

- The alignment is also checked where it matters. `Dom::new` does not compile for a struct aligned above 16, with the message `js::dom: the alignment of a DOM object must be 16 or less, or it cannot be found again from a reference to its parent`. The test `dom_alignment` compiles a struct of alignment 16, which passes, and of 32 and 64, which fail with that message. Up to 16 the value is at the same place in its allocation whatever its alignment, so a handle can be found from a reference to a parent that is less aligned than the whole object.
- The third promise is Servo's rule for DOM structs, and it is what lets `Dom::from_ref` be a safe function, as it is there. The failure is worse here than there. On SpiderMonkey a `Dom` made from a value on the stack dangles when the scope ends; here `from_ref` writes the count 16 bytes before the value at once, and a value on the stack has no header there. `crown`'s rule that kept DOM structs off the stack is not run on Boa (decision D5). A check in debug builds is possible once issue 14 keeps its registry of live objects: `from_ref` can then assert that the address is in it. It is listed as a follow-up.

**`Inherits<P>`** says that a struct starts with a `P`: `Element: Inherits<Node>`. It allows `upcast` always, and `downcast` when `Inherits::is_instance(&P)` says that the object is a `Self`.

- The object has to answer `is_instance` itself. The allocation remembers how to trace and free the type it was made as, not what that type derives from. Servo's objects carry the number of their prototype in the `Reflector` they start with, and `Castable::is` compares it with the range of `Self` and its descendants; an impl that the binding generator writes can do the same once issue 9 has the `Reflector`. The model of `dom_handles.rs` keeps a kind in its `Node`; the model of `preck-dom-check` asks the prototype id of its reflector.
- An impl is needed for every ancestor that a handle is cast to, as with `DerivedFrom`, whose impls the binding generator writes for every pair. That keeps the one type argument of `DomRoot::upcast::<Node>(..)`.

## 4. The count of live DOM objects

`js::dom::live_objects()` returns the number of DOM objects of the calling thread that `Dom::new` has allocated and the collector has not freed yet. It goes down when the allocation is dropped, by a collection or by the end of the heap, not when the last handle is: an object that nothing refers to is counted until a collection has run.

It is kept in debug builds, which is what tests are, and in a release build with the feature `dom-live-count` of `preck-js`; a release build without the feature returns `None` and allocates the value as it is. The count is a number of the thread with no destructor, so it can be changed while the collector frees what is left as a thread ends.

**Its cost,** from the same program, built with and without the feature: `Dom::new` of a 40-byte object takes 20.4 to 20.9 ns without the count and 26.9 to 27.1 ns with it, about 6 ns more for each object. Dropping a million objects and collecting them takes 36.7 to 37.2 ns for each without the count and 36.6 to 38.4 ns with it, which is no difference that can be seen. A release build without the feature pays neither.

Every test of `dom_handles.rs` runs on a thread of its own and ends by checking that the count is back at zero. Since issue 14 that is one function for every test of issues 8 to 13 (`js::dom::testing::on_a_thread_of_its_own`), which shuts the thread down and names the types that are left ([`teardown.md`](teardown.md)).

## 5. Limits

- **64-bit targets only.** `Gc::from_ref` is offered there only (on a 32-bit target the place of the value in its allocation depends on its alignment), so `js::dom` is not compiled on a 32-bit target.
- **`Dom<T>` needs `T: Trace + 'static`,** because `Gc<T>` does. Servo's `Dom<T>` has no bound, and a few impls in `root.rs` use that (`impl<T> Clone for Dom<T>`). `DomObject` implies both on Boa once `JSTraceable` is Boa's `Trace` (decision D2, issue 10), so code that says `T: DomObject` is not affected. Generic code that names `Dom<T>` with no bound at all would have to add one; milestone 3 finds out whether there is any outside `root.rs`.
- **A handle is not `Send` and not `Sync`.** This is asserted when the crate is compiled, for both names. The plan's debug assertion that handles are cloned and dropped on the owning thread only is therefore a fact of the type; what remains is code with an `unsafe impl Send` of its own.
- **Not in a `Drop`.** The collector frees the objects of a collection in no promised order, so the `Drop` of a DOM object must not dereference a handle, clone it or make one: what it points at may be freed already. In a debug build Boa's handle asserts that. Servo has a guard of the same kind for the objects that are finalized when a runtime ends (`script_bindings/inheritance.rs`, in `Castable::is`), which issue 14 keeps.
- **An untraced handle is a root.** A `Dom` in a field that its struct does not trace keeps its target alive while the struct is alive. When the struct is swept, the handle is dropped and given back, and a later collection frees the target (probe checks 14 and 15). A cycle that goes through such a handle is never freed: the handle keeps the struct that holds it alive.

## 6. The tests

`cargo test -p preck-js --no-default-features --features boa` runs them; it is a row of [`checks.md`](../../checks.md) already, so there is no new command.

| File | What it covers |
| --- | --- |
| `tests/dom_handles.rs` | The probe's checks 11 to 15 on the real handles, with an `Element` that is aligned to 16 and starts with a `Node` aligned to 8. Then one test for each thing the handles offer, two for the count, and one for a thread that ends with an object alive. 23 tests. |
| `tests/dom_alignment.rs` | The refusal of an alignment above 16, by compiling three small programs against the crate as Cargo built it for the test. |
| `src/boa/dom/handle.rs`, `mod assertions` | Compile-time: 8 bytes for `Dom<T>`, `Option<Dom<T>>`, `DomRoot<T>` and `Option<DomRoot<T>>`, for a `T` of alignment 8 and of 16; neither handle is `Send` or `Sync`. |

Checks 11 and 13 of the probe pass on this collector even when a field is not traced at all, because an unreported handle is a root: the target is kept, and it is freed when the handle is dropped. The test for check 11 therefore goes on to close a cycle through the field that only the `Element` has, and shows that it is collected; that fails if the field is not reported.

The tests were run against 24 deliberately broken versions of the module, one change each, and every one is caught: a `trace`, a `trace_non_roots` or a `run_finalizer` that does not hand the call on (in `Dom`, in `DomRoot` and in the counted allocation); `from_ref` that counts twice or not at all; `downcast` that does not ask; `upcast` that makes a handle of its own; equality that is always true; a hash or an address of the handle and not of the object; `Dom::new` that accepts any alignment; a handle that is `Send`, or `Sync`, or 16 bytes; a count that never goes up or never down; and `as_ref_slice` in the wrong order. The pull request of the issue lists which test catches which.
