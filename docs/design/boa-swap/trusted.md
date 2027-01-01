<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# `js::dom::Trusted<T>`

- **Issue:** [#145](https://github.com/Preckster/project-sisu/issues/145), issue 13 of [milestone 2](milestone-2.md)
- **Code:** `preck/js/src/boa/dom/trusted.rs`, `preck/js/tests/dom_trusted.rs` (the tests)
- **Builds on:** [the handles](dom-handles.md) (#140); Servo's `components/script_bindings/refcounted.rs`
- **Date:** 11 December 2026

A reference that may cross threads and keeps its object alive (79 uses in 36 files of Servo), on a collector that has no callback before a collection.

## In brief

| Question | Answer |
| --- | --- |
| What does the design keep? | A table on the owning thread, keyed on the object's address; a `Trusted<T>` holds an `Arc` to a count; the count decides. `new`, `root`, `Clone`, `Send`, as in Servo. |
| What is different? | The table holds **strong handles** (a `DomRoot` each) and the collector does not walk it. The table is in a thread-local, outside the heap, so each handle is a root. On SpiderMonkey the entries are weak counts and a callback before each collection traces them and prunes the dead ones. |
| Who drops a handle? | Only the owning thread, in a **sweep**. A handle is not `Send`, so it cannot be dropped anywhere else. |
| How does the owner learn that a count is zero? | The last `Trusted` to go (the `Drop` of the counted part, on any thread) puts the entry's key on the owner's list and sets a flag. The sweep reads the flag first, so a sweep with nothing to do is one atomic read. |
| When does a sweep run? | At each `Trusted::new`, and where a page's script thread (since issue #2609) or a worker's thread (since issue #2624) calls `js::dom::sweep_trusted()`: once per turn of the event loop, before the turn's tasks. Before that nobody called it, and a page that was left could stay in memory until the next `Trusted::new`. In the same place they prune the promises whose `TrustedPromise` another thread has dropped; before, those waited until their table was full or a page was closed. |
| When is the object freed? | By the first collection after the sweep that follows the last drop. Not by the drop itself. A test shows each step. |
| What does `root()` do on another thread? | Panics, as `script_bindings/refcounted.rs:110-115` asserts. The thread is named by a number from a counter, not by the address of its thread-local, which a later thread may reuse. |
| What is empty after `shutdown`? | The table, if the thread calls `js::dom::destruct_trusted()` first. `js::dom::shut_down_thread` ([`teardown.md`](teardown.md), issue 14) does that as a step of the thread's shutdown. |

## 1. What is offered

| `js::dom` | Servo | What is different |
| --- | --- | --- |
| `Trusted::new(&T)` | `Trusted::new` | Sweeps first. |
| `Trusted::root()` | `Trusted::root` | Also panics for a `Trusted` made before `destruct_trusted`, whose object is no longer kept. |
| `Clone`, `Send`, `Debug` | the same | `Trusted<T>` is not `Sync`, as in Servo. |
| `Trace` (reports nothing) | `JSTraceable` (does nothing) | A `Trusted` can be a field of a DOM struct; its handle is in the table, not in the field. |
| `sweep_trusted() -> usize` | none (the callback) | The function that the script thread calls. Returns how many entries it dropped. |
| `trusted_entries() -> usize` | none | The size of the table, for tests and for the count at the end of a thread. |
| `destruct_trusted()` | `LiveDOMReferences::destruct` | Also ends the life of the `Trusted` that exist. |

`TrustedPromise` (`script/dom/bindings/refcounted.rs`) is in the `script` crate and keeps SpiderMonkey's `Heap<*mut JSObject>`; it follows with the promise (milestone 3).

## 2. Races, and why none of them loses an object

A `Trusted` can be dropped on any thread while the owner sweeps or makes a new `Trusted` to the same object. The rules that make this safe:

1. The key is put on the list **after** the count has reached zero, never before. A sweep that did not see the key sees it at the next one.
2. A sweep drops an entry only if its count is zero when it looks (`Weak::strong_count`, not `upgrade`, which could make a pointer that is the last and tell the owner a second time). A key that arrives for an entry that has a count again, because a new `Trusted` took it back, drops nothing.
3. `Trusted::new` that finds an entry whose count is zero and whose key has not arrived yet makes a new counted pointer in the same entry. The handle is the one that is there, so the object was never without a root.
4. Handles are dropped after the table is let go of, so that nothing a drop does can find it borrowed.

## 3. The end of a thread

The thread-local that holds the table is a `ManuallyDrop`: when the thread ends it does not give the handles back. That would happen among the thread's other destructors, in no promised order, possibly after the heap has been freed (the crash of the plan, 4.1). The heap's own teardown frees every object whatever its roots; a handle that was never given back is only a count that nobody reads. The orderly way is `destruct_trusted`, which empties the table at a point the thread chooses.

## 4. The tests

`cargo test -p preck-js --no-default-features --features boa --test dom_trusted`. Boa only: `Trusted` of SpiderMonkey is `script_bindings`'. Each test runs on a thread of its own, starts other threads inside, and ends by checking that its table is empty and no DOM object is alive.

| Test | What it covers |
| --- | --- |
| `an_object_held_by_a_trusted_on_another_thread_survives_collections` | A `Trusted` held on another thread: five rounds of sweep and collection on the owner free nothing; after the other thread drops it, one collection before the sweep frees nothing, and the sweep and the next collection free the object. |
| `a_trusted_that_comes_back_still_roots_the_object` | A `Trusted` that goes to another thread and returns roots the same object. |
| `the_last_trusted_dropped_on_another_thread_frees_the_object_within_one_sweep` | The sweep of `Trusted::new` is one of the sweeps; a clone still held keeps the object. |
| `root_on_the_wrong_thread_panics`, `root_on_a_thread_that_owns_nothing_panics` | The assertion of `refcounted.rs:110-115`; the object is unharmed. |
| `the_table_is_empty_after_destruct` | The table is empty, the objects are freed, a `Trusted` from before cannot be rooted, and the table works again afterwards. |
| `clones_on_several_threads_keep_the_object_until_the_last_one_goes` | The count decides, across four threads. |
| `a_new_trusted_after_the_last_was_dropped_elsewhere_keeps_the_object` | Rule 3 as far as it can be reached on purpose. |
| `the_owner_dropping_the_last_trusted_is_swept_like_any_other` | The owner's own drop takes the same path. |
| `a_trusted_to_the_parent_and_one_to_the_child_share_an_entry` | One entry and one count for the object, under both types. |
| `a_thread_that_ends_with_entries_in_its_table_ends_in_order` | Section 3. |
| `trusted_is_send_and_not_sync` | At compile time. |
| `the_threads_drop_and_the_owner_sweeps_and_collects` | Four workers clone, drop and return `Trusted` for 150 objects while the owner sweeps and collects: nothing that a `Trusted` is held for is freed, everything is freed at the end. |
| `the_owner_replaces_its_trusted_while_other_threads_drop_the_old_ones` | The owner gives its only `Trusted` to a worker to drop and makes a new one at once, 3,000 times: the closest that a test can come to rule 3, because the window is a few instructions wide. |

The last two are the ones that depend on how threads happen to be scheduled. The pull request says how many times they were run.
