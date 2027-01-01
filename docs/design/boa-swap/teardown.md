<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# `js::dom::shut_down_thread` and the teardown count

- **Issue:** [#146](https://github.com/Preckster/project-sisu/issues/146), issue 14 of [milestone 2](milestone-2.md)
- **Code:** `preck/js/src/boa/dom/teardown.rs`, the registry in `live.rs`, the guard in `handle.rs` (`Dom::downcast`); `preck/js/tests/dom_teardown.rs` and `preck/dom-check/tests/inheritance.rs` (the tests)
- **Builds on:** `collector-control` of the fork (#134, `boa_gc::control::shutdown`), [the handles and the count](dom-handles.md) (#140), [worlds](dom-wrappers.md) (#141), [the cells](dom-cells.md) (#143), [weak references](weak-refs.md) (#144), [`Trusted<T>`](trusted.md) (#145)
- **Date:** 11 December 2026

A script thread ends with no DOM object alive and no crash (plan, 4.1, "Leaving a thread in order"; the milestone's last check).

## In brief

| Question | Answer |
| --- | --- |
| What crashes? | A thread that ends with objects in the heap. Boa frees them from the destructor of one of the thread's thread-locals, and the thread's other thread-locals are destroyed in the reverse order of their first use on Linux. A DOM object whose `Drop` uses a thread-local that was first used after the heap finds it gone; the panic in a destructor aborts the process. The probe crashed there. |
| What is the function? | `unsafe fn js::dom::shut_down_thread(context: Option<boa_engine::Context>) -> Teardown`. A thread calls it once, when it has finished with script and before it ends. |
| What does it do, in order? | Marks the thread shut down; sweeps and empties the table of `Trusted`, and the stand-in's tables of roots and boxes; drops the `Context` it is given, with the realms and the worlds in them; collects; reads the count; calls `shutdown()` of `collector-control`; returns what it read. |
| Why is it `unsafe`? | `shutdown()` is: no handle of the thread's heap may be alive outside the heap. The function drops the tables and the one `Context`, and the rest is the caller's promise. It cannot be checked. |
| Which count does it report? | The count after the collection and before `shutdown()`. After `shutdown()` it is zero by construction, because `shutdown()` drops every object, a leaked one included. What a collection cannot free is the leak, and that is what the report is for. |
| How does a test fail on a leak? | A thread in the **test mode** (`set_test_mode(true)`) panics at the end of `shut_down_thread` if the count is above zero. The message says how many and names the Rust type of each. `js::dom::testing::on_a_thread_of_its_own` is the helper that sets the mode, runs a test on a thread of its own and calls the function. |
| Where do the type names come from? | A registry in `live.rs`, kept in **debug builds** only: the name of the type and a count, up in `Dom::new`, down in the `Drop` of the allocation. A release build with `dom-live-count` has the count and no names, and the message says so. A release build without the feature has neither. |
| What is Servo's guard, and what is kept? | `Castable::is` asserts `runtime_is_alive()` in debug builds (`script_bindings/inheritance.rs`), and `Runtime::drop` calls `mark_runtime_dead()` once the table of `Trusted` is empty. Neither file is changed. The Boa counterpart is `thread_is_alive()`, which `shut_down_thread` clears, and the same assertion in `Dom::downcast`. |

## 1. The order

1. **The thread is marked shut down.** `thread_is_alive()` is `false` from here on, as `runtime_is_alive()` is after `mark_runtime_dead()`. A debug build refuses `Dom::downcast` from then on (the guard, section 4). The flag is a `Cell<bool>` with no destructor, so it can be read while the heap frees what is left.
2. **The tables.** `sweep_trusted()` first, so that an entry that has only been waiting for its sweep is not counted; the entries that remain are counted into the report (`trusted_entries`: objects that a `Trusted` somewhere still kept alive when the thread ended); then `destruct_trusted()`. The stand-in's tables of boxes for objects and of raw roots (`Runtime::drop` clears them too) are cleared, because they hold handles.
3. **The context.** It is passed by value and dropped here: the realms go, and the world in each realm's host data, with its table of prototypes and its document. The worlds' tables are in the realms, so this is where they are dropped; nothing of the thread keeps a second list of worlds (that would keep every realm alive until the thread ended). A thread that uses the stand-in's `Runtime` has dropped it already (`Runtime::drop` drops the context) and passes `None`.
4. **A collection**, and then the count. What is above zero now is a leak: a handle in a field that a struct forgot to trace, a cycle through a `Heap`.
5. **`boa_gc::control::shutdown()`**, which frees everything that is left while the thread's thread-locals are all alive.
6. **The report.** `Teardown { live_objects, live_types, live_wrappers, live_allocations, trusted_entries }`. In the test mode the function panics now, after the teardown, if `live_objects` is not `Some(0)` (and the thread is not panicking already).

What the caller must have dropped: every `Dom`, `DomRoot`, `WeakRef`, `JsObject`, `Realm` and `Context` of the thread, or forgotten it, or have it owned by a value in the heap. A `Trusted` that is alive on any thread is fine: it holds no handle of the collector.

## 2. The crash, shown

`preck/js/tests/dom_teardown.rs`, `a_thread_that_ends_without_the_call_crashes_and_with_the_call_is_clean` (Linux only). A DOM struct has a field whose `Drop` calls `NOTES.with(..)`, a thread-local that has a destructor. The thread allocates the object (the heap's thread-local is made), then touches `NOTES` (made after it), then drops its handle and ends.

- **Without the call** the thread's last destructor to run, in the reverse order, is the heap's, after `NOTES` is gone. The `Drop` panics inside a thread-local destructor, and the process aborts with SIGABRT. This is a crash of the process that it happens in, so the test runs this test binary again, for one test of its own that does nothing unless an environment variable says what to do, and reads how the child ended: signal 6, with the message of the standard library about thread-local storage in its standard error, and the line that the thread body had finished printed and the line that it had ended not.
- **With the call** `shut_down_thread` frees the object while `NOTES` is alive, and the thread ends in order: exit status 0, both lines printed, one test passed.

The test is Linux only because it relies on the order in which the destructors of thread-locals run, which no platform promises and Linux has by the order of first use. It is a fact about the platform that the plan's remedy rests on, and the test is the evidence.

## 3. The count, and the leak on purpose

`the_count_names_the_type_of_a_leak_on_purpose`: probe check 14. A `Holder` has a field that its `Trace` does not report and that holds a `Dom<Leaked>`. The holder is dropped and collected; the target stays. The report says `live_objects: Some(1)`, `live_allocations: 1`, and (debug) `live_types` has `dom_teardown::Leaked`, count 1; its `Display` is `1 DOM object was still alive at the end of the thread, after the collection` and the line `  1 x dom_teardown::Leaked`. `shutdown()` then frees it, so the count after it is zero and the thread ends in order.

## 4. The guard

`Castable::is` on SpiderMonkey asserts, in debug builds, `runtime_is_alive()`, "a weird place for this check to live, but it should catch any attempts to interact with DOM objects from Drop implementations that run as a result of the runtime shutting down and finalizing all remaining objects". It is kept as it is, and the file is not touched. Two things test it:

- **Servo's own** (`preck/dom-check/tests/inheritance.rs`, `servos_guard_in_castable_is_is_still_there` and `servos_runtime_is_alive_flag_is_still_set_and_cleared`): `script_bindings` does not build on Boa before milestone 3, so the tests read the files and check that the assertion is in `Castable::is`, before its first use of the object, that the flag and `mark_runtime_dead` are there, and that `Runtime::drop` still calls it after the table of `Trusted` is emptied. A change made for Boa that removed the guard would not be noticed by a compiler or by any other test, since nothing builds the file here; this is what notices.
- **The Boa counterpart** (`dom_teardown.rs`): `Dom::downcast` asserts `thread_is_alive()` in debug builds, with the message "Attempting to interact with DOM objects after the thread has shut down."; the `Drop` of an object that the shutdown frees sees the thread as dead; after the call a downcast panics in a debug build (the heap itself can be used again, as `shutdown()` leaves it).

## 5. The helper, and the change to the earlier tests

Each test file of issues 8 to 13 had its own `on_a_thread_of_its_own` that ran a test on a thread, collected and asserted that the count was zero. They are now thin wrappers of one function, `js::dom::testing::on_a_thread_of_its_own`, which does the same and more: the test mode, so that a leak is named, and `shut_down_thread`, so that the thread ends as the real one will. This is a mechanical change: no test body was edited, and what each wrapper checked besides the count is still checked, from the report (wrappers in `dom_wrappers.rs`, allocations of the collector in `weak_refs.rs`, the table of `Trusted` in `dom_trusted.rs`). The files: `dom_handles.rs`, `dom_wrappers.rs`, `dom_cells.rs`, `weak_refs.rs`, `dom_trusted.rs` of `preck/js/tests`, and `cells.rs` and `inheritance.rs` of `preck/dom-check/tests` (issue 10's tests that make DOM objects). `dom_alignment.rs` makes none in its own process, and `derive.rs` makes none.

One consequence: every test of those files now ends with `shutdown()`, which is sound only if no handle of the thread is alive outside the heap, so a test that kept a handle in a thread-local of its own would now be undefined behaviour and not a failed count. None does.

## 6. The tests

`cargo test -p preck-js --no-default-features --features boa --test dom_teardown`.

| Test | What it covers |
| --- | --- |
| `a_thread_that_has_dropped_everything_ends_clean` | The report of a clean thread: all zero, no types. |
| `the_heap_is_empty_afterwards_and_can_be_used_again` | The object with no handle is freed by the call; no allocation is left; the heap works again. |
| `the_table_of_trusted_is_dropped_and_what_it_kept_is_freed` | A live `Trusted` is counted, its object is freed by the call, and `root()` panics afterwards. |
| `an_entry_that_only_waits_for_its_sweep_is_not_counted` | The sweep comes first. |
| `the_context_goes_with_its_worlds_and_what_they_hold` | A world's document is freed in the same call. |
| `a_new_thread_is_not_in_the_test_mode_and_the_helper_puts_it_there` | The mode. |
| `in_the_test_mode_a_leak_fails_and_names_its_type` | The message, and that the teardown was done before the panic. |
| `the_helper_fails_a_test_that_leaks_and_names_the_type` | The same through `testing::on_a_thread_of_its_own`. |
| `outside_the_test_mode_a_leak_is_reported_and_does_not_fail` | Production behaviour. |
| `the_count_names_the_type_of_a_leak_on_purpose` | Section 3. |
| `the_registry_counts_by_type_and_counts_down` | Debug only. |
| `a_thread_that_ends_without_the_call_crashes_and_with_the_call_is_clean` | Section 2, Linux only. |
| `the_thread_is_dead_to_the_drop_of_what_the_shutdown_frees` | The flag. |
| `a_debug_build_refuses_to_downcast_after_the_thread_has_shut_down` | The guard of Boa. |

The existing `a_thread_that_ends_with_an_object_alive_frees_it_in_order` of `dom_handles.rs` stays: it shows that the count is a number with no destructor, which the heap's teardown at the end of a thread writes to.

## 7. What is not here

- **A caller for script threads.** The threads of a dedicated worker (issue #1827), a shared worker (issue #1887) and a service worker (issue #1957) call `shut_down_thread` at their end, also when a panic ends them; a page's script thread does not yet, so there only the tests call it. `sweep_trusted` has its caller since issue #2609: a page's script thread calls it at each turn of its loop. The loops of the workers do not yet, so there an object whose last `Trusted` is gone waits for the next `Trusted::new`. The documentation says who calls it and in what order.
- **A release build's names.** Only a debug build names the types. A release build with `dom-live-count` can say that something leaked and how many, not what.
- **The wrappers' count in the test mode.** The test mode fails on DOM objects, which is the criterion; the number of wrappers is in the report, and `dom_wrappers.rs` checks it.
