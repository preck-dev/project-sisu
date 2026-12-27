<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Before Boa is in a download

- **Issue:** [#2118](https://github.com/preck-dev/project-sisu/issues/2118)
- **Date:** 27 December 2026, read from `dev` at `9a7ea3168c` (Boa pin `1bddf355`). Nothing was run or measured for this page.
- **Beside it:** [the gate for the switch](gate.md) asks whether pages work. This page asks what a person who downloads the browser may rely on. The points are those of the second review of [#2112](https://github.com/preck-dev/project-sisu/pull/2112).

## 1. In brief

**Six things must come before the first release built on Boa.** Three would be worse than today, three nobody has looked at. Everything else is equal or better, and is named here and left for later.

**What is compared.** "Today" is release 0.5.1: a Windows zip of the window on SpiderMonkey. Its pages run in the window's own process, SpiderMonkey makes machine code there, `WebAssembly` and shared workers are on, service workers are off, and a page cannot open a window. "Boa" is `dev` with [#2112](https://github.com/preck-dev/project-sisu/pull/2112) (`WebAssembly` on), which is not merged yet.

**The rule:** what would be worse, or what nobody has looked at, comes before a download. Something that today's download lacks too is "equal" and does not, even if nobody has done it: the audit of the lockdown is the main case.

## 2. The points

| Point | Today, released | On Boa | Verdict | Issue |
| --- | --- | --- | --- | --- |
| Content processes and lockdown on by default, or `WebAssembly` off while they are off | Both off, `WebAssembly` on. It is compiled to machine code in the one process, which holds every site | Both off. Compiled in a second process with limits on memory and time, then loaded into the one process. No script is compiled to machine code | **Better.** `WebAssembly` need not be off. New with Boa: the loading of what the compiler sends, and Wasmtime's runtime | none needed |
| Audit of the lockdown | Not audited; off | The same lockdown, not audited; off. The compiler's own lockdown is not audited either, and belongs in the same audit | **Equal** | [#1595](https://github.com/preck-dev/project-sisu/issues/1595) |
| A limit of threads for the compiler on Windows | No compiler process, so no such limit | None; the job limits memory and processor time. Linux allows no new thread | **Better** | [#2124](https://github.com/preck-dev/project-sisu/issues/2124) |
| The share of [#2070](https://github.com/preck-dev/project-sisu/issues/2070) without content processes | No share: no limit of ours on what one page has compiled | Turns by web view, and at most 64 MiB of waiting modules for a tab. A window that a page opens would have its own turn, but the released window opens none. How long another tab waits is not measured: on Boa two compiles run at once in the whole browser, each for up to 180 s | **Better** for memory. **Not looked at** for the wait | [#2125](https://github.com/preck-dev/project-sisu/issues/2125) |
| Managers of workers apart for each top-level site | By origin and private or not | The same code | **Equal** | [#2126](https://github.com/preck-dev/project-sisu/issues/2126) |
| A service worker's content security policy | Not asked; service workers off | The same | **Equal.** Before service workers are on by default on either engine | [#2115](https://github.com/preck-dev/project-sisu/issues/2115) |
| The limit of descriptors | Concerns content processes; off | The same; a compile adds two descriptors to an answer | **Equal** | [#2108](https://github.com/preck-dev/project-sisu/issues/2108) |
| A memory budget for each content process | None | None. `WebAssembly` has fixed counts, which SpiderMonkey's build has not: 2 GiB for a realm, 4 GiB and 1,000 memories for a process, here the whole browser | **Equal** as to a budget. A page or many tabs could meet a count where today they get memory: section 3, order 2 | [#2127](https://github.com/preck-dev/project-sisu/issues/2127) |
| Realms that are given back | SpiderMonkey collects them | Measured for frames and pages ([#1889](https://github.com/preck-dev/project-sisu/issues/1889); local builds with a temporary counter, pull requests [1945](https://github.com/preck-dev/project-sisu/pull/1945) and [2000](https://github.com/preck-dev/project-sisu/pull/2000)). A frame added and removed 300 times: 1 window alive, SpiderMonkey 2 (memory +95 MB and +177 MB). A frame given a new `srcdoc` 100 times: 2 and 2. A [page test](../../../tests/boa/window-proxy/formatted-date.html) checks one case of a replaced `srcdoc` on Linux. Not measured: frames that hold `WebAssembly` memories, and the fixed counts on real sites | **Equal** for frames and pages. **Not looked at** with memories | [#2120](https://github.com/preck-dev/project-sisu/issues/2120) |
| The slow shapes of modules in release checks, both systems | No limit on a compile, and no such test | The limits are tested in the checks on both systems with a few modules. The test of all shapes is ignored there, was run by hand on Linux, and no run on Windows is recorded | **Not looked at** on Windows, the system of the download | [#2121](https://github.com/preck-dev/project-sisu/issues/2121) |
| Who follows the security notices, and how fast | [A scheduled check](../../security-releases.md), goal 3 days | The same check watches Wasmtime (with Cranelift) and Boa. But we run Pulley, a tier 2 target: a fault there [need not get an advisory](../../decisions/0003-boa-and-wasmtime.md). The rule for such a patch release (section 4 of that record, "When") is the next monthly merge of Servo, and whoever moves the pin reads the notes for Pulley | **Worse** for Pulley only | [#2123](https://github.com/preck-dev/project-sisu/issues/2123) |
| Fuzzing of the bridge | Mozilla fuzzes SpiderMonkey, its `WebAssembly` API included | The bridge between Boa and Wasmtime is ours and is not fuzzed | **Worse** | [#2122](https://github.com/preck-dev/project-sisu/issues/2122) |
| A check that compiles a module from the packed folder | The compiler is inside the program | The compiler is a second program. The release workflow neither builds nor packs it, and no check compiles from a packed folder. Without it every module is a `RangeError`. Its lockdown is not tried on a desktop Windows | **Worse** | [#2119](https://github.com/preck-dev/project-sisu/issues/2119) |
| The policy's tests on Windows and with content processes | No web platform tests of it in the checks | With #2112: the page test `wasm-compile`, which tries refusals, on both systems, in one process and locked down; the web platform tests on Linux in one process | **Better** | [#2128](https://github.com/preck-dev/project-sisu/issues/2128) |

## 3. The order

Before the first release built on Boa:

| Order | What | Issue | Why here |
| --- | --- | --- | --- |
| 1 | The compiler in the release package, and a module compiled from that package, also on a desktop Windows | [#2119](https://github.com/preck-dev/project-sisu/issues/2119) | Without it the download may have no working `WebAssembly` at all |
| 2 | `WebAssembly` memories of removed frames given back, measured; the `RangeError`s of the fixed counts recorded on the target sites ([#2106](https://github.com/preck-dev/project-sisu/issues/2106)) | [#2120](https://github.com/preck-dev/project-sisu/issues/2120) | Could need work in the engine or in the DOM |
| 3 | All shapes in a release build, on Windows too | [#2121](https://github.com/preck-dev/project-sisu/issues/2121) | The test exists |
| 4 | How long a compile of another tab waits, measured on both engines | [#2125](https://github.com/preck-dev/project-sisu/issues/2125) | A bad figure means work on the turns |
| 5 | A shorter time for a patch release of Wasmtime that mends a fault in Pulley | [#2123](https://github.com/preck-dev/project-sisu/issues/2123) | A few lines in two documents |
| 6 | The bridge fuzzed | [#2122](https://github.com/preck-dev/project-sisu/issues/2122) | Takes longest, so it starts beside 1 to 5 |

Later, in this order: the audit ([#1595](https://github.com/preck-dev/project-sisu/issues/1595), before any text calls `--sandbox` a boundary), the memory budget ([#2127](https://github.com/preck-dev/project-sisu/issues/2127), before content processes are the default), workers apart by top-level site ([#2126](https://github.com/preck-dev/project-sisu/issues/2126)), [#2108](https://github.com/preck-dev/project-sisu/issues/2108), [#2115](https://github.com/preck-dev/project-sisu/issues/2115), the policy's tests ([#2128](https://github.com/preck-dev/project-sisu/issues/2128)), a share for a window that a page opened, in one process ([#2125](https://github.com/preck-dev/project-sisu/issues/2125), before the window opens windows for pages) and the compiler's threads ([#2124](https://github.com/preck-dev/project-sisu/issues/2124)).

**When content processes become the default,** read the rows on the audit, the descriptors, the memory budget and the share again: "off in both" is why they can wait.

[Milestone 8](milestone-8.md), section 10, still has a row "Boa frees no realm". The engine of today's pin does collect them, and the browser gives back removed frames (section 2); #2120 corrects the row when it has measured the memories.
