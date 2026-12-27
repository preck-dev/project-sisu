<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Collecting at every allocation

- **Status:** landed with issue #147 (issue 15 of [milestone 2](milestone-2.md))
- **Builds on:** `collector-control` (the fork's topic: threshold, growth rule, counters, `shutdown`), [`teardown.md`](teardown.md), [`trial-checks.md`](trial-checks.md)

Milestone 2's check asks for the probe's 16 checks and the trial's checks "pass again in the mode that collects at every allocation". This is that mode, the way to switch it on for every test, and what the run found.

## The mode

A collector that runs when a threshold is passed finds a bug in the code above it only when the threshold is passed at the one place that the bug needs. A test can ask for a collection where its author thought of one. The mode asks at every place: with a threshold of 0 and the growth rule off, every allocation in the thread's heap runs a full collection first, so everything that nothing holds at that moment is freed at that moment. (Boa would otherwise raise the threshold again after a collection, as the growth rule says; that rule is what has to be off, and `collector-control` is what makes that possible. An allocation into an empty heap has nothing to collect, so the first allocation of a thread does not count.)

**The function.** `js::dom::collect_at_every_allocation(on)` switches the mode on or off for the calling thread, in any build. Off puts back the threshold and the rule that the thread had when it was switched on. `js::dom::collecting_at_every_allocation()` says whether it is on, and `without_collecting_at_every_allocation(f)` runs `f` outside it. The code is `preck/js/src/boa/dom/stress.rs`, which says what the mode finds, what it does not, and what it costs.

**The feature.** `gc-stress` of `preck-js` (handed on by the same feature of `preck-js-check`, `preck-dom-check` and `preck-dom-trial`) makes the mode the default of the tests: a thread that `js::dom::testing::on_a_thread_of_its_own` starts begins in it, and so does a thread that makes a `Runtime` (once its context is made: Boa's own set-up of tens of thousands of objects is not what the mode is for). Two kinds of test needed a change to be run in it (below, and the list that follows).

## How to run it

```sh
# The command of the issue: the tests of preck-js
cargo test -p preck-js --no-default-features --features boa,gc-stress

# The whole set, as the Linux job runs it
cargo test -p preck-js -p preck-js-check -p preck-dom-check -p preck-dom-trial --no-default-features --features boa,gc-stress
```

The second adds the packages that hold the other tests of the milestone: `preck-dom-check` (issues 10 and 11: the macros, the inheritance checks and the cells), `preck-dom-trial` (issue 16) and `preck-js-check` (the suite of #39, which has the tests of issues 5 and 6 for both engines). The tests of `preck-dom-check` that must not compile are left out under the feature, because their file is empty with it: they build programs with `rustc` against the crates as the normal command built them, and say nothing about the collector.

Every test program of those four packages is run in the mode, and the tests that make objects run in it, except those listed here as outside it. The tests of `preck-js` get the mode through `testing::on_a_thread_of_its_own`, or, where a test starts a thread of its own with `thread::spawn`, through a call of `js::dom::start_thread()` first in that thread (ten tests did not, and now do; the review found them by asserting the mode first in each). The tests of `preck-js-check` get it through the context that `Runtime::new` makes.

**Deliberately outside the mode:**

- the `compile_fail` programs of `preck-dom-check`: they build programs with `rustc` and run no collector (their file is empty with the feature);
- in the tests of `preck-js-check`, what is done before `Runtime::new` returns: the creation of the context, with its tens of thousands of objects, which the mode is not for. The thread enters the mode when the context is made;
- `dom_wrappers::raising_the_associated_memory_to_20_mib_makes_the_next_allocation_collect`: it is about Boa's own threshold, so it switches the mode off for its own duration (below);
- `thread::spawn(|| assert_eq!(live_objects(), Some(0)))` in `dom_handles` and the other threads that only read a count or a flag and make no object: the mode would change nothing there;
- `evaluate_script::deeply_nested_data_gives_an_error_and_the_process_goes_on`: it is ignored with the feature, because a collection at every allocation of 100,000 objects takes too long;
- `structured_clone::tests::deep_nesting_is_an_exception_in_both_directions` (`preck-js`): its thread does not enter the mode, because it writes and reads a million nested objects.

## The proof that the mode is on

`preck/js/tests/gc_stress.rs`, which runs in both modes and prints its numbers with `--nocapture`:

- after `N` allocations of `Dom::new` and `N` of `Gc::new` in the mode, the collector's own counter (`boa_gc::control::collections`) has gone up by `N` or more for each, which is what the issue asks for; out of the mode, `N` allocations run fewer than `N / 10` collections;
- an object that nothing holds is freed by the very next allocation, with no collection asked for, in the mode, and is not out of it;
- a thread of a test starts with threshold 0 and growth off if the build has the feature, and with Boa's rule if it has not;
- leaving the mode for a set-up and coming back puts the threshold and the rule back as they were.

The run is also its own evidence: with the feature on the same tests take about 11 times as long to run (the table below), and one test failed that had assumed Boa's rule (below that).

## Time

Measured on 12 December 2026 in the team's build container, debug build, tests only (compile time is separate). "Test time" is the sum of the times that the test programs print; "wall" is the whole `cargo test` command, with Cargo's own start.

| Package (tests) | Without the mode, test time | With the mode, test time | Without, wall | With, wall |
| --- | --- | --- | --- | --- |
| `preck-js` (141 tests in 13 programs) | 0.95 s | 6.85 s | 4 s | 10 s |
| `preck-js-check` (8) | 0.14 s | 4.42 s | 0 s | 5 s |
| `preck-dom-check` (27) | 0.00 s | 0.00 s | 1 s | 0 s |
| `preck-dom-trial` (8) | 0.04 s | 1.30 s | 0 s | 2 s |
| **All** | **1.1 s** | **12.6 s** | **5 s** | **17 s** |

So the mode costs a factor of about 11 in test time, and about 12 seconds of wall time in all. That is small enough for the Linux job: it has a step of its own, which compiles the four packages again for the new feature (Boa and Wasmtime do not change with it) and runs for under half a minute. It is not dropped, shortened or moved to a job of its own.

The cost grows with the size of the heap at each allocation, so a test with a large tree would pay more: the largest heap of these tests holds a few thousand objects (a Boa context and a small tree). Issue 17's trees of 100,000 and 1,000,000 nodes are not run in the mode and could not be.

## What it found

**No failure of the code under test, and two things found in the tests.** First, ten tests started a thread of their own with `thread::spawn` and made their objects there, outside the mode, so that they passed without being run in it; the review found them, and each now calls `js::dom::start_thread()` first in its thread (eight in `dom_teardown`, one in `dom_handles`, one in `dom_trusted`); they pass in the mode. Second, `dom_wrappers::raising_the_associated_memory_to_10_mib_makes_the_next_allocation_collect` says that, without the memory, an allocation does not collect, and that with it, the next one does. That is about Boa's own threshold; in the mode every allocation collects and the first half cannot be true. The test now switches the mode off for its own duration, with a comment saying why. Everything else passes in the mode, in every package listed above: no premature free, no crash, no panic of `Dom`'s debug assertions, and no object alive at the end of any test (the teardown count of issue 14 is zero in each).

## Two broken versions

A passing run that finds nothing is not believed until the mode has been run against code that is broken on purpose. Each of these was done in the build container's tree, one at a time, and put back; the last run of everything without a change passes:

| What was broken | Without the mode | With the mode |
| --- | --- | --- |
| **A trace that forgets a field**: a `Reflector` does not report the wrappers that it has in the other worlds (`#[unsafe_ignore_trace]` on `others`) | `trial` 1 of 8 and `dom_wrappers` 15 of 23 fail | the same |
| **A `Heap` that is not reported**: its `trace` and `trace_non_roots` hand nothing on | `trial` 8 of 8, `dom_wrappers` 19 of 23, `heap_in_the_collector` and `rooted_containers_in_the_collector` fail | the same |

Both fail tests, with the mode as without it. They would, and the module says why: on Boa a handle that the collector is not told about is a root, not a dangling pointer, so a forgotten trace shows as an object that is never freed, which the teardown count finds with or without the mode. The mode finds the other kind of bug, a value that is held without a handle across an allocation, and none of the code under test has one.

## Observation 1 of the plan's section 8

The plan's first observation of a wall (section 8, table, row 1) says that *the memory model cannot be made sound on Boa's collector*: that milestone 2's checks, the mode that collects at every allocation and the teardown count, cannot all pass without replacing the collector.

**On this evidence it is not true.** The model of `js::dom` (handles, wrappers in worlds, cells, weak references, `Trusted`, the orderly shutdown) and the trial's checks on a model of the DOM pass in the mode, and every test of them ends with no DOM object and no wrapper alive. What the evidence does not cover, and what the observation would still have to be tested against:

- the heaps are small (a few thousand objects), and the real pause figures are issue 17's;
- the structs are the model's and not Servo's `Node` (milestone 4);
- nothing here runs a page, a script thread under load, or two collectors (Boa's and Wasmtime's, risk R7);
- the new collector that Boa's project is building would change the premise of counting roots (milestone 2, section 4), and this result is about the present one.

## Where it is

`preck/js/src/boa/dom/stress.rs` (the function and the module's account), `teardown.rs` (`testing::on_a_thread_of_its_own` starts the mode), `rust.rs` (`Runtime::new` starts it), the feature in the four manifests, and `preck/js/tests/gc_stress.rs`. The step is in `.github/workflows/build-linux.yml` and the row in `docs/checks.md`.
