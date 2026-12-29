<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# How far it is to the switch

- **Issue:** [#1817](https://github.com/preck-dev/project-sisu/issues/1817)
- **Belongs to:** [milestones 6 to 10 as issues](milestone-6.md); the gate is in [the plan](../boa-swap.md), section 5, milestone 10
- **Date:** 26 December 2026. Unless a row says otherwise, both builds of `dev` at `fbfedb3397`, on Linux, on GitHub's machines. The rows of 6b and 6d and what is said of structured cloning are newer (section 2, "After structured cloning")

## In brief

| Question | Answer |
| --- | --- |
| Could Boa be switched on today? | **No.** Modules, workers and WebAssembly are missing, and pages use them. |
| Which parts are nearly there? | **6a, 6b and 6d:** 6a's and 6b's five directories pass 94 to 100 % of what SpiderMonkey's build passes, above the 90 % that the plan asks of the milestone. 6d's four pass 85 to 100 %; most of what is left waits for 6e. |
| Which are far away? | 6c (modules) passes 0.6 to 6.5 %, 7 (`workers/`) 4 %, 8 (`wasm/`) 0.3 and 2.5 %. 6e (windows across origins) is between, at 18 to 73 %. |
| Is it many faults or few? | **Few.** At `fbfedb3397`, of the 5,384 missing subtests, 4,663 (86 %) name one of five missing parts: WebAssembly, structured cloning, workers, modules, the window of another origin. |
| What helps the most? | **Workers (7) and the window of another origin (6e).** Structured cloning, which held up most at `fbfedb3397`, is in. |
| And over all directories? | **53 of 96 meet the gate, 43 do not** ([the whole run](whole-run.md)). Of the 53, 47 have 95 % and 6 pass by the floor for small directories. Those 43 wait for the same missing parts; none needs an issue of its own. |
| Does Boa's build crash more? | Not in total: 37 tests end as `CRASH` on it and 44 on SpiderMonkey's. But **5 do so on Boa only**, and the gate allows none. |
| And speed? | **The kernels meet the gate:** 1.8 times SpiderMonkey without compilers, where 3 are allowed (section 3). In the window on 14 real sites, a page has loaded after 1.1 times SpiderMonkey's time in one process and 1.3 times with content processes. **Boa's collector stops more often and for longer:** with young collections the middle site's longest pause is 31 to 39 ms, but four of the 14 sites are above 50 ms on Linux and five or six on Windows ([measured again](#the-collector-with-young-collections)). And single sites are above 1.5 times ([section 6](#6-the-window-on-real-sites)). |

## 1. The gate, line by line

Newer figures for each line are in [the gate for the switch](gate.md). The table below is that of 26 December.

| The gate asks | Today | Met? | What closes it |
| --- | --- | --- | --- |
| In every directory at least 95 % of the subtests that SpiderMonkey's build passes | **47 of 96 directories, and 6 more by the floor** for those with fewer than 100 subtests; their 17 missing subtests are named in [the whole run](whole-run.md), section 2 (at `de77a2ec`). 43 are below | **No** | Milestones 6 to 8, then the whole run again |
| No test crashes that does not crash on the baseline | **5 tests.** One is a panic ([#1866](https://github.com/preck-dev/project-sisu/issues/1866)); in 4 the browser no longer answers ([the whole run](whole-run.md), section 3) | **No** | #1866, and [#1893](https://github.com/preck-dev/project-sisu/issues/1893) for the 4 |
| Real pages load, scroll and navigate; a first slice of the target sites on both builds | 14 target sites load and scroll in the window on both builds, on Linux and Windows ([section 6](#6-the-window-on-real-sites)). Navigation was not measured there | **In part** | 10-2 ([#1830](https://github.com/preck-dev/project-sisu/issues/1830)) |
| The kernels take no more than 3 times SpiderMonkey without compilers | 1.8 times: 2,662 against 1,468 ms (section 3) | **Yes** | Nothing. It is measured again at the gate |
| A first visit to the heavy sites takes no more than 1.5 times SpiderMonkey without compilers | About 1.4 times, **put together from two runs**: Boa's first baseline of 306.4 s, made 5.2 times faster since, against 42.3 s ([`boa-speed.md`](../boa-speed.md), section 2 and "The distance to 100 times"). That is the scripts alone, with an allocator that the published browser does not have | **Probably, on the benchmark** | One run of both engines side by side, then 10-5 in the browser |
| The content process loads pages under the ban on new machine code | On Linux the build-check page does, in CI. On Windows the build-check pages and the window's page tests do too, in CI, and each content process that is started there under the lockdown has been refused new machine code before it loads anything ([#1870](https://github.com/preck-dev/project-sisu/issues/1870)). A page test that does not run on Boa yet is not among them | **Yes** | Nothing |
| No "not yet ported" mark is left | 12 in the scripting crates and the stand-in, 10 in `script_bindings` and the generator's output | **No** | Milestones 6 and 7. The missing `WebAssembly` object has no mark, so a count of 0 would not show it |

Met before and not measured again here: the reference tests without script have the same status on both builds, [21,065 of 21,065](reftests-on-boa.md).

## 2. The web platform tests

Subtests that pass on SpiderMonkey's build, and how many of those pass on Boa's, compared by name. The share is rounded down.

| Part | Directory | Tests | SpiderMonkey | Of those on Boa | Share |
| --- | --- | ---: | ---: | ---: | ---: |
| 5 | `console/`, `dom/`, `html/dom/`, `html/webappapis/timers/` | 1,291 | 130,512 | 130,404 | 92 to 99.9 % ([at `afd87562`](milestone-5-check.md)) |
| 6a | `encoding/` | 1,272 | 1,139,733 | 1,139,721 | **99.99 %** |
| 6a | `FileAPI/` | 74 | 894 | 841 | **94.07 %** |
| 6a | `fetch/api/body/` | 3 | 37 | 37 | **100 %** |
| 6b | `streams/` | 103 | 1,439 | 1,404 | **97.56 %** |
| 6b | `fetch/api/response/` | 33 | 286 | 286 | **100 %** |
| 6c | `the-script-element/module/` | 116 | 356 | 23 | 6.46 % |
| 6c | `the-script-element/json-module/` | 18 | 165 | 1 | 0.60 % |
| 6c | `the-script-element/css-module/` | 18 | 60 | 1 | 1.66 % |
| 6c | `import-maps/` | 59 | 394 | 13 | 3.29 % |
| 6d | `html/infrastructure/safe-passing-of-structured-data/` | 33 | 404 | 379 | **93.81 %** |
| 6d | `html/webappapis/structured-clone/` | 3 | 155 | 155 | **100 %** |
| 6d | `webmessaging/` | 144 | 221 | 188 | 85.06 % |
| 6d | `IndexedDB/` | 240 | 1,224 | 1,191 | **97.30 %** |
| 6e | `html/browsers/the-window-object/` | 104 | 576 | 304 | 52.77 % |
| 6e | `html/browsers/origin/cross-origin-objects/` | 19 | 131 | 23 | 17.55 % |
| 6e | `html/browsers/windows/` | 55 | 88 | 64 | 72.72 % |
| 7 | `workers/` | 263 | 990 | 42 | 4.24 % |
| 8 | `wasm/jsapi/` | 170 | 1,230 | 4 | 0.32 % |
| 8 | `wasm/webapi/` | 42 | 283 | 7 | 2.47 % |

**Worker variants are not in the table.** They are the same tests run again in a worker, and no worker started on Boa at that commit, so none of them passed. In the directories of 6a to 8, SpiderMonkey's build passes 24,209 subtests in them. They count from milestone 7 on.

**Crashes:** none on Boa's build in these directories. Four tests crash on SpiderMonkey's build and not on Boa's.

### After structured cloning

26 December 2026, after [#916](https://github.com/preck-dev/project-sisu/issues/916). The rows of 6b, and those of 6d but `IndexedDB/`, are from [run 51926086267](https://github.com/preck-dev/project-sisu/actions/runs/51926086267): both builds of `dev` at `2c7ad5b46f` with tests of our own added. `IndexedDB/` is from [run 51921372315](https://github.com/preck-dev/project-sisu/actions/runs/51921372315), with its preference on.

| Directory | Missing | The causes |
| --- | ---: | --- |
| `safe-passing-of-structured-data/` | 25 | 19 a copied error does not keep the original's `stack` ([#1905](https://github.com/preck-dev/project-sisu/issues/1905)), 4 another origin's window (`6e`), 2 are not reported because the run ends early at an error that both builds have (`SharedArrayBuffer is not defined`) |
| `webmessaging/` | 33 | 31 another origin's window (`6e`; for those that only time out, read from the tests' sources), 2 workers (`7`) |
| `IndexedDB/` | 33 | 11 pass under another name (a `Date` was written without the time zone's name; since [#1919](https://github.com/preck-dev/project-sisu/issues/1919) it has it on a machine in UTC, not measured again), 22 wait for `6e` and `7` |
| `streams/` | 35 | not sorted again |

`structured-clone/` and `fetch/api/response/` miss nothing. No test crashes on Boa's build only in these five directories and `IndexedDB/`; two in `webmessaging/` crash on both. In the worker variants `safe-passing-of-structured-data/` has 33 %, `webmessaging/` 96 %, `structured-clone/` 100 %, `streams/` 33 % and `fetch/api/response/` 35 %.

### What is missing, by cause

Subtests that pass on SpiderMonkey's build only, without worker variants, at `fbfedb3397`: before structured cloning. A part that is missing on Boa is one cause, however a test shows it.

| Part | Missing | The causes |
| --- | ---: | --- |
| 6a | 65 | 37 another origin's window (`6e`), 16 structured cloning (`6d`), 5 workers (`7`), 2 time out because they wait for a `postMessage` (`6d`). **5 are about buffers:** 4 in one test ask for an `ArrayBuffer` of 2 GiB, and Boa refuses more than 1.5 GiB; 1 calls `ArrayBuffer.prototype.transfer`, which is missing |
| 6b | 134 | 94 structured cloning (`6d`), 23 not run in one test, 6 workers (`7`), 5 in one test call `ArrayBuffer.prototype.transfer`, which is missing (`6a-3`), 4 `WebAssembly` (`8`), 2 time out |
| 6c | 937 | 479 a module script is refused, 250 `import()` is refused, 90 structured cloning (`6d`), 43 not run, 12 workers (`7`); 63 fail in ways to look at once modules run |
| 6d | 1,394 | 1,256 structured cloning, 43 in one test of `IndexedDB/` that ends early, 35 workers (`7`), 24 not run, 12 another origin's window (`6e`), 11 time out, 13 others |
| 6e | 404 | 97 another origin's window, 273 in tests that time out or are not run, 34 others. **About 255 of the 273 are in tests whose windows report by message, so they wait for `6d` and not for `6e`** (counted by what the tests' sources use) |
| 7 | 948 | 852 no worker starts, 72 not run, 16 time out, 4 another origin's window (`6e`), 3 structured cloning (`6d`), 1 other |
| 8 | 1,502 | 1,405 `WebAssembly` is not defined, 71 follow from it in two tests, 26 others |

## 3. The kernels

The gate asks for no more than 3 times SpiderMonkey without compilers. **It is 1.8 times.** `servoshell` in release mode on one of GitHub's machines, the three builds in turns, seven runs each. Milliseconds by the page's clock, median (smallest to largest); the checksums agree in every run.

| Kernel | Boa | SpiderMonkey, no compilers | SpiderMonkey | Boa against no compilers |
| --- | ---: | ---: | ---: | ---: |
| `fib(27)` | 72 (71 to 76) | 76 (75 to 90) | 4 (3 to 9) | 0.9 |
| `sieve(2e6)` | 817 (808 to 833) | 589 (582 to 607) | 17 (12 to 20) | 1.4 |
| `objects(3e5)` | 751 (742 to 762) | 414 (413 to 446) | 9 (8 to 14) | 1.8 |
| `arrays(2e5)` | 424 (423 to 437) | 174 (173 to 187) | 15 (15 to 20) | 2.4 |
| `strings(4e4)` | 156 (153 to 157) | 81 (81 to 83) | 19 (18 to 21) | 1.9 |
| `json(2e4 x5)` | 437 (431 to 439) | 122 (122 to 127) | 110 (107 to 113) | **3.6** |
| **Total** | **2,662** (2,636 to 2,668) | **1,468** (1,448 to 1,536) | **175** (169 to 192) | **1.8** |

- **It was 5.6 times on 23 December** ([`milestone-5-kernels.md`](milestone-5-kernels.md)), on another machine, so compare the ratios and not the times.
- **Which steps of [`boa-speed.md`](../boa-speed.md) led there:** step 2 first (`index-of-start`, `json-parse-direct`, `regexp-copies`), because `strings` and `json` were 3,055 of the 5,439 ms. With today's ratio for these two and the old one for the other four, the total would be at about 2.9 times (computed, not measured). The rest is steps 4 and 5: the build settings, the collector, cheaper calls. Nothing more is needed for this line of the gate.
- **The gate looks at the total only.** `json` alone is still above 3 times.
- **Against SpiderMonkey with its compilers it is 15 times.** The gate does not ask for that, and no step of the plan closes it without a compiler.

**The collection pause** (risk R3), from the same job, five runs, milliseconds:

| Nodes in the tree | Boa | SpiderMonkey, no compilers |
| ---: | ---: | ---: |
| 100,000 | 26.7 (26.5 to 27.1) | 20.2 (20.0 to 21.0) |
| 1,000,000 | 349.3 (343.6 to 356.1) | 261.0 (254.0 to 263.8) |

That is 1.3 times at both sizes. While the tree of 100,000 nodes is made, the longest stop is 32 ms on Boa and 3 ms on SpiderMonkey. The gate has no line for the pause; issue 10-5 measures it on real sites.

The raw lines are in [`distance-kernels.txt`](distance-kernels.txt).

## 4. What this does not say

1. **Section 2 has the directories of milestones 5 to 8 only.** All the others are in [the whole run](whole-run.md).
2. **A share of a test directory does not say whether a site works.** Issue 10-2 looks at the sites; section 6 measures only sites that show the same on both builds.
3. **Linux only.** What CI runs on Windows is in [milestone 5's check](milestone-5-check.md), section 6.
4. **One run of each build.** How much two runs of the same build differ was not measured. Tests that time out can differ from run to run.
5. **The baseline is SpiderMonkey's default build,** not the one with its compilers off that the plan names, because the latter runs no WebAssembly ([milestones 6 to 10](milestone-6.md), section 7, point 2). In the plan's own measurement the two differ almost only in `wasm/`.

## 5. How to repeat it

[`measure/distance.sh`](measure/distance.sh) makes the figures of sections 2 and 3, as a job by hand in four parts ([Jobs by hand](../../checks/jobs-by-hand.md)) or part by part on your own machine:

```sh
for part in 1 2 3 4; do mkdir -p /tmp/out/$part; JOB_PART=$part JOB_RESULTS=/tmp/out/$part docs/design/boa-swap/measure/distance.sh; done
python3 docs/design/boa-swap/measure/wpt_both_builds.py --sm /tmp/out/1/sm.log.gz \
    --boa /tmp/out/2/boa-first.log.gz /tmp/out/3/boa-second.log.gz --causes 25 --directory encoding FileAPI fetch/api/body
```

`--directory` chooses the rows, and the causes are those of the chosen directories. `--least 95` ends with an error if one is below 95 %. `--every-directory` takes all top directories, for the whole run.

The gate's line of marks needs no build, only Python and a checkout:

```sh
# The scripting crates and the stand-in: 12
python3 docs/design/boa-swap/measure/stub_count.py --scripting --files
# script_bindings and the generator's output: 10
out=/tmp/out/target/debug/build/style/out  # the generator also writes to target/doc, four levels up
mkdir -p $out && echo '{}' >/tmp/out/css-properties.json
python3 components/script_bindings/codegen/run.py --engine boa /tmp/out/css-properties.json $out
python3 docs/design/boa-swap/measure/stub_count.py $out --files
```

The empty `css-properties.json` stands for the one that a build of Stylo writes. It only adds the attributes of the CSS properties; the generator's own tests leave them out in the same way.

The figures of sections 2 and 3 come from three jobs, because the owners of 6a and 6b had begun theirs: [6a](https://github.com/preck-dev/project-sisu/actions/runs/51887682499), [6b](https://github.com/preck-dev/project-sisu/actions/runs/51887690096), and [the rest](https://github.com/preck-dev/project-sisu/actions/runs/51888124697), whose script had the directories of 6c to 8 only. `distance.sh` as it is here, with 6a and 6b in it, was not run in one piece. All are debug builds with four test processes, except the kernels, which are release builds.

## 6. The window on real sites

[#1871](https://github.com/preck-dev/project-sisu/issues/1871), 26 December 2026. Both builds of one commit (`dev` at `8806d6bd2` with the measuring steps of this issue; Boa at `3ff1a02e`), release with a profile (Boa's recorded with Boa), on GitHub's machines. The sites are the 14 that show the same on Boa ([`boa-sites.md`](../../measurements/boa-sites.md)), named by position. Each figure: the median of three rounds for each site, then the median over the sites that have it in both builds. A load counts from the program's start. `one` is one process, `split` is with content processes. The collector's pauses have a part of their own, below.

### Linux

On a virtual screen, the pages drawn in software.

| Figure | Processes | Sites | SpiderMonkey | Boa | Boa / SM | Sites over 1.5 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| the page had loaded, ms | one | 14 | 2,560.1 | 2,874.7 | 1.12 | 13, 19, 41, 50 |
| the page had loaded, ms | split | 14 | 2,377.7 | 3,105.8 | 1.31 | 1, 13, 19, 41, 50 |
| a step of the wheel to its picture, ms | one | 14 | 85.6 | 84.6 | 0.99 | none |
| a step of the wheel to its picture, ms | split | 14 | 86.2 | 84.6 | 0.98 | none |
| opening or closing a tab, ms | one | 14 | 41.8 | 42.9 | 1.03 | none |
| opening or closing a tab, ms | split | 14 | 70.7 | 61.9 | 0.88 | 43 |
| opening or closing the window's menu, ms | one | 14 | 46.0 | 45.8 | 0.99 | none |
| opening or closing the window's menu, ms | split | 14 | 46.2 | 45.4 | 0.98 | none |
| a letter typed into the page, ms | one | 1 | 29.5 | 28.6 | 0.97 | none |
| a letter typed into the page, ms | split | 1 | 31.2 | 21.7 | 0.70 | none |
| the page's menu button, ms | one | 4 | 34.5 | 34.1 | 0.99 | 31, 43 |
| the page's menu button, ms | split | 4 | 34.0 | 34.2 | 1.01 | 31, 43 |
| memory, one tab, MiB | one |  | 388.8 | 432.9 | 1.11 |  |
| memory, one tab, MiB | split |  | 404.4 | 457.9 | 1.13 |  |
| memory, ten tabs, MiB | one |  | 1,532.9 | 2,062.2 | 1.35 |  |
| memory, ten tabs, MiB | split |  | 2,020.0 | 2,632.1 | 1.30 |  |

All 168 runs ended with their report and none panicked. Typing was measured on 1 site, the page's menu on 4. At position 31 the menu takes 2 to 22 ms in either build, so its ratio says little.

### Windows

| Figure | Processes | Sites | SpiderMonkey | Boa | Boa / SM | Sites over 1.5 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| the page had loaded, ms | one | 14 | 2,466.1 | 2,716.1 | 1.10 | 7, 41, 50 |
| the page had loaded, ms | split | 14 | 2,667.0 | 3,473.6 | 1.30 | 19, 50 |
| a step of the wheel to its picture, ms | one | 13 | 71.7 | 58.9 | 0.82 | 43 |
| a step of the wheel to its picture, ms | split | 13 | 52.2 | 52.2 | 1.00 | 43 |
| opening or closing a tab, ms | one | 14 | 68.5 | 69.7 | 1.02 | none |
| opening or closing a tab, ms | split | 14 | 69.2 | 64.5 | 0.93 | none |
| opening or closing the window's menu, ms | one | 14 | 22.6 | 22.0 | 0.97 | 43 |
| opening or closing the window's menu, ms | split | 14 | 21.3 | 22.9 | 1.07 | 17 |
| a letter typed into the page, ms | one | 2 | 11.6 | 12.6 | 1.08 | none |
| a letter typed into the page, ms | split | 2 | 16.2 | 14.7 | 0.90 | none |
| the page's menu button, ms | one | 5 | 44.5 | 41.8 | 0.94 | 43 |
| the page's menu button, ms | split | 5 | 42.5 | 41.8 | 0.98 | 43 |
| memory, one tab, MiB | one | | 223.1 | 286.4 | 1.28 | |
| memory, one tab, MiB | split | | 239.9 | 304.0 | 1.27 | |
| memory, ten tabs, MiB | one | | 1,194.9 | 1,614.6 | 1.35 | |
| memory, ten tabs, MiB | split | | 1,660.3 | 2,221.8 | 1.34 | |

All 168 runs ended with their report and none panicked. Typing was measured on the 2 sites that have a text field the check could type into, the page's menu on 5.

### The collector

**These figures are from before young collections, and Boa's longest pauses in them are too high.** They also count the collections with which Boa empties its heap as a thread or the program ends. No page is in use then, and SpiderMonkey's were left out. That goes for the ratios too, and for the longest pauses given for [position 43](#the-menu-at-position-43). The [next part](#the-collector-with-young-collections) has the right count.

A pause is one slice of a collection on SpiderMonkey and a whole collection on Boa. A site's longest pause is the greatest of its three rounds. Not counted on SpiderMonkey: the clean-up as a runtime ends, which is no pause in the use of a page, and its minor collections, which the lines that were read do not have.

**SpiderMonkey mostly did not collect while a page was in use; Boa did in every run.**

| | Linux, one | Linux, split | Windows, one | Windows, split |
| --- | ---: | ---: | ---: | ---: |
| Boa's longest pause, ms: median of the 14 sites | 79 | 84 | 127 | 128 |
| Boa's longest pause, ms: least and greatest site | 6 to 299 | 15 to 306 | 12 to 457 | 29 to 421 |

| Both ways of the processes together | Linux | Windows |
| --- | --- | --- |
| Runs in which SpiderMonkey collected | 24 of 84, at 4 sites, 1 or 2 times | 18 of 84, at 3 sites, 1 or 2 times |
| Runs in which Boa collected | 84 of 84, 21 to 187 times | 84 of 84, 21 to 159 times |

A ratio can be given only where SpiderMonkey collected. Longest pause, Boa / SpiderMonkey in ms:

| Position | Linux, one | Linux, split | Windows, one | Windows, split |
| --- | --- | --- | --- | --- |
| 19 | 299 / 62 = 4.8 | 306 / 68 = 4.5 | SM did not collect | SM did not collect |
| 42 | 6 / 5 = 1.2 | 15 / 9 = 1.7 | 12 / 19 = 0.6 | 29 / 8 = 3.7 |
| 43 | 292 / 136 = 2.1 | 299 / 131 = 2.3 | 457 / 166 = 2.8 | 421 / 203 = 2.1 |
| 50 | 154 / 36 = 4.3 | 166 / 36 = 4.6 | 206 / 39 = 5.3 | 208 / 41 = 5.1 |

So about 2 to 5 times; position 42, with the shortest pauses, differs. All of SpiderMonkey's 55 collections in use were whole ones, not slices: the difference in these figures does not come from slicing.

### The collector with young collections

27 December 2026, [Linux](https://github.com/preck-dev/project-sisu/actions/runs/52048134342) and [Windows](https://github.com/preck-dev/project-sisu/actions/runs/52086504146), on GitHub's machines. Both builds of `dev` at `782eaaa6bc`, which has young collections ([#1942](https://github.com/preck-dev/project-sisu/issues/1942)), Boa at `86c7a95531`. Three rounds. Only collections while the page is in use count. A site's longest pause is here the **median** of its three rounds, as [#2013](https://github.com/preck-dev/project-sisu/issues/2013) asks, not the greatest as above.

| The 14 sites, Boa | Linux, one | Linux, split | Windows, one | Windows, split |
| --- | ---: | ---: | ---: | ---: |
| The longest pause, ms: the middle site | 31 | 34 | 37 | 39 |
| Sites above 50 ms, the goal of #2013 | 17 (82), 19 (189), 41 (196), 50 (80) | 17 (68), 19 (188), 41 (167), 50 (76) | 13 (57), 17 (79), 19 (148), 41 (193), 43 (277), 50 (73) | 17 (81), 19 (144), 41 (176), 43 (336), 50 (54) |
| The longest pause of all runs, ms | 196 | 191 | 283 | 490 |
| The longest young collection of all runs, ms | 34 | 27 | 79 | 178 |
| Whole collections in a visit, median; young ones | 3; 11 | 3; 12 | 4; 12 | 4; 12 |
| Runs with a collection: Boa; SpiderMonkey | 39 of 42; 9 of 42 | 36 of 42; 9 of 42 | 39 of 42; 12 of 42 | 36 of 42; 12 of 42 |

**On Linux ten of the 14 sites meet the goal; on Windows eight do in one process and nine with content processes.** Each site's longest pause above 50 ms is a whole collection.

Position 43 is not a difference between the systems: the live site was met in its lighter state on Linux and in its [heavier one](#the-menu-at-position-43) on Windows (3 against 13 or 14 whole collections in a visit, about 13 against 260 to 290 young ones). All young collections above 50 ms on these sites are there.

Five heavier target sites were measured with them. The longest pause, Boa / SpiderMonkey in ms, for all sites where SpiderMonkey collected:

| Position | Linux, one | Linux, split | Windows, one | Windows, split |
| --- | --- | --- | --- | --- |
| 19 | 189 / 59 = 3.2 | 188 / 60 = 3.1 | 148 / 54 = 2.7 | 144 / 57 = 2.5 |
| 42 | 6 / 5 = 1.2 | Boa did not collect / 3 | 8 / 10 = 0.8 | Boa did not collect / 10 |
| 43 | SM did not collect | SM did not collect | 277 / 94 = 2.9 | 336 / 93 = 3.6 |
| 50 | 80 / 34 = 2.4 | 76 / 35 = 2.2 | 73 / 36 = 2.0 | 54 / 38 = 1.4 |
| 12 (heavy) | 522 / 46 = 11.4 | 515 / 61 = 8.4 | 573 / 89 = 6.4 | 568 / 175 = 3.2 |
| 36 (heavy) | 211 / 109 = 1.9 | 190 / 108 = 1.8 | 190 / 102 = 1.9 | 192 / 99 = 1.9 |
| 40 (heavy) | 404 / 92 = 4.4 | 403 / 102 = 4.0 | 321 / 73 = 4.4 | 283 / 106 = 2.7 |
| 44 (heavy) | 456 / 99 = 4.6 | 547 / 84 = 6.5 | 744 / 89 = 8.4 | 1,248 / 162 = 7.7 |
| 100 (heavy) | 375 / 66 = 5.7 | 360 / 65 = 5.5 | 486 / 136 = 3.6 | 493 / 131 = 3.8 |

On the heavy sites a young collection took up to 167 ms on Linux and 190 on Windows, and a visit had 7 to 250 whole ones.

The two tables of the 14 sites cannot be set against each other to say what young collections gained: the count, the median and the state of the live sites all differ.

### Above 1.5 times

| What | Where | Cause |
| --- | --- | --- |
| The collector | both systems | **Boa collects more often than SpiderMonkey, and for longer;** when these figures were taken, it marked and swept the whole heap in one stop. Young collections ([#1942](https://github.com/preck-dev/project-sisu/issues/1942)) are in and make most of them small, but not the whole one. Since the pin to `263aa912`, after these figures, full collections that are expected to take 100 ms or more [run in slices](collector-slices.md#in-the-browser); the goal of 50 ms is not reached ([#2013](https://github.com/preck-dev/project-sisu/issues/2013)) |
| Loading | positions 13, 19, 41, 50; with content processes also 1 (Linux); 7 (Windows, one process, two of three rounds) | **[Measured again](#the-six-slow-sites-again-27-december):** position 7 is no longer above 1.5. The interpreter is the largest part at positions 1, 13, 19 and 41, the parser and the scope analysis at 50 ([#561](https://github.com/preck-dev/project-sisu/issues/561)); the collector adds to it ([#2013](https://github.com/preck-dev/project-sisu/issues/2013)) |
| The page's menu button, the wheel, a tab | position 43 (menu 6 to 10 times as long) | **A press costs Boa's script threads about 7 times the processor time** in the page's heavier state: running scripts, the collector, memory calls and the engine's own code all take more ([below](#the-menu-at-position-43)). Running and compiling scripts: [#561](https://github.com/preck-dev/project-sisu/issues/561). The collector: [#2013](https://github.com/preck-dev/project-sisu/issues/2013), [#1942](https://github.com/preck-dev/project-sisu/issues/1942) |
| The window's own menu | Windows: positions 43 (40 against 25 ms, one process) and 17 (23 against 14 ms, with content processes) | Both are a frame or two. Position 43 showed it again in ten later visits (42 against 26 ms). **The cause is not known**, and position 17 was not visited again. [Measured again](#the-six-slow-sites-again-27-december) on Linux and Windows: not above 1.5 at either position |

### The menu at position 43

26 and 27 December 2026, the Linux and Windows builds measured above, on GitHub's machines. The site is live, and it was met in two states.

**When it happens.** It goes with the state of the page, not with the machine's system: in the heavier state Boa collects about 140 to 180 times in a visit, in the lighter one 26 or 27 times. Linux met both states, Windows the heavier one. Ten visits with each build in each state on 26 December, medians of a visit's ten presses:

| State, system, processes | Menu, SpiderMonkey | Menu, Boa | Boa's collections in a visit |
| --- | ---: | ---: | ---: |
| heavier, Windows, one ([run](https://github.com/preck-dev/project-sisu/actions/runs/52013901513)) | 136 ms | 1,325 ms | 158 |
| heavier, Windows, content processes (same run) | 189 ms | 1,383 ms | 150 |
| heavier, Linux, one ([run](https://github.com/preck-dev/project-sisu/actions/runs/52017642655), first machine) | 94 ms | 585 ms | 143 |
| heavier, Linux, one (same run, second machine) | 81 ms | 493 ms | 160 |
| lighter, Linux, one ([run](https://github.com/preck-dev/project-sisu/actions/runs/52011441106)) | 62 ms | 62 ms | 26 |

In the heavier state on Windows, a step of the wheel also took longer on Boa (about 207 ms against 84 and 91), and a tab much less so (97 to 99 ms against 82 and 96). The slower change of tab on Linux (1.7 times, with content processes) was measured again [below](#the-six-slow-sites-again-27-december).

**What a press is.** The page's own click handler and then a layout, in one synchronous script (`PRESS_MENU` in `preck/shell/src/app/smooth.rs`). The next press is sent when the last is answered, and the ten presses are the last thing a visit does.

**Where a press's time goes.** Profiled visits on Linux, 27 December ([run](https://github.com/preck-dev/project-sisu/actions/runs/52032024893)). The presses are taken to be the last ten times the median answer before the report, so **the split is approximate**. Milliseconds of processor time for one press, all script threads, the mean of the two visits of each build on one machine whose menu took about as long as above (Boa 578 and 477 ms, SpiderMonkey 76 and 77 ms). `perf` gets no stacks out of these builds, so a sample counts by the function it was in.

| What | SpiderMonkey | Boa |
| --- | ---: | ---: |
| running scripts (for SpiderMonkey with its parser and its compiled code) | 22 | 156 |
| parsing and compiling (Boa) | | 3 |
| the collector | 1 | 120 |
| `malloc`, `free` and copies in the C library, not told apart by who asked | 4 | 74 |
| the engine's own script code (for Boa with 22 ms of our `js::` layer) | 15 | 79 |
| style and layout | 8 | 46 |
| the rest | 23 | 39 |
| **all** | **73** | **514** |

**The cause is not one fault.** Running the handler and collecting while it runs are more than half of the difference ([#561](https://github.com/preck-dev/project-sisu/issues/561), [#2013](https://github.com/preck-dev/project-sisu/issues/2013), [#1942](https://github.com/preck-dev/project-sisu/issues/1942)). A mended collector alone would not close it: without all of its samples a press would still take Boa about five times SpiderMonkey's processor time. Why the memory calls, the engine's own code and layout take more is not known.

The other profiled visits did not all show a menu that slow. On the same machine the third Boa visit took 140 ms (132 collections). The other machine met the lighter state twice (28 collections, about 45 ms) and once 153 collections with a menu of 59 ms: many collections go with the heavier state, but do not alone make the menu slow.

**Over a whole visit**, loading included. Three other profiled visits with each build in the heavier state ([run](https://github.com/preck-dev/project-sisu/actions/runs/52029319995)), seconds of processor time, means:

| What | SpiderMonkey | Boa |
| --- | ---: | ---: |
| running scripts (for SpiderMonkey with its parser and its compiled code) | 2.8 | 5.9 |
| parsing and compiling (Boa) | | 1.0 |
| the collector | 0.2 | 3.6 |
| `malloc`, `free` and copies in the C library, not told apart by who asked | 0.5 | 3.0 |
| the engine's own script code (for Boa with about 0.8 s of our `js::` layer) | 1.3 | 2.4 |
| style and layout | 1.5 | 1.5 |
| the rest | 1.3 | 1.5 |
| **all** | **7.7** | **19.0** |

Boa's collections, timed in the plain Linux visits of the heavier state above, stopped the page for 5.9 to 7.4 s in all, the longest of a visit for 260 to 340 ms.

Not measured: a profile on Windows, a profile of the wheel, and which code asks for the memory.

### The six slow sites again, 27 December

[#2014](https://github.com/preck-dev/project-sisu/issues/2014). Both builds of `dev` at `782eaaa6bc` (young collections are in; Boa at `86c7a95531`, `dev` has moved its pin since), release with a profile, on GitHub's machines ([Linux run](https://github.com/preck-dev/project-sisu/actions/runs/52046626741), [Windows run](https://github.com/preck-dev/project-sisu/actions/runs/52065919502)). Positions 1, 7, 13, 19, 41 and 50, three rounds each. The load is in ms, the median of the rounds; `one` and `split` as above.

| Position | Linux, one: SM, Boa, ratio | Linux, split: SM, Boa, ratio |
| --- | --- | --- |
| 1 | 766, 1,164, **1.52** | 759, 1,210, **1.59** |
| 7 | 506, 434, 0.86 | 471, 442, 0.94 |
| 13 | 1,790, 3,174, **1.77** | 2,053, 3,134, **1.53** |
| 19 | 2,937, 5,637, **1.92** | 3,214, 6,578, **2.05** |
| 41 | 4,226, 5,674, 1.34 | 3,194, 6,346, **1.99** |
| 50 | 1,437, 2,294, **1.60** | 2,136, 3,131, 1.47 |

| Position | Windows, one: SM, Boa, ratio | Windows, split: SM, Boa, ratio |
| --- | --- | --- |
| 1 | 1,349, 1,825, 1.35 | 1,451, 1,940, 1.34 |
| 7 | 879, 372, 0.42 | 1,001, 572, 0.57 |
| 13 | 2,973, 3,812, 1.28 | 3,132, 4,148, 1.32 |
| 19 | 1,676, 1,825, 1.09 | 1,864, 2,864, **1.54** |
| 41 | 3,322, 6,329, **1.91** | 3,408, 6,843, **2.01** |
| 50 | 1,843, 2,753, 1.49 | 2,463, 3,829, **1.55** |

The sites are live and three rounds are few: SpiderMonkey's loads of position 7 on Windows run from 478 to 2,524 ms. Position 7 is not above 1.5 on either system (one Boa load on Linux, `split`, ended after 92 ms, as a failed one does; without it the ratio is 1.02). Each site above 1.5 on Windows is also above it on Linux, where the profiles below were taken; Windows was not profiled.

**Where the time goes.** One sampled load of each site, engine and way of the processes; the script thread on Boa, in ms (`one` / `split`). The sample of position 19 with content processes failed (its load ended after 100 ms).

| Position | All of the thread | Interpreter | Parser and scopes | Collector | SpiderMonkey's thread |
| --- | --- | --- | --- | --- | --- |
| 1 | 824 / 839 | 357 / 312 | 236 / 256 | 111 / 75 | 342 / 337 |
| 13 | 2,357 / 1,558 | 1,035 / 729 | 286 / 307 | 251 / 171 | 1,126 / 1,226 |
| 19 | 4,090 / - | 2,111 / - | 281 (parser alone) / - | 558 / - | 1,467 / - |
| 41 | 2,920 / 2,894 | 1,372 / 1,422 | 372 / 387 | 407 / 362 | 1,251 / 482 |
| 50 | 1,593 / 2,010 | 457 / 608 | 563 / 688 | 131 / 161 | 804 / 990 |

- **The interpreter is the largest part at positions 1, 13, 19 and 41.** No single function stands out. [#561](https://github.com/preck-dev/project-sisu/issues/561)
- **At position 50 the parser and the scope analysis take as long as the interpreter or longer.** [#561](https://github.com/preck-dev/project-sisu/issues/561)
- **The collector is second at position 19, and at 41 with one process; it is a smaller part at 13.** At 41 with content processes the parser and the scope analysis take more (387 against 362 ms). Over a whole visit, not the load alone, Boa collects 44 and 43 times at position 19 (`one` / `split`; 7 and 6 of them the whole heap), with a longest pause of 189 and 188 ms, and 64 and 62 times at 41 (10 and 10), with 196 and 167 ms: medians of three rounds on Linux, same commit, [another run](https://github.com/preck-dev/project-sisu/actions/runs/52048134342). SpiderMonkey collects at most once. [#2013](https://github.com/preck-dev/project-sisu/issues/2013)
- Against [#1991](https://github.com/preck-dev/project-sisu/issues/1991), four sites that take three to five times as long: like positions 36 and 100 there, these have no large function of their own.

**The window on Linux, from [#2015](https://github.com/preck-dev/project-sisu/issues/2015)** (positions 43 and 17, three rounds, Boa / SpiderMonkey, `one` and `split`): a change of tab 1.30 and 1.23 at position 43, 1.13 and 1.04 at 17; the window's own menu 1.06 and 1.09 at 43, 1.00 and 1.03 at 17. The page's own menu button at position 43 still takes 427 and 385 ms against 92 and 113.

**The same on Windows** ([run](https://github.com/preck-dev/project-sisu/actions/runs/52068718432), the builds of the Windows loads above, three rounds, Boa / SpiderMonkey, `one` and `split`): the window's own menu 9.5 against 8.4 ms (1.13) and 8.6 against 8.6 (1.00) at position 43, 8.5 against 7.7 (1.10) and 9.6 against 8.8 (1.09) at 17; a change of tab 1.22 and 1.26 at 43, 0.97 and 0.95 at 17. The page's own menu button at position 43 takes 323 and 424 ms against 91 and 101.

### How to repeat it

On a desktop, from the root of the checkout, on Linux or Windows:

```sh
bash docs/measurements/boa-window/run.sh /tmp/boa-window
```

It builds both as released and measures. The figures above are from builds and measurements that ran as separate jobs, each in two parts with half of the sites.
