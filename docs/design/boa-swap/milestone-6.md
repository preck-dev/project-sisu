<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Milestones 6 to 10: broken into issues

- **Status:** the breakdown in force. The changes of section 7 were decided on 26 December 2026
- **Date:** 26 December 2026
- **Issue:** [#1817](https://github.com/preck-dev/project-sisu/issues/1817)
- **Builds on:** [the plan](../boa-swap.md), section 5; [milestone 5's check](milestone-5-check.md); [how far it is to the switch](distance.md), which has the measurements
- **Looked at:** `dev` at `fbfedb3397`, and our Boa at `8cf9f6a3` of `preck-0.22`, which is what `dev` pins

Sizes are a judgement, of the pull request's own lines: **S** under 300, **M** 300 to 900, **L** 900 to 2,000.

## In brief

| Question | Answer |
| --- | --- |
| What is left before the switch? | Milestones 6, 7 and 8, and the parts of 10 in section 6. **Milestone 9 need not come before it** (section 7). |
| How far is it, in numbers? | 6a's and 6b's directories are at 91 to 100 % of what SpiderMonkey's build passes, 6c's under 7 %, 6d's at 0 to 46 %, 6e's at 18 to 73 %, `workers/` at 4 % and `wasm/` under 3 %. The kernels are at 1.8 times SpiderMonkey without compilers, and the gate allows 3 ([`distance.md`](distance.md)). |
| What holds up the most? | **The serialiser of structured cloning (6d-1).** Nothing of a worker can be tested without it, because the test harness in a worker reports by `postMessage`, and more of 6e's missing subtests wait for it than for 6e. |
| What is done already that the plan lists as open? | A running script can be stopped: the most of milestone 7's change to Boa. |
| What did the plan not name? | The browser window (`preck-shell`) cannot be built on Boa: its feature `js_jit` brings SpiderMonkey. No target site was ever loaded on the Boa build. |
| What can start before milestone 6 ends? | Of 8: the `WebAssembly` object without shared memory. Of 9: a script in a second world. Of 10: the window on Boa, the target sites, the full test run. |

## 1. What is there

| Part | Marks left | What works on Boa today |
| --- | ---: | --- |
| 6a | 1 | Buffers that own their bytes, typed arrays, data views, detaching. Not: a buffer over memory of the host (`NewExternalArrayBuffer`) |
| 6b | 0 | Promises, the job queue, the report of rejections; `components/script/dom/stream` is built whole. It passes 91.73 % of `streams/` ([`distance.md`](distance.md)) |
| 6c | 7 | Nothing: a module script and every `import()` end in a `NotSupportedError`. Boa has the pieces: `Module`, `ModuleLoader`, `Module::synthetic` |
| 6d | 2 | Nothing is written or read; script gets a `NotSupportedError` |
| 6e | 10, in `script_bindings` and the generator's output | A `WindowProxy` and a `Location` for the same origin, `window[n]`, `window.open`; another origin gets a `SecurityError`. Not: the members that another origin may reach; a frame of another script thread is an empty object |
| 7 | 2 | The interrupt ([#855](https://github.com/preck-dev/project-sisu/issues/855)): loops, calls, regular expressions and sorts see it, no `catch` or `finally` runs, and CI closes a tab with an endless script. Not: any worker or worklet |
| 8 | none, nothing is marked | Wasmtime is built with the feature `boa` and only a test uses it. There is no `WebAssembly` object |
| 9 | none | `reflect_as_isolated_global` makes a realm with wrappers of its own; the generator's tests use it, no page does |

The marks are those of `stub_count.py` (`--scripting`, 12) and of `script_bindings` with the generator's output (10).

## 2. Milestone 6

Five parts side by side, each with an owner. "Part of" the issue in the heading.

### Before the parts

**X1. One list of failing tests for each directory** ([#1826](https://github.com/preck-dev/project-sisu/issues/1826), **done**). Size S, depends on nothing.

- [x] `etc/ci/boa_wpt.py` reads and writes `tests/boa/wpt/failures/<directory>.txt` in place of the one `failures.txt`, which five branches would change at once. No line is lost or added.

**X2. CI runs milestone 6's directories on Boa.** Size M, after X1 and the first two directories at 90 %.

- [ ] The directories are on the list, and the minutes are measured on the runner. If the part goes over its limit it is split, or the slow directories run on pushes to `dev` only.

### 6a: typed arrays and buffers ([#1818](https://github.com/preck-dev/project-sisu/issues/1818))

| | What | Depends on | Size |
| --- | --- | --- | --- |
| 6a-1 | Topic `foreign-buffers` of our Boa: an `ArrayBuffer` over memory of the host, which answers for its life. It is detached when the memory grows or goes, and nothing can use it afterwards. `unsafe`, so a second review | nothing | M |
| 6a-2 | `NewExternalArrayBuffer` on top of it; `script_webgpu/datablock.rs` works; the `6a` stub goes. Tests with a collection at every allocation | 6a-1 | S |
| 6a-3 | `encoding/`, `FileAPI/`, `fetch/api/body/` to 90 %. **They are there already:** 99.99, 94.07 and 100 % ([`distance.md`](distance.md), section 2). Two gaps are left, with 5 subtests here and 5 in `streams/`: `ArrayBuffer.prototype.transfer` and `detached`, which our Boa has only under its feature `experimental`, and buffers over 1.5 GiB, which Boa's default `max_buffer_size` refuses (the host can set another limit). Then the directories on CI's list (X2) | nothing | S |

### 6b: promises in full, and streams ([#1819](https://github.com/preck-dev/project-sisu/issues/1819))

| | What | Depends on | Size |
| --- | --- | --- | --- |
| 6b-1 | The order of jobs, and a rejected promise reported once: a page for each case, compared on both builds | nothing | S |
| 6b-2 | `streams/`, `fetch/api/response/` to 90 %. **They are there already:** 91.73 and 94.75 %. Of the 134 subtests that are missing, 104 wait for 6d, 7 and 8; of the other 30, which are in 4 tests, 5 wait for `transfer` (6a-3); what is left is a look at the other 25 | nothing | S |
| 6b-3 | Streams that are transferred | 6d-3 | S |

### 6c: modules ([#1820](https://github.com/preck-dev/project-sisu/issues/1820))

| | What | Depends on | Size |
| --- | --- | --- | --- |
| 6c-1 | A module script has a record: compile, load what it requests, link, run. Servo goes on fetching the graph, and Boa's `ModuleLoader` answers from Servo's module map. Static `import`, cycles, top-level `await`, errors as on SpiderMonkey | nothing | L |
| 6c-2 | `import()` from modules, classic scripts, event handlers and timers; `import.meta`. `refuse_import` goes | 6c-1 | M |
| 6c-3 | JSON, CSS and text modules, with `Module::synthetic` | 6c-1 | S |
| 6c-4 | Import maps, integrity, and the content security policy for modules and `import()` | 6c-2 | M |

### 6d: structured cloning ([#916](https://github.com/preck-dev/project-sisu/issues/916))

| | What | Depends on | Size |
| --- | --- | --- | --- |
| 6d-1 | The serialiser in `preck-js`: bytes with a version number, the built-in types, errors. `structuredClone`, `postMessage` between windows, `history.state`. The reader trusts nothing, so a second review | nothing | L |
| 6d-2 | The platform objects that Servo clones | 6d-1 | M |
| 6d-3 | Transfer: ports, buffers, streams, bitmaps and the rest | 6d-1 | M |
| 6d-4 | IndexedDB's values; data of an older version of the format is read or refused, with a test | 6d-1 | M |

### 6e: windows and `Location` across origins ([#1821](https://github.com/preck-dev/project-sisu/issues/1821))

| | What | Depends on | Size |
| --- | --- | --- | --- |
| 6e-1 | Topic `host-objects` of our Boa: the host writes an object's internal methods. `InternalObjectMethods` is public today, but its fields are not. Second review of the design | nothing | M |
| 6e-2 | `WindowProxy` on it, for a frame of another script thread too. `cross-origin-objects/` with every difference explained. Second review | 6e-1 | L |
| 6e-3 | `Location` and `DissimilarOriginWindow` across origins. Second review | 6e-1, merges after 6e-2 | M |
| 6e-4 | The marks that are left; `the-window-object/` and `windows/` to 90 %. About 255 of the 404 subtests that 6e's directories lack are in tests whose windows report by message | 6e-2, 6e-3, **6d-1** | M |

### The check

**6-check.** `milestone-6-check.md`: the directories on both builds of one commit, crashes, the count of marks, what Windows covers. After 6a to 6e. Size M.

## 3. Milestone 7

| | What | Depends on | Size |
| --- | --- | --- | --- |
| 7-1 | [#1822](https://github.com/preck-dev/project-sisu/issues/1822), smaller than its text: the library functions that `PRECK.md` lists as not stopped (a search for a long needle, `BigInt`, `Object.freeze`, `eval` of a long text), the time until a script stops, the same with content processes | nothing | M |
| 7-2 | **Dedicated workers** ([#1827](https://github.com/preck-dev/project-sisu/issues/1827)). A context and a heap on the worker's thread; `importScripts`; `terminate()` ends an endless loop within a second, and so does closing the page; many workers started and ended leave no live DOM object and no thread. `workers/` (dedicated) to 90 %, and from then on the `.worker` variants of every other directory count | 6d-1; the thread, the context and the end can be written before | L |
| 7-3 | Module workers, `import()` in a worker | 7-2, 6c-2 | S |
| 7-4 | Shared workers | 7-2, 6d-3 | M |
| 7-5 | Service workers and paint worklets with their preferences on: they run or are refused, and nothing crashes. Both are off by default, so this does not hold up the switch | 7-2, 6d-3 | S |
| 7-check | `milestone-7-check.md` | 7-1 to 7-4 | S |

## 4. Milestone 8: WebAssembly

8-1 and 8-2 are [#1828](https://github.com/preck-dev/project-sisu/issues/1828).

| | What | Depends on | Can start now? | Size |
| --- | --- | --- | --- | --- |
| 8-1 | A design note: who allocates a memory (`MemoryCreator` or Wasmtime), how a growing memory detaches its buffer, how a call crosses with Wasmtime's `Send + Sync` made safe in one place, what a trap and an interrupt become. Second review | nothing | **Yes** | S |
| 8-2 | `WebAssembly` as WebIDL: `validate`, `compile`, `instantiate`, `Module`, `Instance`, functions in both directions, errors, on Pulley | 8-1 | **Yes** | L |
| 8-3 | `Memory`, sharing its bytes with the instance, and `Table` and `Global` | 8-2, 6a-1 | No | M |
| 8-4 | `externref`, `Tag`, `Exception`; a cycle through both collectors is looked for on real pages (risk R7) | 8-2 | No | M |
| 8-5 | The streaming forms, the content security policy, and a `Module` in a message | 8-2, 6d-1 | No | S |
| 8-check | `wasm/jsapi/` and `wasm/webapi/` under the ban on new machine code, against the default build (section 7, point 2) | 8-1 to 8-5 | No | S |

Until 8-2 is in, `WebAssembly` is not defined on Boa, and a page that needs it does not work.

## 5. Milestone 9: a second world

| | What | Depends on | Can start now? | Size |
| --- | --- | --- | --- | --- |
| 9-1 | A script runs in a world of its own on a real page: a global for it (a second wrapper of the page's own `Window`, see [extensions.md](../extensions.md#22-whose-global-object-is-it)), its `document` is the page's, the probe's checks as tests, nothing left at the end | nothing | **Yes**, but nobody waits for it | M |
| 9-2 | What the second world sees of other windows, and a user script that runs in it | 9-1, 6e-2 | No | M |

## 6. Milestone 10: the switch

| | What | Depends on | Can start now? | Size |
| --- | --- | --- | --- | --- |
| 10-1 | **The window on Boa** ([#1829](https://github.com/preck-dev/project-sisu/issues/1829)). `preck-shell` gets the features `spidermonkey` (default) and `boa`, as `servoshell` has them; CI checks it; it opens a page and passes its smoke test, with content processes, on Linux and Windows | nothing | **Yes** | M |
| 10-2 | **The target sites on both builds** ([#1830](https://github.com/preck-dev/project-sisu/issues/1830)). The first 50 of the list: does each open, what does the console say, what looks different, by cause. Run once now for the causes, again for the gate | nothing for the first run; most sites with modules wait for 6c | **Yes** | M |
| 10-3 | **The whole web platform run on both builds,** against the gate's 95 %, with a list of what falls short, by directory. Reference tests with script are in it; those without script are done | nothing | **Yes** | M |
| 10-4 | The ban on new machine code on Windows: the page tests on Boa in a content process with `ProhibitDynamicCode` | 10-1 | Then | S |
| 10-5 | Speed and memory in the window: a page load of the target sites on both builds, the collection pause on them (risk R3), and memory for each tab. The release's profile is recorded with Boa | 10-1, 10-2 | Then | M |
| 10-6 | The switch: `boa` is the default. The pull request holds the gate's results. The release after it can be taken back: what it writes to a profile is read, or ignored without harm, by the version before | the gate | No | M |
| 10-7 | The removal, after one monthly merge on the new default: the feature `spidermonkey`, `mozjs`, the generator's other back end, the JavaScript debugger | 10-6 | No | L |

## 7. Where the plan no longer holds

1. **Milestone 9 should not come before the switch.** The plan has milestone 10 wait for 6 to 9. Nothing in the gate needs a second world, SpiderMonkey's build has none, and only extensions use it, which are phase 4. *Change:* milestone 10 depends on 6, 7 and 8.
2. **The gate's baseline cannot judge WebAssembly.** It is SpiderMonkey with its compilers off, which runs no WebAssembly: 25 of 2,414 subtests of `wasm/` pass there ([`baseline/wpt-nojit.tsv`](baseline/wpt-nojit.tsv)). Boa would pass that line without a `WebAssembly` object. *Change:* `wasm/` is held against the default build.
3. **"3 times" for the kernels is met, and says little about pages.** It is 1.8 times today; the 6.2 of the plan is from before the work on speed ([`distance.md`](distance.md), section 3). *Change:* keep the 3 for the kernels, and add a line for pages: **a first visit to the heavy sites takes no more than 1.5 times SpiderMonkey without compilers**. That is what a person waits for, and it is what [`boa-speed.md`](../boa-speed.md) measures already.
4. **"Every directory at 95 %" needs a floor.** In a directory with 15 subtests one failure is 7 %. *Change:* a directory with fewer than 100 subtests may fall short by up to five, each named.
5. **`SharedArrayBuffer` and `Atomics` between threads leave milestone 7.** Pages do not have them on SpiderMonkey's build either (`sharedMemoryAndAtomics_ = false`; Boa's `remove_shared_memory` does the same). On either engine they need cross-origin isolation first. *Change:* an issue of its own, after the switch.
6. **The 32 collections can stay on proxies.** The plan moves them to internal methods in 6e. A read through the proxy costs 6 times a read of an array, and the limit set for this was 50 ([`proxies.md`](proxies.md)). *Change:* it is work on speed, and leaves milestone 6. [#1998](https://github.com/preck-dev/project-sisu/issues/1998) did it for that reason.
7. **"Before a public release nothing depends on that"** (plan, 4.4, on data stored through SpiderMonkey) is over: releases are public. IndexedDB is off in them (`dom_indexeddb_enabled`), so nothing is stored yet. *Change:* it stays off until 6d-4 is in, or data written by SpiderMonkey's build is dropped knowingly at the switch.
8. **"No test crashes that does not crash on the baseline"** holds as it is. Milestone 5's "crashes on none" was stricter than the gate, and was missed only by 8 tests that crash on both builds.
9. **90 % for milestones 6 to 8 stays.** Milestone 5 reached 92 to 99.9 %, so it is no hard limit; it is the point where the next milestone can build on the part, and the gate asks for 95 %.

## 8. Order

| Wave | Issues | Starts when |
| --- | --- | --- |
| 1 | X1, 6a-1, 6a-3, 6b-1, 6b-2, 6c-1, 6d-1, 6e-1, 7-1, 8-1, 10-1, 10-2 (first run), 10-3 | now |
| 2 | 6a-2, 6c-2, 6c-3, 6d-2, 6d-3, 6d-4, 6e-2, 7-2, 8-2, X2 | their first parts are merged |
| 3 | 6b-3, 6c-4, 6e-3, 6e-4 (also after 6d-1), 7-3, 7-4, 7-5, 8-3, 8-4, 8-5, 10-4, 10-5 | wave 2 |
| 4 | the three checks, the gate, 10-6; one monthly merge later 10-7 | wave 3 |

**The longest chain** is 6d-1, 7-2 or 6d-3, 7-4, then the checks and the gate. Milestone 8 is the second: 8-1, 8-2, 8-3, with 6a-1 beside it.

**Changes to our Boa:** 6a-1, 6c-1 perhaps, 6e-1 and 7-1. Each moves the pin, and each move runs every check, so topics that are ready together move it together.

## 9. What can go wrong

| Risk | What would show it, and what then |
| --- | --- |
| 6d-1 grows, and all of milestone 7 waits | It is split: the values that JavaScript itself has first, `history.state` and errors after |
| Boa's loader wants a `Future` where Servo calls back when a fetch ends | 6c-1's first day. Then our Boa gets a loader that is called back, as a topic |
| `host-objects` lets a host break what the engine relies on (its inline caches look objects up by shape) | 6e-1's design says which caches such an object is kept out of, and a test reads each of its properties twice |
| WebAssembly on Pulley is too slow for the sites that use it | 10-2 shows whether any of the first 50 needs it. The way out is the compiler in its own process ([`boa-machine-code.md`](../boa-machine-code.md)) |
| The whole run takes too long to repeat | It takes three and a half hours on four of GitHub's machines ([`whole-run.md`](whole-run.md)); it runs before the gate and after each milestone, not for each pull request |
