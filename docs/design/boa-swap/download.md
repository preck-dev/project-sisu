<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Before Boa is in a download

- **Issue:** [#2118](https://github.com/preck-dev/project-sisu/issues/2118)
- **Date:** 27 December 2026, read from `dev` at `9a7ea3168c` (Boa pin `1bddf355`). Nothing was run or measured for this page; the record of the limits on the target sites was added on 28 December 2026.
- **Beside it:** [the gate for the switch](gate.md) asks whether pages work. This page asks what a person who downloads the browser may rely on. The points are those of the second review of [#2112](https://github.com/preck-dev/project-sisu/pull/2112).

## 1. In brief

**One thing must come before the first release built on Boa: `WebAssembly` off in it, unless content processes and their lockdown are on** ([#2131](https://github.com/preck-dev/project-sisu/issues/2131); decided 27 December 2026). Development builds keep it on. The cost: sites that use `WebAssembly` fail in that release, where 0.5.1 runs them. That is worse than today, and accepted.

**`WebAssembly` comes on in a later release, together with content processes and their lockdown on by default.** The audit of the lockdown comes first. With `WebAssembly` on in one process, two rows below would be worse than today (one process, fuzzing) and two have not been looked at (the wait, the packed folder on Windows 10). All four are dealt with in that later step (section 3).

**What is compared.** "Today" is release 0.5.1: a Windows zip of the window on SpiderMonkey. Its pages run in the window's own process, SpiderMonkey makes machine code there, `WebAssembly` and shared workers are on, service workers are off, and a page cannot open a window. "Boa" is `dev` with [#2112](https://github.com/preck-dev/project-sisu/pull/2112) (`WebAssembly` on), which is not merged yet. The rows compare with `WebAssembly` on, also where the first release will have it off.

**The rule:** what would be worse, or what nobody has looked at, comes before a download. Something that today's download lacks too is "equal" and does not, as long as no release relies on it: the audit of the lockdown is the main case.

## 2. The points

| Point | Today, released | On Boa | Verdict | Issue |
| --- | --- | --- | --- | --- |
| Content processes and lockdown on by default, or `WebAssembly` off while they are off | Both off, `WebAssembly` on. It is compiled to machine code in the one process, which holds every site | Both off. Compiled in a second process with limits on memory and time. The one process loads that reply and runs its code as it is. So a fault in Cranelift's Pulley back end, in Pulley, in Wasmtime's runtime or in the bridge reaches the process that holds every site. [Decision 0003](../../decisions/0003-boa-and-wasmtime.md) ("Pulley is tier 2") names the sandbox of the processes as the defence that counts, and it is off here. No script is compiled to machine code | **Worse** with `WebAssembly` on: the same reach as today, through less proven parts. Better only for a compile's memory and time. So it is off in the first release | [#2131](https://github.com/preck-dev/project-sisu/issues/2131) |
| Audit of the lockdown | Not audited; off | The same lockdown of content processes, not audited; off. The compiler's own lockdown is new with Boa and not audited either | **Equal**, because no release relies on either lockdown: `WebAssembly` is off in the first release, and the compiler's reply is run as it is, so the compiler's lockdown does not protect the one process. A release with content processes and `WebAssembly` on relies on them: then the audit, the compiler's lockdown included, comes before the download | [#1595](https://github.com/preck-dev/project-sisu/issues/1595) |
| A limit of threads for the compiler on Windows | No compiler process, so no such limit | 16 on Windows, counted by the first process every 100 ms ([what that does not hold](../process-broker/1990-compiler.md)). Linux allows no new thread | **Better** | [#2124](https://github.com/preck-dev/project-sisu/issues/2124) |
| The share of [#2070](https://github.com/preck-dev/project-sisu/issues/2070) without content processes | No share: no limit of ours on what one page has compiled | Turns by web view, and at most 64 MiB of waiting modules for a tab. A window that a page opens would have its own turn, but the released window opens none. How long another tab waits is not measured: on Boa two compiles run at once in the whole browser, each for up to 180 s | **Better** for memory. **Not looked at** for the wait | [#2125](https://github.com/preck-dev/project-sisu/issues/2125) |
| Managers of workers apart for each top-level site | By origin and private or not | The same code | **Equal** | [#2126](https://github.com/preck-dev/project-sisu/issues/2126) |
| A service worker's content security policy | Not asked; service workers off | The same | **Equal.** Before service workers are on by default on either engine | [#2115](https://github.com/preck-dev/project-sisu/issues/2115) |
| The limit of descriptors | Concerns content processes; off | The same; a compile adds two descriptors to an answer | **Equal** | [#2108](https://github.com/preck-dev/project-sisu/issues/2108) |
| A memory budget for each content process | None | None. `WebAssembly` has fixed counts, which SpiderMonkey's build has not: 2 GiB for a realm, 4 GiB and 1,000 memories for a process, here the whole browser | **Equal** as to a budget. With `WebAssembly` on, a page or many tabs could meet a count where today they get memory: section 3, the second table, order 5 | [#2127](https://github.com/preck-dev/project-sisu/issues/2127) |
| Realms that are given back | SpiderMonkey collects them | Measured for frames and pages ([#1889](https://github.com/preck-dev/project-sisu/issues/1889); local builds with a temporary counter, pull requests [1945](https://github.com/preck-dev/project-sisu/pull/1945) and [2000](https://github.com/preck-dev/project-sisu/pull/2000)). A frame added and removed 300 times: 1 window alive, SpiderMonkey 2 (memory +95 MB and +177 MB). A frame given a new `srcdoc` 100 times: 2 and 2. A [page test](../../../tests/boa/window-proxy/formatted-date.html) checks one case of a replaced `srcdoc` on Linux. Frames that hold `WebAssembly` memories are given back too ([#2120](https://github.com/preck-dev/project-sisu/issues/2120); [milestone 8](milestone-8.md), section 7). On the 100 target sites, one short visit each with content processes on, no content process met a fixed count ([the gate](gate.md), section 2.1; `dev` at `d69baf7cda`). One process for the whole browser was not tried, and neither were a long session and many tabs | **Equal**, with memories too | [#2120](https://github.com/preck-dev/project-sisu/issues/2120) |
| The slow shapes of modules in release checks, both systems | No limit on a compile, and no such test | The limits are tested in the checks on both systems with a few modules. The test of all shapes is ignored there and runs for every release, in a release build, on Linux and Windows (`Release checks`). Every shape ended within the limits on both ([27 December 2026](../../measurements/wasm-module-shapes.md)) | **Better** | [#2121](https://github.com/preck-dev/project-sisu/issues/2121) |
| Who follows the security notices, and how fast | [A scheduled check](../../security-releases.md), goal 3 days | The same check watches Wasmtime (with Cranelift) and Boa. But we run Pulley, a tier 2 target: a fault there [need not get an advisory](../../decisions/0003-boa-and-wasmtime.md). So every patch release is read within a day, and one that mends a fault in Pulley is taken with or without an advisory, [with the same goal of 3 days](../../security-releases.md#a-patch-release-of-wasmtime) | **Equal** as to the time | [#2123](https://github.com/preck-dev/project-sisu/issues/2123) |
| Fuzzing of the bridge | Mozilla fuzzes SpiderMonkey, its `WebAssembly` API included | The bridge between Boa and Wasmtime is ours. It has [two fuzz targets](fuzzing.md); the long runs are not made | **Worse** | [#2122](https://github.com/preck-dev/project-sisu/issues/2122) |
| A check that compiles a module from the packed folder | The compiler is inside the program | The compiler is a second program. The release workflow builds and packs it, and compiles a module from the unzipped zip. A release has `WebAssembly` only with content processes and the lockdown ([#2131](https://github.com/preck-dev/project-sisu/issues/2131)), so the module is compiled that way. Without the compiler every module is a `RangeError`. On a desktop Windows 11 (a virtual machine) the module compiled under the lockdown, from a package built once without a recorded profile ([#2119](https://github.com/preck-dev/project-sisu/issues/2119)); Windows 10 is not tried | **Not looked at** on Windows 10 | [#2119](https://github.com/preck-dev/project-sisu/issues/2119) |
| The policy's tests on Windows and with content processes | No web platform tests of it in the checks | With #2112: the page test `wasm-compile`, which tries refusals, on both systems, in one process and locked down; the web platform tests on Linux in one process | **Better** | [#2128](https://github.com/preck-dev/project-sisu/issues/2128) |

## 3. The order

**Before the first release built on Boa:**

| Order | What | Issue | Why here |
| --- | --- | --- | --- |
| 1 | `WebAssembly` off in the release, on in development builds | [#2131](https://github.com/preck-dev/project-sisu/issues/2131) | With it off, what is worse or not looked at in section 2 does not reach the person who downloads: all of it is about `WebAssembly` |

**Before the release that turns `WebAssembly` on,** with content processes and their lockdown on by default:

| Order | What | Issue | Why here |
| --- | --- | --- | --- |
| 1 | The audit of the lockdown, the compiler's included | [#1595](https://github.com/preck-dev/project-sisu/issues/1595) | The release relies on it |
| 2 | A memory budget for each content process | [#2127](https://github.com/preck-dev/project-sisu/issues/2127) | Not needed before content processes are the default; needed before `WebAssembly` on Boa is in a download. The fixed counts stay until then |
| 3 | The limit of descriptors | [#2108](https://github.com/preck-dev/project-sisu/issues/2108) | It concerns content processes, and a compile adds two to an answer |
| 4 | The compiler in the release package, and a module compiled from that package, also on a desktop Windows | [#2119](https://github.com/preck-dev/project-sisu/issues/2119) | Without it the download has no working `WebAssembly` |
| 5 | Done: the `WebAssembly` memories of removed frames are given back, and no target site met a fixed count ([#2106](https://github.com/preck-dev/project-sisu/issues/2106)) | [#2120](https://github.com/preck-dev/project-sisu/issues/2120) | Kept, so that the numbers of the others stay |
| 6 | All shapes in a release build, on Windows too | [#2121](https://github.com/preck-dev/project-sisu/issues/2121) | The test exists |
| 7 | How long a compile of another tab waits, measured on both engines | [#2125](https://github.com/preck-dev/project-sisu/issues/2125) | A bad figure means work on the turns |
| 8 | A shorter time for a patch release of Wasmtime that mends a fault in Pulley | [#2123](https://github.com/preck-dev/project-sisu/issues/2123) | The rule is [written down](../../security-releases.md#a-patch-release-of-wasmtime) |
| 9 | The bridge fuzzed | [#2122](https://github.com/preck-dev/project-sisu/issues/2122) | Takes longest, so it starts beside the others |

Later, in this order: workers apart by top-level site ([#2126](https://github.com/preck-dev/project-sisu/issues/2126)), [#2115](https://github.com/preck-dev/project-sisu/issues/2115) (before service workers are on by default), the policy's tests ([#2128](https://github.com/preck-dev/project-sisu/issues/2128)) and a share for a window that a page opened, in one process ([#2125](https://github.com/preck-dev/project-sisu/issues/2125), before the window opens windows for pages). The audit ([#1595](https://github.com/preck-dev/project-sisu/issues/1595)) is not among these: it is number 1 of the release that turns `WebAssembly` on, the compiler's lockdown included, and no text calls `--sandbox` a boundary before it.

**When content processes become the default,** read the rows on the descriptors, the memory budget and the share again: they were compared with content processes off.

