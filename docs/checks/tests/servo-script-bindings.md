<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tests of `servo-script-bindings`

The `cargo test` steps of this crate in the two build workflows, one row for each command, in alphabetical order of the command. The rules of these tables: [Tests of each crate](../../checks.md#tests-of-each-crate).

| Command | Runs on | What it is |
| --- | --- | --- |
| `cargo test -p servo-script-bindings --no-default-features --features boa,generator-tests` | Linux | The same test build and the same test with Boa. More [below](#cargo-test--p-servo-script-bindings---no-default-features---features-boagenerator-tests). |
| `cargo test -p servo-script-bindings --no-default-features --features boa,generator-tests,gc-stress` | Linux | The same, collecting at every allocation. More [below](#cargo-test--p-servo-script-bindings---no-default-features---features-boagenerator-testsgc-stress). |
| `cargo test -p servo-script-bindings --no-default-features --features spidermonkey,generator-tests` | Linux | The tests of generated glue. More [below](#cargo-test--p-servo-script-bindings---no-default-features---features-spidermonkeygenerator-tests). |

## `cargo test -p servo-script-bindings --no-default-features --features spidermonkey,generator-tests`

The tests of generated glue (issue #301, milestone 3 of the Boa plan, [`design/boa-swap/milestone-3.md`](../../design/boa-swap/milestone-3.md), issue 7), with SpiderMonkey: `servo-script-bindings` built with the feature `generator-tests`, which makes `build.rs` read the small set of WebIDL files (`codegen/tests/webidls/`, which the generator's own tests use, and `tests/webidls/`, the 13 interfaces that the crate's own code names, each as small as the crate allows) and `tests/Bindings.conf` instead of the 589 files of `webidls/`.
`components/script_bindings/tests/generator_tests/` has the test `DomTypes` (DOM structs written with `#[dom_struct]`, in `tests/generator_tests/dom.rs`, `helpers.rs` and `methods.rs`: they do nothing, and say so when a test calls them) and a harness (`harness.rs`) that starts a runtime with a global, runs script in it and ends the thread.
The first test proves the harness: the runtime, the global (with a world on Boa and the interface objects of the set under SpiderMonkey), script and the errors that script throws.
The harness is written in SpiderMonkey's own names, which `js` has on Boa too, so the same assertions run under both engines.
With the feature off, nothing changes.

## `cargo test -p servo-script-bindings --no-default-features --features boa,generator-tests`

The same test build and the same test with Boa. Boa is the crate's default ([#2209](https://github.com/preck-dev/project-sisu/issues/2209)); the command turns the default features off all the same and names its engine.
The test `DomTypes` is built on both engines: the concrete `Wrap` of each interface (issue 9), `js::typedarray` (issue 19) and `DomObjectIteratorWrap::ITER_WRAP` (issue 21) were the last pieces that it needed on Boa, so `tests/generator_tests/main.rs` has no `// not yet ported: issue 21` marker left, and `design/boa-swap/measure/stub_count.py` counts none.
The harness gives the page's global a world on Boa (`PAGE_WORLD`, `js::dom::install_world`) that is exposed as a window (`js::dom::set_world_exposure`), and defines the generated interface objects on it under SpiderMonkey (`typeof EventTarget === 'function'`);
on Boa `with_page` does not define them (`with_window_page`, issue 21, does: its global is made by the generated `Wrap` of `Window` and every interface of the set is defined from the generated `InterfaceObjectMap`, and `iterables.rs` runs in it, see `design/boa-swap/script-bindings-iterable.md`), so `interface_objects.rs` (issue 10) defines the interfaces that it needs with the hand-written text of the generated `DefineDOMInterface`, over the library's own functions, and `constructors.rs` (issue 11) adds the hand-written text of the generated constructors, the legacy factory function and the HTML constructor (with a test double for the custom element registry).
Since issue 6 of milestone 4 (`design/boa-swap/global-interfaces.md`, "Known limits for milestone 6e") `window_proxy.rs` tests the `WindowProxy` of a window on Boa: the plain object that is the `this` of the window's realm and points at the window, a second window's own, navigation replacing the target, and the realms (a worker's, the runtime's) that have none. It also tests that the realm of a `Location` is entered, and the object converted, only from a realm that may reach its window.

## `cargo test -p servo-script-bindings --no-default-features --features boa,generator-tests,gc-stress`

The same, in the mode that collects at every allocation (the feature `gc-stress` of `preck-js`, [`design/boa-swap/gc-stress.md`](../../design/boa-swap/gc-stress.md)): the test's thread starts with a threshold of 0 and the growth rule off.
Every test of generated glue ends with the thread's orderly shutdown and the count of live DOM objects (`js::dom::testing::on_a_thread_of_its_own`);
a count above zero fails the test.
