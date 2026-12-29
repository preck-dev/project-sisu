<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tests of `preck-js`

The `cargo test` steps of this crate in the two build workflows, one row for each command, in alphabetical order of the command. The rules of these tables: [Tests of each crate](../../checks.md#tests-of-each-crate).

| Command | Runs on | What it is |
| --- | --- | --- |
| `cargo test -p preck-js --no-default-features --features boa` | Linux | The check that nothing in a content process maps executable memory ([below](../build/linux.md#no-new-machine-code)). It exists on Linux only, because on Windows it would only skip, so the Windows job does not run it. The job runs it with `--nocapture`, and the row for `cargo test -p preck-js -p preck-js-check --no-default-features --features boa` runs it too, without `--nocapture`; this one is the run that prints the kernel and every check in the log. |
| `cargo test -p preck-js --no-default-features --features boa --test wasm_limits` | Windows | What a page may make `WebAssembly` take on Boa (issues #1953 and #1990, [milestone 8](../../design/boa-swap/milestone-8.md), section 7). On Linux the other rows with `boa` run the same file. |
| `cargo test -p preck-js -p preck-js-check -p preck-dom-check --no-default-features --features boa` | Linux | JavaScript engine tests, issue #39, with the stand-in on Boa (`design/boa-swap/stand-in-slice-1.md`): the same test source as the row for `cargo test -p preck-js-check -p preck-dom-check --no-default-features --features spidermonkey`, built and run once with SpiderMonkey and once with the stand-in on Boa. More [below](#cargo-test--p-preck-js--p-preck-js-check--p-preck-dom-check---no-default-features---features-boa). |
| `cargo test -p preck-js -p preck-js-check -p preck-dom-check -p preck-dom-trial --no-default-features --features boa,gc-stress` | Linux | The tests of the row above and the trial's checks, collecting at every allocation. More [below](#cargo-test--p-preck-js--p-preck-js-check--p-preck-dom-check--p-preck-dom-trial---no-default-features---features-boagc-stress). |
| `cargo test -p preck-js-check -p preck-dom-check --no-default-features --features spidermonkey` | Linux | JavaScript engine tests, issue #39, and the model of the DOM structs, issue #142, with SpiderMonkey: the same test source as the row for `cargo test -p preck-js -p preck-js-check -p preck-dom-check --no-default-features --features boa`. Both builds must pass. The packages and features of both commands are repeated in `preck/dom-check/tests/compile_fail.rs` (`OUTER`); change them together. The doc tests of `preck-js-check` (`borrow_rules`, issue 19) run in it as well. `./mach test-unit` covers none of them. They run on Linux only for now; the Windows job does not build Boa. |

## `cargo test -p preck-js -p preck-js-check -p preck-dom-check --no-default-features --features boa`

JavaScript engine tests, issue #39, with the stand-in on Boa (`design/boa-swap/stand-in-slice-1.md`): the same test source as the row for `cargo test -p preck-js-check -p preck-dom-check --no-default-features --features spidermonkey`, built and run once with SpiderMonkey and once with the stand-in on Boa.
Both builds must pass.
`preck-dom-check` (issue #142, [`design/boa-swap/dom-structs.md`](../../design/boa-swap/dom-structs.md)) is the model of four DOM structs written with the real `#[dom_struct]` and `#[derive(JSTraceable)]`: what the derive reports and in which order, the `#[no_trace]` and alignment checks that must not compile, and on Boa the probe's inheritance checks.
Since #143 ([`design/boa-swap/dom-cells.md`](../../design/boa-swap/dom-cells.md)) it also holds the tests of `MutNullableDom`, `DomRefCell` and `UnrootedDom` (the last with programs that must not compile).
Since issue 19 ([`design/boa-swap/script-bindings-buffer-sources.md`](../../design/boa-swap/script-bindings-buffer-sources.md)) the doc tests of `preck-js-check` run in the same command: `borrow_rules` holds the programs that must and must not compile for the rule that a slice of a buffer lives as long as a `&NoGC`.
`./mach test-unit` covers none of them.
They run on Linux only for now;
the Windows job does not build Boa.

## `cargo test -p preck-js -p preck-js-check -p preck-dom-check -p preck-dom-trial --no-default-features --features boa,gc-stress`

The tests of the command before this one, and the trial's checks (`preck-dom-trial`, issue #148), run in the mode that collects at every allocation (issue #147, [`design/boa-swap/gc-stress.md`](../../design/boa-swap/gc-stress.md)): with the feature `gc-stress` the thread of each test starts with a threshold of 0 and the growth rule off (the few tests outside it are listed in the document), so every allocation runs a full collection first.
About 17 seconds of wall time to run, against 5 for the same tests without it;
the cost on top of the command before this one is compiling the four packages again for the new feature (not Boa, whose features do not change).
The tests of `preck-dom-check` that must not compile are left out under the feature, because their file is empty with it.
The command of the issue, which runs the tests of `preck-js` alone, is `cargo test -p preck-js --no-default-features --features boa,gc-stress`.
They run on Linux only for now;
the Windows job does not build Boa.
