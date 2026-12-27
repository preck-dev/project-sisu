<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What WebAssembly on Boa leaves out: who uses it, what it would take, and when

- **Status:** proposed; the designs below are read by the Senior before anything is switched on
- **Date:** 27 December 2026
- **Issue:** [#2092](https://github.com/preck-dev/project-sisu/issues/2092)
- **Builds on:** [milestone 8](milestone-8.md), sections 3, 7 and 9

## In short

| Feature | Seen on the target sites | Another way when it is missing | Worth it | When |
| --- | --- | --- | --- | --- |
| Garbage-collected types (struct, array, `i31`) | none | mostly yes (JavaScript builds) | yes | after the switch |
| JavaScript string built-ins | none | yes (the same builds, or functions of the page's own) | with garbage collection | after the switch |
| Promise integration (JSPI) | none | only if the program ships a second build | yes, but not buildable yet | after the switch |
| 64-bit memories | none | yes (32-bit builds) | no, while a realm has 2 GiB | not planned |

**Recommendation: none of them before the switch to Boa.**

## 1. Who uses them

### The target sites

The scripts that each front page of the 200 target sites loaded were recorded on 23 December 2026 and searched. 174 sites gave scripts, 87 of them among the first 100.

| | First 100 | All 200 |
| --- | --- | --- |
| Sites with a script that names `WebAssembly` or holds a module | 19 | 46 |
| A module in a script that needs garbage collection, a 64-bit memory or string built-ins | 0 | 0 |
| A script that names `Suspending`, `promising`, `wasm:js-string` or a 64-bit address type | 0 | 0 |

**What this cannot say.** It is one visit of each front page, not signed in: what a program loads after a click or a sign-in is not there. A module that is fetched as a file of its own was not recorded. 14 sites name such a file; only the four of one video site were fetched and read, and they need none of the features.

### Kinds of programs

| Kind | Needs | Without it |
| --- | --- | --- |
| Flutter applications compiled with `--wasm` | garbage collection, string built-ins, `exnref` | a JavaScript build in the same release, chosen by detection at start ([Flutter](https://docs.flutter.dev/platform-integration/web/wasm)) |
| Kotlin applications (Kotlin/Wasm, Compose) | garbage collection; by default the legacy exception instructions too | a JavaScript build only if the developer turned on the compatibility mode ([Kotlin](https://kotlinlang.org/docs/web-overview.html)) |
| Large Java programs, such as the calculation engine of Google's Sheets | garbage collection | the same source compiled to JavaScript; Sheets ran that way before ([web.dev](https://web.dev/case-studies/google-sheets-wasmgc)) |
| Large C++ programs that wait for the page (ports built with Emscripten) | JSPI, or none with Asyncify | what the program was built with: a build that uses JSPI alone does not run ([Emscripten](https://emscripten.org/docs/porting/asyncify.html)) |
| Programs that outgrow 4 GiB (large data, 3D, provers) | 64-bit memory | their 32-bit build, for example [SciChart](https://scichart.com/documentation/js/v6/2d-charts/surface/larger-datasets-with-wasm64) |

**Detection works today.** `validate` answers `false` for a module with a feature that is off, and our `WebAssembly` takes no compile options, so the usual test for string built-ins answers "not there". A feature that is switched on half right is worse than one that is off: programs would leave their JavaScript build for it.

## 2. `wasm/core/`

The harness that the tests of this directory share needs two features that are off, whatever a test is about: it makes a 64-bit table for every file, and the modules with which it checks results declare types of garbage collection. [`tests/boa/wasm-core/run.py`](../../../tests/boa/wasm-core/run.py) changes the harness so that it needs neither, and raises the limits on instances and compiled code, which its thousands of modules in one realm pass. It says how to run both builds.

Run on 27 December 2026 on Linux, on `dev` at a7ca1e3a47 (compilation in a process of its own), the patched harness in both builds. Boa's run has the fix of section 4 too. The figures count subtests; "Boa passes" is among those that SpiderMonkey's build passes.

| Directory | Files | SpiderMonkey passes | Boa passes of those |
| --- | --- | --- | --- |
| `.` | 97 | 66,128 | 65,972 |
| `bulk-memory` | 8 | 8,134 | 8,130 |
| `exceptions` | 5 | 226 | 194 |
| `multi-memory` | 41 | 1,506 | 1,506 |
| `relaxed-simd` | 7 | 322 | 322 |
| `simd` | 59 | 100,827 | 100,827 |
| **Features that are on** | **217** | **177,143** | **176,951 (99.89%)** |
| `gc` (off) | 17 | 1,250 | 259 |
| `memory64` (off) | 26 | 10,312 | 7,656 |

The 192 that are lost with the features that are on are in 10 files.

What Boa does not pass outside `gc/` and `memory64/` is in files whose modules use what the garbage collection proposal added: its types, recursion groups and subtypes, and `global.get` of an earlier global of the same module in a constant expression. Most other failures in those files follow from a module that was refused.

## 3. Designs

### 3.1 Garbage-collected types

- **The collector.** Ours is deferred reference counting (`gc-drc`), chosen for `externref` alone. It does not collect cycles, which every program of an object-oriented language makes. Switching garbage collection on therefore starts with Wasmtime's copying collector (`gc-copying`, its default since release 46). Its stop is the whole heap, and it uses half of the heap at a time.
- **Cycles between script and WebAssembly.** An object of Wasm that script holds is a root for Wasmtime; a JavaScript value that Wasm holds is a root for Boa. A cycle through both is seen by neither and lives as long as the realm (risk R7, as for `externref` today). We accept that; the limits below bound it. A collector for both would be a change to Boa and to Wasmtime.
- **An object in script** is a new exotic object with no properties and no prototype, that cannot be extended, as the JavaScript interface has it. It holds an owned root, given up when Boa collects the object. `i31` crosses as a number.
- **Open: the same object must be the same object.** A struct that crosses twice must give one JavaScript object. A copying collector moves it, and Wasmtime's public interface gives no key to put in a map, only a comparison of two references. A list that is searched is quadratic. This has to be solved, or asked of Wasmtime by a person, before any code.
- **Limits.** The heap counts with the linear memories of the realm (2 GiB) and the process (4 GiB), as what `externref` makes it grow by does today. Today it is reserved at 16 MiB and never moves; proposed: reserve 1 GiB for each store that uses a type of this feature, of which half is usable. A full heap traps (`RuntimeError`). The counts of section 7 of milestone 8 that are about references are looked at again, since the bridge's own runs of the collector were written for reference counting.
- **Two realms.** A reference belongs to one store. In another realm it is an `externref` and fails a cast, which the standard allows. A known difference.
- **The interpreter** needs no barriers for the copying collector. A collection is not stopped by an interrupt. Speed is unmeasured: the program has to beat its own JavaScript build on Boa to be worth choosing, and Pulley is about ten times slower than compiled code.
- **Review.** The collector is new code that handles memory of a page's making, and Wasmtime's advisories name it (48.0.12 mends one). Fuzzing of the boundary comes before the preference.

### 3.2 JavaScript string built-ins

Only programs of 3.1's languages use them, and two of the functions take arrays of that feature, so they come after it. `compile`, `validate`, `instantiate` and `Module` take the compile options (`builtins`, `importedStringConstants`). The functions are host functions of the bridge over `externref`; an import of `wasm:js-string` is then not looked up in the import object. No limit of their own: a string is Boa's and counts there. Each call crosses into the host, where other browsers inline it; measure that against a program that brings its own functions before switching it on.

### 3.3 Promise integration (JSPI)

A page may have many computations suspended at once in one instance, and resume them in any order. Our bridge is a stack: a call that enters must leave before the one below it. Wasmtime's `call_async` suspends on a separate native stack but holds the store for as long as the call is suspended, so a second call into the same instance has no store to use. Its stack switching is not finished (x86-64 Linux only). **Not to be built now;** looked at again when Wasmtime offers suspension without holding the store. A design then has to say what a suspended stack costs, how many there may be, and what happens to them when the page is left.

### 3.4 64-bit memories

**Not worth it.** A realm may have 2 GiB of linear memory and a process 4 GiB, so a 64-bit memory can hold nothing that a 32-bit one cannot. No target site uses one. If the limits rise above 4 GiB: the interpreter checks every access explicitly (there is no guard region to leave a check out with, and none today either), the address is added to the offset with an overflow check, which Wasmtime does; `Memory` and `Table` take `address: "i64"` and give and take `BigInt`; the limits count bytes and elements as they do now; a memory still never moves, so its reservation is its maximum, capped by the limit.

## 4. Before or after the switch

**After.** No front page of the target sites uses any of the four, the programs that do mostly carry a JavaScript build, and garbage collection is not to be had safely in less than a change of collector, an open question (3.1) and a review. What is lost at the switch, against SpiderMonkey's build: applications built in Kotlin without the compatibility mode, and programs built for JSPI alone.

**Before the switch, for the features that are on:** the one fault that `wasm/core/` found, a constant global of a narrower type that did not link, is mended with this document.

**One limit to watch.** A realm may make 1,000 instances, and an instance is never freed while its realm lives. SpiderMonkey has no such count. The test harness passes it; no target site was run to see whether it does. It shows as a `RangeError` (section 7 of milestone 8).

The order after the switch: garbage collection, then the string built-ins with it, then JSPI when Wasmtime allows it.
