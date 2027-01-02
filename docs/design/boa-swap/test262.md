<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Test262 on our Boa: the first run

- **Date:** 9 December 2026
- **Issue:** [#38](https://github.com/Preckster/project-sisu/issues/38)
- **Builds on:** [the plan for replacing SpiderMonkey with Boa](../boa-swap.md), section 6 (issue 5 of milestone 1), and [decision record 0003](../../decisions/0003-boa-and-wasmtime.md), sections 2 and 6

Test262 is the JavaScript language's own conformance suite. This document records what the pinned Boa passes on it, with the features we build it with, before we change anything. The figures are the baseline for every change to our Boa: after each one, the run is repeated with the command in [section 2](#2-the-command) and compared with the totals in [section 3](#3-the-totals).

**In short.** With the features of decision record 0003, our Boa passes **43,759 of 53,578** tests, fails 8,038, ignores 1,781 and panics on none. With Boa's own features, the same code reproduces Boa's published figures for 0.22.0 exactly (51,225 passed, 572 failed). The 7,466 tests between the two are `Temporal`, `Intl` and Boa's `experimental` features, which our build leaves out on purpose. Switching `annex-b` off costs 844 more tests.

## 1. What was run

| | |
| --- | --- |
| Boa | 0.22.0, tag `v0.22`, commit `337a3668a0dc86dd401ea20906e782249a64a228`, the pin of decision record 0003. The script refuses to run at any other commit. |
| Test262 | commit `d86b2294eb0a17eaa281ff12c73c473ec864c72f`, the one Boa's `test262_config.toml` names. Boa's tester fetches it itself. |
| Tester | Boa's own, `boa_tester` (`tests/tester`), from the same commit, with Boa's own settings file (`test262_config.toml`). It runs every test of Test262's `test/` directory. |
| Dependencies | The versions in Boa's own `Cargo.lock` (`--locked`). |
| Toolchain | Rust 1.99.1, the one `rust-toolchain.toml` of this repository pins and the one the browser is built with; release profile, 8 build jobs. Boa's `rust-version` is 1.91. **The toolchain changes one result**, see [section 4](#4-compared-with-boas-published-figures). |
| Machine | Linux on x86-64, 8 cores and 12 GB of memory, with nothing else building or testing at the same time. The tester uses all 8 cores. |

**It was run on upstream Boa at the tag, not on our fork,** because the fork does not exist yet (decision record 0003, [question 1](../../decisions/0003-boa-and-wasmtime.md#8-questions-for-the-owner)). It is the same code as the first commit of the fork would have: the only change the fork starts with, the topic `icu-range`, widens the version requirements of seventeen ICU4X crates in Boa's root `Cargo.toml` and changes no source file. Two things are not covered by that argument, and are why the run has to be repeated on the fork as soon as it exists ([section 6](#6-repeating-the-run)):

- With the widened range, Cargo picks ICU4X 2.1, the line SpiderMonkey pins, where this run used Boa's own lock file with ICU4X 2.3. With our features (`intl` and `temporal` off) the only ICU4X crate Boa uses is `icu_normalizer`, so the effect should be small, but it has not been measured.
- The fork's first commit removes Boa's `.github/` directory. That cannot change a test result.

## 2. The command

From a checkout of this repository, with `git` and the Rust toolchain that `rust-toolchain.toml` names:

```sh
bash docs/design/boa-swap/measure/run_test262.sh <work directory> <variant>
```

`<variant>` is one of the four in the tables below: `published`, `published-no-annex-b`, `ours` or `ours-no-annex-b` (and, since issue #516, `ours-intl`: [section 8](#8-with-intl-on-issue-516)). The script clones Boa at the pin into the work directory (read-only; it never contacts Boa's project in any other way), lets Boa's tester clone Test262, builds the tester in release mode, runs it and prints the totals and the times. It installs nothing and writes nothing outside the work directory. `BOA_REPOSITORY` points it at our fork once there is one. The results of each variant are in `<work directory>/results-<variant>/latest.json` and the tester's output in `<work directory>/results-<variant>.log`.

What it runs, in Boa's own terms:

| Variant | Extra arguments to `cargo build --locked --release -p boa_tester` | What is switched on in `boa_engine` |
| --- | --- | --- |
| `published` | none | `annex-b`, `experimental`, `float16`, `intl`, `intl_bundled`, `temporal`, `xsum` (and `either`, which only the runtime's `fetch` uses). This is what Boa's CI runs (`cargo run --release --bin boa_tester -- run -v -o <directory>`). |
| `published-no-annex-b` | `--no-default-features --features boa_engine/intl_bundled,boa_engine/experimental` | the same without `annex-b` |
| `ours` | `--no-default-features --features annex-b,boa_engine/xsum` | `annex-b`, `float16`, `xsum`: exactly the features of record 0003, section 6 |
| `ours-no-annex-b` | `--no-default-features --features boa_engine/xsum` | `float16`, `xsum` |

Then `target/release/boa_tester run -v -o <results directory>`, which is the whole of Test262 and writes `latest.json` with a result for every test. Two runs can be compared test by test with `boa_tester compare <old latest.json> <new latest.json>`.

**Two things about the features of Boa's tester, and what the script does about them.**

1. The tester's own default features are `intl_bundled`, `experimental` and `annex-b`. Its dependency `boa_runtime` has default features of its own, and they switch on `temporal`, `xsum` and `float16` in the engine. So the figures Boa publishes include `Temporal`, which our build cannot have.
2. Switching the tester's features off is therefore not enough to get our feature set. For the two `ours` variants the script changes one line of Boa's root `Cargo.toml` (adding `default-features = false` to the workspace entry of `boa_runtime`) before it builds. It is a change to a manifest only, no source file is touched, and it is made in the work directory's own clone. The `published` variants are built with the file as Boa has it. `cargo tree -e features -i boa_engine`, run for each variant, shows exactly the features in the table above and no others.

## 3. The totals

Run on 9 December 2026 with Rust 1.99.1. A test is "ignored" when Boa's settings file lists it or one of its features. "Conformance" is the tester's own figure: passed divided by all tests, ignored ones included.

| Run | Tests | Passed | Ignored | Failed | Panics | Conformance | Test run | Build |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Boa's published figures for 0.22.0 | 53,578 | 51,225 | 1,781 | 572 | 0 | 95.61% | | |
| `published` | 53,578 | 51,225 | 1,781 | 572 | 0 | 95.61% | 80 s | 135 s |
| `published-no-annex-b` | 53,578 | 50,380 | 1,781 | 1,417 | 0 | 94.03% | 83 s | 127 s |
| **`ours`** | **53,578** | **43,759** | **1,781** | **8,038** | **0** | 81.67% | 87 s | 113 s |
| `ours` again | 53,578 | 43,759 | 1,781 | 8,038 | 0 | 81.67% | 72 s | |
| `ours-no-annex-b` | 53,578 | 42,915 | 1,781 | 8,882 | 0 | 80.10% | 73 s | 102 s |

The four variants were run one after another in one work directory, in the order `ours`, `ours-no-annex-b`, `published`, `published-no-annex-b`, `ours`. Each build recompiled the engine and the tester (the first, of `ours`, also the crates they need). The first test run of a work directory also clones Test262, which is inside the 87 s. **Start to finish, a run of one variant in an empty work directory is about 3 and a half minutes** (the first build, 113 s, and test run, 87 s, above, and the two clones). The test run alone is 70 to 90 s.

## 4. Compared with Boa's published figures

Boa publishes its results per release in its data repository (`test262/refs/tags/v0.22/` there, for the same Test262 commit): 53,578 tests, 51,225 passed, 1,781 ignored, 572 failed, 0 panics.

**The `published` run matches in every figure,** and also in every suite: I compared its `latest.json` with the published one directory by directory, down to each test's result, and found no difference. This is the evidence that the tester, the settings, Test262 and the build here are the ones Boa's figures come from.

**One thing has to be fixed for that to hold: the Rust toolchain.** The first full run used Rust 1.100.1 (the newest stable release on the day, from 25 November 2026) and gave 51,224 passed and 573 failed for `published`, and 43,758 and 8,039 for `ours`. The one test that differed is `test/staging/sm/String/string-upper-lower-mapping.js`: it stops on an assertion that compares the case mapping of one character (`"꟝"` against `"ɷ"`). Boa's `toLowerCase` and `toUpperCase` use the `cow-utils` crate, whose `cow_to_lowercase` and `cow_to_uppercase` are copy-on-write versions of the standard library's `str::to_lowercase` and `str::to_uppercase`, so the Unicode tables come with the toolchain and not with Boa. With Rust 1.99.1 the test passes, and so does everything else Boa passes. I checked it both ways: a build of `published` with 1.99.1 gave 51,225 and 572 straight away, and the failing test on its own passes with 1.99.1 and fails with 1.100.1. Every figure in section 3 is therefore from 1.99.1, which is also the toolchain the browser is built with. A move to another toolchain can change this test again; the script prints the toolchain it used.

## 5. What our features cost, and the effect of `annex-b`

### 5.1 `ours` against `published`

`ours` passes 7,466 tests fewer than `published` (43,759 against 51,225). I compared the two `latest.json` files test by test: 7,469 tests that pass in `published` fail in `ours`, and three that fail pass. Nothing else changed, the ignored tests are the same 1,781, and nothing panics. The 7,469 fall into three groups, all of them features that decision record 0003 switches off on purpose:

| Group | Tests that pass in `published` and fail in `ours` | Why |
| --- | ---: | --- |
| `Temporal`: `built-ins/Temporal` (4,601), the `Temporal` tests under `intl402` (1,924), and 11 more elsewhere (`Date.prototype.toTemporalInstant`, `staging/Temporal`) | 6,536 | `temporal` is off ([record 0003, section 6](../../decisions/0003-boa-and-wasmtime.md#6-cargo-features)), so there is no `Temporal` object. None of the 4,603 tests in `built-ins/Temporal` passes. |
| `Intl`: the rest of `intl402` (674), and four tests of `toLocaleString` and `localeCompare` that pass with `Intl` and fail without it | 678 | `intl` and `intl_bundled` are off, so there is no `Intl` object. Of the 3,357 tests of `intl402`, 26 pass and 342 are ignored. |
| Behind Boa's `experimental` feature: `Array.fromAsync` (95), `Promise.allKeyed` and `Promise.allSettledKeyed` (87), `ArrayBuffer.prototype.transfer`, `transferToFixedLength` and `detached` (55), `Error.isError` (13), `Atomics.pause` (5) | 255 | `experimental` is off. These are in the standard or close to it; a later decision may switch some on. Since pin 4045f18a `Array.fromAsync`, `Error.isError` and `Atomics.pause` are on (a page has no `Atomics` at all). |

The three tests that fail in `published` and pass in `ours` are `staging/sm/extensions/quote-string-for-nul-character`, `staging/sm/Proxy/revoked-get-function-realm-typeerror` and `staging/sm/String/internalUsage`. They are Mozilla's tests, in the `staging` directory, and each fails in `published` with an assertion about a different error or value (for example "Expected a RangeError but got a TypeError"). I have not looked for the cause beyond that: they pass once `intl`, `temporal` and `experimental` are off, which is our configuration.

The `language` directory, which is the core of the language, is the same in the two runs: 23,087 of 23,724 pass, 582 are ignored and 55 fail. So is `annexB` (1,040 of 1,086). The whole difference is in `built-ins`, `intl402` and `staging`.

**For the plan's milestone 1, the figure that matters is 43,759:** a change to our Boa must not lower it, and must not turn any test that passes now into one that fails. The plan's own wording (section 4.9, "still passes what Boa 0.22.0 passes (51,225 tests)") refers to Boa's published figure, which includes `Temporal`, `Intl` and the experimental tests. The 51,225 cannot be reached with our features, and the plan should say 43,759 until `Intl` or `Temporal` can be switched on (record 0003, section 6, "What the `intl` and `temporal` rows leave open"). This pull request does not change the plan.

### 5.2 `annex-b` on and off

| | `annex-b` on | `annex-b` off | Difference |
| --- | ---: | ---: | ---: |
| Boa's published features (`published`) | 51,225 passed, 572 failed | 50,380 passed, 1,417 failed | 845 fewer pass |
| Our features (`ours`) | 43,759 passed, 8,038 failed | 42,915 passed, 8,882 failed | 844 fewer pass |

Switching `annex-b` off only turns passes into failures: no test starts to pass, nothing is ignored differently and nothing panics. The 844 tests are the same in both feature sets, plus one `Temporal` test under `intl402` in the first. They are:

| Directory | Tests that fail without `annex-b` |
| --- | ---: |
| `annexB/language` (`eval-code` 386, `global-code` 123, `function-code` 122, `statements` 10, `expressions` 8, `comments` 5) | 654 |
| `annexB/built-ins` (`String` 105, `RegExp` 23, `unescape` 19, `escape` 16, `Function` 5, and one each of `Array`, `Object` and `TypedArrayConstructors`) | 171 |
| `staging/sm` (`RegExp` 5, `lexical-environment` 5, `Function` 3, `syntax` 2 and one each of four more) | 19 |

With `annex-b` on, 1,040 of the 1,086 tests of `annexB` pass; with it off, 215 do. That is 825 of the 844; the other 19 are tests from Mozilla's collection in `staging/sm` that use the same features. These are the old rules for functions in blocks, `escape` and `unescape`, `substr` and the other `String.prototype` methods with HTML in their names, HTML-like comments and a few `RegExp` rules, which record 0003 gives as the reason pages depend on `annex-b`. The browser needs it, so **the baseline is the `ours` row with `annex-b` on.**

## 6. Repeating the run

After every change to our Boa, and for the first time as soon as the fork exists (with `BOA_REPOSITORY` set to it), run:

```sh
bash docs/design/boa-swap/measure/run_test262.sh <work directory> ours
```

It takes about 3 and a half minutes on 8 cores from nothing (section 3), and under 3 minutes in a work directory that has built before: Cargo compiles only what changed and the tests take about 80 s. That is short enough to run before every pull request that touches the fork, and the pull request gives the totals. Compare them with the `ours` row above and, for a finer comparison, `boa_tester compare` the new `latest.json` with the one from the baseline. Run `ours-no-annex-b` only when `annex-b` itself is in question. Run `published` after a move to a new Boa release, to check the tester against the figures Boa publishes for that release.

A move of the pin to a release that changes Test262's commit, or of the toolchain, can change every figure in this document; the baseline is then taken again, and the pull request that moves the pin says so.

## 7. What was not done

- The run on the fork: it does not exist yet.
- Boa's own unit tests (`cargo test --workspace`), which the pull requests of the fork are also to report (record 0003, section 2).
- A run on ICU4X 2.1, the line the widened range will select, because that needs the fork.

## 8. With `Intl` on (issue #516)

Our Boa has `Intl` since issue [#516](https://github.com/Preckster/project-sisu/issues/516) (decision record 0003, [section 10](../../decisions/0003-boa-and-wasmtime.md#10-how-the-boa-build-gets-intl-issue-516-21-december-2026)): the fork is on ICU4X 2.1, the line that SpiderMonkey pins, and Test262 was run on it, on 21 December 2026 with Rust 1.99.1, in the build container, with the variants of section 2 (the fork's own `Cargo.lock`, `--locked`) and a new one, `ours-intl`: `ours` with `boa_engine/intl_bundled`.

| Run | Passed | Failed | Ignored | Panics |
| --- | ---: | ---: | ---: | ---: |
| `preck-0.22` at `fcbfdc6b`, `ours` (after the four topics of issue #495) | 43,760 | 8,037 | 1,781 | 0 |
| the topic `intl`, `ours` | 43,760 | 8,037 | 1,781 | 0 |
| the topic `intl`, **`ours-intl`** | **44,434** | 7,363 | 1,781 | 0 |

`ours` is the same before and after the topic, test by test (`boa_tester compare` finds no difference). Between `ours` and `ours-intl`, 677 tests start to pass and 3 stop: `intl402` goes from 26 to 699 of 3,357 (342 ignored); four tests outside it start to pass (`built-ins/Array/prototype/toLocaleString/invoke-element-tolocalestring`, `built-ins/String/prototype/localeCompare/15.5.4.9_CE`, and `staging/sm/Array/toLocaleString-nointl` and `staging/sm/TypedArray/toLocaleString-nointl`); and three of `staging/sm` stop, the three that section 5.1 found failing in Boa's published run, because they run only where `Intl` exists and then use what Boa's `Intl` lacks (`staging/sm/String/internalUsage`: the numeric date with the full year; `staging/sm/extensions/quote-string-for-nul-character`: `Intl.RelativeTimeFormat`; `staging/sm/Proxy/revoked-get-function-realm-typeerror`). **The baseline for a change to our Boa with `Intl` is 44,434.** Without `Intl`, as before, 43,760.

The figures of section 3 are those of the pin before the fork had topics; the 43,759 of the row `ours` became 43,760 with the topic `recursion-range-error` of issue #495.

### 8.1 After issue #523

Five topics of the fork on top of the one above (`intl-numeric-date`, `intl-number-style`, `intl-date-time-parts`, `intl-relative-time-format`, `array-locale-separator`; decision record 0003, section 10), run with `ours-intl` at Test262 `d86b2294`, Rust 1.99.1, in the build container; the pin is `preck-0.22` at `9ea8ad9e73af573d251cc3f30d1354106cabb596`.

| Run | Passed |
| --- | ---: |
| `preck-0.22` at `fd00d5bd`, `ours-intl` (above) | 44,434 |
| after the numeric date | 44,435 |
| after the number styles | 44,463 |
| after the parts of `DateTimeFormat` | 44,504 |
| after `RelativeTimeFormat` (the stack of four) | 44,584 |
| the whole, with `array-locale-separator` (the pin) | **44,585** |

No test that passed before fails after, in any of the runs. `staging/sm`: `String/internalUsage`, `extensions/quote-string-for-nul-character`, `Proxy/revoked-get-function-realm-typeerror` (the three of section 8) and `Array/toLocaleString-01` pass. The gain is 151 tests: `RelativeTimeFormat` 76, `DateTimeFormat` 41, `NumberFormat` 26, `BigInt` 3, and the four of `staging/sm`. **The baseline for a change to our Boa with `Intl` is now 44,585.**

### 8.2 After `DisplayNames`, `DurationFormat` and the speed topics

The pin moved from `preck-0.22` at `85c04cbba7f4ec5852ca2b909f0f356e2508e291` to `2f6a217ede2b624edf2a38099ebee1c59fce5c37`: `intl-display-names` and `intl-duration-format` of issue [#523](https://github.com/Preckster/project-sisu/issues/523) and the four parser and compiler topics of issue [#561](https://github.com/Preckster/project-sisu/issues/561). Both commits were run with `ours-intl` at Test262 `d86b2294`, Rust 1.99.1, on 22 December 2026, on the team's build machine.

| Run | Passed | Failed | Ignored | Panics |
| --- | ---: | ---: | ---: | ---: |
| `85c04cbb` (the pin before) | 44,588 | 7,287 | 1,703 | 0 |
| `2f6a217e` (the pin) | **44,746** | 7,286 | 1,546 | 0 |

`boa_tester compare` lists 158 tests that start to pass (`intl402/DisplayNames` 56, `intl402/DurationFormat` 102) and none that stops. 147 of them were ignored before and 11 failed; 10 more that were ignored now run and fail. **The baseline for a change to our Boa with `Intl` is now 44,746.** (The 44,588 is 3 above section 8.1, which was run before the topic `sloppy-caller`.)

### 8.3 After the Intl differences of issue #526

The pin moved from `preck-0.22` at `2f6a217ede2b624edf2a38099ebee1c59fce5c37` to `662a199d0f467f98f81c35cc7cf1573154f179c3`. Both commits were run with `ours-intl`, Rust 1.99.1, on 22 December 2026, on the team's build machine.

| Run | Passed | Failed | Ignored | Panics |
| --- | ---: | ---: | ---: | ---: |
| `2f6a217e` (the pin before) | 44,746 | 7,286 | 1,546 | 0 |
| `662a199d` (the pin) | **44,779** | 7,253 | 1,546 | 0 |

`boa_tester compare` lists 33 tests of `intl402` that start to pass (`NumberFormat` 29, `DateTimeFormat` 3, `Number/prototype/toLocaleString` 1) and none that stops. **The baseline for a change to our Boa with `Intl` is now 44,779.**

### 8.4 After the move to `9f980488`

The pin moved from `preck-0.22` at `ceed37c6aacf83433221b9874d5cadfb4a50e42a` to `9f980488ff7d41fc071c581aa7f3ffdeb372187a`. Both commits were run with `ours-intl` at Test262 `d86b2294`, Rust 1.99.1, on 24 December 2026, on the team's build machine.

| Run | Passed | Failed | Ignored | Panics |
| --- | ---: | ---: | ---: | ---: |
| `ceed37c6` (the pin before) | 44,794 | 7,238 | 1,546 | 1 |
| `9f980488` (the pin) | **44,810** | 7,222 | 1,546 | 1 |

`boa_tester compare` lists 16 tests that start to pass and none that stops:

- `staging/sm` (13): `AsyncGenerators/for-await-bad-syntax`, `Function/invalid-parameter-list`, `async-functions/async-property-name-error`, `class/innerBinding`, `class/methDefn`, `class/stringConstructor`, `destructuring/order`, `destructuring/order-super`, `expressions/optional-chain`, `fields/await-identifier-module-3`, `fields/await-identifier-script`, `syntax/escaped-let-static-identifier` and `syntax/let-as-label`.
- `language` (3): `obj-rest-before-comma-invalid` in `statements/for-of/dstr`, `statements/for-in/dstr` and `expressions/assignment/dstr`.

The panic is the same one in both runs, `staging/sm/strict/strict-function-statements.js`. It happens only with the host's strict switch on, which the browser never sets (issue [#1069](https://github.com/preck-dev/project-sisu/issues/1069)). "Failed" includes it, as `boa_tester` prints it. **The baseline for a change to our Boa with `Intl` is now 44,810.** (The pin moved several times between `662a199d` of section 8.3 and `ceed37c6`, so the step from 44,779 to 44,794 is not part of this comparison.)

### 8.5 What j8 passes and our Boa does not, and a faster search for simple patterns (issue #2654)

[j8](https://github.com/0x00-Community/j8) is another JavaScript engine in Rust, with a list of the Test262 tests that it passes (`tests/test262.passing` at `50de2d9509`, 46,499 names, no `Temporal`). The runs of this section are **not comparable with the ones above**: they use j8's commit of Test262 (`48221d7c`, newer than `d86b2294`), with the browser's features and the optimiser on (`-O`).

| Fork | Passed | Of j8's names, not passed by us |
| --- | ---: | ---: |
| `e173b4ea` (1 January 2027, the start) | 45,125 of 53,792 | 1,578 |
| `fc008940` (2 January 2027) | 45,840 | 875: 232 fail, 643 are ignored by the tester's settings |

Not all of the gain is this issue's: other changes of the fork lie between the two. The causes, with counts, are on the issue: [at the start](https://github.com/preck-dev/project-sisu/issues/2654#issuecomment-8284397143) and [what is left](https://github.com/preck-dev/project-sisu/issues/2654#issuecomment-8303317697). The largest that pages can meet and that are not mended is `Intl.NumberFormat` (`formatRange`, accounting sign, compact notation, units and rounding).

`using` directly in a function, module or static block was mended after this comparison (issue #2916, pin `d28677d4`): on the same commit of Test262 with `-O`, 45,839 to 45,918 passed, 79 won and none lost. Directly in a script it stays a `SyntaxError`, as the language has it.

Compact notation, `formatRange`, the accounting sign, the minus sign with units and the rounding of `Intl.NumberFormat` were mended after it too (issue #2915, pin `86499678`): on the same commit of Test262 with `-O`, 45,918 to 45,973 passed.

**Regular expressions: not built yet.** j8 uses `regress` as Boa does, and hands simple ASCII patterns to the crate `regex`, whose time grows only with the length of the text. The issue's condition for building that into our fork is at least 1 % of the time at one position, or a pattern that hangs today and would end. The first is not met; the second is, by patterns written by hand (below). The faster search is therefore a further change in the fork.

Measured on 2 January 2027 with a build of the browser (on `dev` of that day) whose Boa printed the time of each search, never merged, on two replays of each recorded visit. j8's rule for the patterns it takes was written anew as a script (after `crates/j8builtins/src/dfa.rs`). Times are those of the search alone, without compiling the pattern. The printing of these lines is in the script thread's time (about 390,000 lines at position 100), so the shares are somewhat too low; none comes near 1 %.

| Position | Different patterns | j8 could translate | Plain words | Translatable searches, share of the script thread | All searches, share |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 14 | 1,563 | 1,040 | 13 | 0.13–0.14 % | 1.4–1.5 % |
| 26 | 213 | 157 | 20 | 0.32–0.33 % | 0.45–0.46 % |
| 57 | 69 | 48 | 7 | 0.04 % | 0.06–0.07 % |
| 78 | 604–606 | 474–476 | 34 | 0.43–0.46 % | 0.50–0.54 % |
| 89 | 372–385 | 252–262 | 72–73 | 0.05–0.06 % | 0.09 % |
| 100 | 609–610 | 474–475 | 63 | 0.51–0.54 % | 0.66–0.69 % |

Even a search that took no time at all would win at most 0.56 % (translatable patterns and plain words together, position 100). No single search took more than 28 ms, and no translatable one more than 1.4 ms.

No search in the recordings hangs. Patterns written by hand do: simple nested repetitions are exponential in our Boa. Without a match, on 26 letters, `(?:a+)+b` takes 1.9 s, `^(?:a+)+$` 1.1 s, `^(?:\w+\s?)+$` 1.7 s and `^(?:[a-z0-9]+[-.]?)+@x$` 1.6 s, and each two letters more cost about four times as much. j8's rule takes all four. It refuses the two nested empty loops that were also tried, `(?:(a?)+)*b` and `(?:(a*)+)+b` (more than 2 s on 15 letters with `regress` 0.13.0): a repeated group with a capture.
