<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tests of `script_tests`

The `cargo test` steps of this crate in the two build workflows, one row for each command, in alphabetical order of the command. The rules of these tables: [Tests of each crate](../../checks.md#tests-of-each-crate).

| Command | Runs on | What it is |
| --- | --- | --- |
| `cargo test -p script_tests --no-default-features --features boa,gc-stress` | Linux | The generated glue of the real interfaces runs. More [below](#cargo-test--p-script_tests---no-default-features---features-boagc-stress). |

## `cargo test -p script_tests --no-default-features --features boa,gc-stress`

The generated glue of the real interfaces runs (issue 18 of milestone 4, issue #447, [`design/boa-swap/milestone-4-glue.md`](../../design/boa-swap/milestone-4-glue.md)): the tests of `tests/unit/script/glue.rs` make a real `Window` for `about:blank` in a script thread of their own (`script::test::real_window`: the `ScriptThread`, `Window`, `WindowProxy` and `Document` that a page load makes, with the real layout and image cache and every interface object of the real `DomTypeHolder` defined in the realm), evaluate JavaScript in the window's realm, and call the getters, setters and methods that the generator wrote: `Node.appendChild`, `Element.setAttribute`, `Document.createElement`, a `DOMTokenList` read by index, an event dispatched from script and one fired by the browser with its `isTrusted`, and a page that holds many nodes, listeners and shadow roots.
Each test ends with the script thread told to exit, as the constellation tells it, every handle dropped, and the thread's collector emptied;
it **fails if one DOM object is still alive**, and a failing test is reported with the script's message and still ends its thread in order (the thread's own abort would hide it).
With `gc-stress` the collector collects at every allocation in what the test does;
the set-up (a script thread and a page load, hundreds of thousands of allocations) is not under it (`SCRIPT_TEST_STRESS_SETUP=1` leaves it on).
**Only the tests of `glue.rs`, `isolated_worlds.rs` and `size_of.rs` run:** `./mach test-unit` runs the other tests of the crate.
`isolated_worlds.rs` runs scripts in a second world beside such a page ([`design/extensions.md`](../../design/extensions.md), step A1). Its tests in `leaks` are expected to fail: each states a rule that a later step makes true.
`size_of.rs` holds the size of each DOM struct on both engines, and this is the step that compares Boa's (issue #848).
It is a step of the Linux job's part `servoshell on Boa` (since issue #477;
in the workflow file after the preck-shell page tests and before the tests of the generated glue), runs `cargo test --locked -p script_tests --no-default-features --features boa,gc-stress -- glue:: isolated_worlds:: size_of::` (the row is the command without `--locked` and without what follows `--`, as `etc/ci/check_checks_doc.py` compares them), and prints the seconds that its build and its tests take together (260 to 401 s, about 4 to 7 minutes, on the GitHub runner in three runs of the pull request, 401 s in the one with `sccache` off;
about 2 minutes 20 seconds in the team's build container, which has the engine's crates warm: 126 to 139 s of build and 3 to 6 s of tests).
Its compiles (some 600: `boa_engine`, `stylo`, `webrender`, `script`, `layout`) go into the part's [own store](../../checks.md#the-parts-own-stores-issue-592).
The times above are from before the store, without `sccache`.
`./mach test-unit` runs these tests too, on Linux and Windows, without `gc-stress`.
The time and bytes of defining every interface of the real realm are measured by `cargo run --release -p script_tests --no-default-features --features boa,dom-live-count --example define_interfaces_real` (not a check;
the figures are in the document).
