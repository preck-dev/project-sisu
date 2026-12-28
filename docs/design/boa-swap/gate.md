<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The gate for the switch, line by line

- **Issues:** [#2069](https://github.com/preck-dev/project-sisu/issues/2069), and [#2106](https://github.com/preck-dev/project-sisu/issues/2106) for the figures below
- **Date:** 28 December 2026
- **The gate:** [the plan](../boa-swap.md), section 5, milestone 10, as changed by [milestones 6 to 10](milestone-6.md), section 7.
- This page holds today's figures. [How far it is to the switch](distance.md) keeps the earlier ones and their detail.
- **The second page:** [before Boa is in a download](download.md), what a person who downloads the browser may rely on ([#2118](https://github.com/preck-dev/project-sisu/issues/2118)).

## 1. In brief

**Recommendation: switch `dev` to Boa, with the exceptions below accepted by name, after two things:** the next move of the Boa pin, and site 88 answering on Boa ([#2200](https://github.com/preck-dev/project-sisu/issues/2200)). Lines 1 and 2 are not met as they are written; what they lack is narrow and known. This is about the engine that `dev` is built with. **A release built on Boa is a separate step:** [download.md](download.md), section 3 (`WebAssembly` off while content processes are off).

| Line | Verdict | The exception |
| --- | --- | --- |
| 1 | Not met | `wasm/` at 92.98 %; 204 of its 205 missing subtests are of features that are off on Boa |
| 2 | Not met | 3 tests end as `CRASH` on Boa only: two are too slow for a debug build, on the third SpiderMonkey's build runs out of time |
| 3 | Met, but for one site | Site 88 stops answering on Boa in some visits. Boa is slower: over 3 s later on 17 of 93 sites |
| 4, 5, 6 | Met | |
| 7 | Met, but for one stub | `CSS.paintWorklet`, off by default |

What speaks against switching now: a person notices the slower sites and the collector's long pauses (section 4).

## 2. The lines

All figures are of one commit of `dev`, `d4bec7ac98`, Boa pin `0861acbf`, with `WebAssembly` on; only the times until usable and the record of the limits of `WebAssembly` (section 2.1) are of later ones.

| # | The gate asks | Today | Met? | Open issues |
| --- | --- | --- | --- | --- |
| 1 | In every directory, 95 % of the subtests that SpiderMonkey's build passes (`wasm/` against the default build, counting `wasm/jsapi`, `wasm/webapi` and `wasm/serialization`; a directory with fewer than 100 subtests may lack five) | 95 of 96 directories ([run](https://github.com/preck-dev/project-sisu/actions/runs/52118469952), shared and service worker variants apart). **The exception: `wasm/`**, 2,717 of 2,922 (92.98 %; 93.7 % with all variants). Of the 205 missing, 120 are features that are off on Boa (garbage-collected types 70, promise integration 40, legacy exceptions 10), 84 are the `js-string` built-ins (off too) and 1 is in `webapi/`; without the 120 it is 96.97 %, without all 204 only that one is missing. The whole directory, `wasm/core/` included, has 30,126 of 192,410: its harness needs 64-bit memories and garbage-collected types (looked at in [#2092](https://github.com/preck-dev/project-sisu/issues/2092), closed: none of them before the switch, [which and why](wasm-features.md)) | No, one directory | |
| 2 | No test crashes that does not crash on the baseline | **3 tests, the exceptions by name**, none of them run again alone: `_webgl/conformance/uniforms/out-of-bounds-uniform-array-access.html` (33 subtests, a slow loop); `encoding/encodeInto-tail-unmodified.any.html` (1 subtest; 12.3 s in a debug build, limit 10 s); `dom/nodes/NodeList-static-length-getter-tampered-2.html` (1 subtest; SpiderMonkey's build runs out of time on it). 28 more crash on both builds, 2 on SpiderMonkey's only | No, 3 tests | [#2046](https://github.com/preck-dev/project-sisu/issues/2046), [#561](https://github.com/preck-dev/project-sisu/issues/561) |
| 3 | Real pages load, scroll and navigate; the target sites on both builds, the differences recorded | 93 of 100 sites are usable within 60 s on each build, the same 93. A first link worked on 61 sites on SpiderMonkey and 59 on Boa. No crash. Median time until usable 3.4 s and 4.0 s (a later commit, section 2.1). Scrolling was not tried (section 2.1) | Yes, but for site 88 | [#2200](https://github.com/preck-dev/project-sisu/issues/2200), [#2086](https://github.com/preck-dev/project-sisu/issues/2086), [#2140](https://github.com/preck-dev/project-sisu/issues/2140), [#2013](https://github.com/preck-dev/project-sisu/issues/2013) and [#2167](https://github.com/preck-dev/project-sisu/issues/2167) to [#2169](https://github.com/preck-dev/project-sisu/issues/2169) |
| 4 | The kernels' total at most 3 times SpiderMonkey without compilers | 1.35 times: 1,775 ms against 1,313 ms of processor time for the six kernels (medians of 5 runs; SpiderMonkey with its compilers: 206 ms) | Yes | |
| 5 | A first visit to the heavy sites at most 1.5 times SpiderMonkey without compilers | 1.15 times: 46.8 s against 40.6 s of processor time, added up over the 99 sites (medians of 5 runs; SpiderMonkey with its compilers: 30.6 s). Measured with `preck-js-measure`, not in the browser | Yes | [#561](https://github.com/preck-dev/project-sisu/issues/561) |
| 6 | Content processes start and load pages under the ban on new machine code, WebAssembly included | The push runs on this commit passed, [Linux](https://github.com/preck-dev/project-sisu/actions/runs/52115002259) and [Windows](https://github.com/preck-dev/project-sisu/actions/runs/52115002184). `tests/boa/wasm-compile` passed on both, in one process, with `--multiprocess` and with `--multiprocess --sandbox`; `wasm-shares` passed on both | Yes | |
| 7 | No "not yet ported" mark remains | 0 `// not yet ported` comments, 0 stubs and 0 pieces of glue not written in the generator's output. One stub is left in the scripting crates, marked `7`: `CSS.paintWorklet`, behind `dom_worklet_enabled` (off by default) | Yes, but for that one stub | [#2074](https://github.com/preck-dev/project-sisu/issues/2074) |

### 2.1 Line 3: the differences on the target sites

Release builds of `d4bec7ac98`, Linux, on Google's build machine, 28 December 2026, but for the times. Sites are named by their position in [the list](../../measurements/compatibility-target-sites.csv). The method is [`boa-sites.md`](../../measurements/boa-sites.md), section 1. What a person sees and the memory are of one pass, three sites at a time. An earlier attempt on this commit is not used: its script did not copy the `WebAssembly` compiler, so no module compiled. The script is mended, and a module is now compiled before each part.

**Times.** Of a later commit, `498513202f` (Boa pin `554f5a71`, with the change of [#2200](https://github.com/preck-dev/project-sisu/issues/2200)), the same day. Three visits each, a time is the median, one visit at a time, on a machine kept free of other jobs. One other job did run for a while; the sites measured then (28 to 46) were visited again, and only the second visits count. Load over one minute beside the 600 visits, the browser's own work included: median 1.5, at most 7.3. Usable within 60 s: 93 sites on each build, the same 93. Median of those sites: 3.4 s on SpiderMonkey, 4.0 s on Boa.

| Boa until usable, against SpiderMonkey, on the 93 sites usable in both | Sites | Positions |
| --- | ---: | --- |
| More than 1 s sooner | 3 | 16, 27, 34 |
| **Within 1 s** | **57** | |
| 1 to 3 s later | 16 | |
| **Over 3 s later** | **17** | 14, 28, 95, 100, 36, 78, 63, 22, 26, 40, 80, 77, 99, 84, 89, 94, 56 |

The pass of the night before, on `d4bec7ac98` and a busy machine (load median 7.0, up to 30), had 3, 53, 21 and 16, with medians of 3.9 s and 4.7 s. Commit, pin and load all differ, so the two do not show what any one of them changed.

The latest (SpiderMonkey and Boa, seconds): 14 (5.1 and 29.2), 28 (11.4 and 22.3), 95 (13.0 and 23.1), 100 (6.5 and 16.3), 36 (6.1 and 13.5). Of the 17, [#2086](https://github.com/preck-dev/project-sisu/issues/2086) names 14 and [#2013](https://github.com/preck-dev/project-sisu/issues/2013) 100. Three figures say less than they seem to:

- **95:** single visits spread from 9.7 to 22.1 s on SpiderMonkey, and on Boa one of the three did not get there.
- **26:** SpiderMonkey counted as usable on an earlier state of the page, with about a third of the text that Boa counted on.
- **88** is within 1 s, but in all visits on Boa and two of three on SpiderMonkey it counted on a first page of 265 characters. These visits end a few seconds after arrival, so they do not show whether the page stops answering later.

Never usable in either build: 20, 46, 51, 62, 71, 86, 91.

**The front pages by eye,** one picture of each build. 98 sites show the same page, block page, error page or human check, apart from what changes from visit to visit, and apart from what is named here:

- **88:** no picture on Boa. The page stopped answering in 2 visits of 3 in the pass for the pictures and memory, as it did in an [earlier run](../../measurements/boa-sites.md#7-the-fourth-run). Not reduced.
- **97:** the first picture is missing on Boa. After the consent dialogue both builds show the same page, with equal counts.
- **14:** Boa shows the page in dark colours, SpiderMonkey in light ones. Not looked into.
- **36:** the video at the top is black on Boa.
- **35, 37, 38, 57, 64:** human checks. In the picture, Boa still says it is verifying where SpiderMonkey shows the box to press.
- **45, 56:** no front page picture in either build; the linked page looks alike. Site 56 no longer shows its error page on Boa.

**Search and link** (first visit). The search field took text on 52 sites in each build (only SpiderMonkey: 88; only Boa: 83). A link worked on 61 and 59 (only SpiderMonkey: 29, 54, 88; only Boa: 44). No script thread panicked in either build.

**Memory** of all processes 12 s after the page is usable, shared pages divided among them (PSS), for each site the median of three visits:

| MiB | SpiderMonkey | Boa |
| --- | ---: | ---: |
| Median of the sites | 1,140 | 1,176 |
| All sites added up | 120,518 | 129,398 |
| Largest site | 2,976 | 3,885 |

Boa's largest is 97, in visits with many more processes (below).

Boa holds more on 86 of 100 sites (median difference 55 MiB), and 7 % more added up. More than 200 MiB more on 14, 23, 24, 39, 48, 78, 80, 88, 97, 99 and 100; the most on 97 (1,312 and 3,885) and 78 (1,497 and 2,502). More than 200 MiB less on 35, 37, 38, 57 and 64, the human checks. 97's figure goes with the number of processes in a visit, on either engine. In this pass Boa's three visits had 39, 39 and 6 processes (3,923, 3,885 and 1,657 MiB) and SpiderMonkey's 5 each (1,299 to 1,356 MiB). In the times pass, of the later commit, both builds' visits had 5 (SpiderMonkey 1,447 MiB, Boa 1,578, medians). In the pass for the limits, below, it was SpiderMonkey that had 40 processes (3,362 MiB) and Boa 5 (1,430). What starts the processes is not looked into.

**The limits of `WebAssembly`** ([#2120](https://github.com/preck-dev/project-sisu/issues/2120)). No site met one. This pass alone is of a later commit, `d69baf7cda` (Boa pin `b66d35d5`), which writes each limit that is met to the log: release build, the 100 sites once, three at a time, on Boa 93 usable. It is the front page and one link of each site, with content processes on (the default of `preck-headless`), so each fixed count was one content process's. One process for the whole browser was not tried, and the pass says nothing about a long session or many tabs. It does not count the sites that compiled a module; in the attempt without the compiler (above), 22 sites asked for one. Also with content processes, [`wasm-frames.html`](../../../tests/boa/window-proxy/wasm-frames.html) passed once on the same build: 100 of 100 frames made their memories and used them, and 1 removed frame was still alive after a collection (at most 3 may be).

## 3. The command for each line

1. and 2. The whole run, both builds of one commit: [the whole run](whole-run.md), section 5.
3. The target sites: [`boa-sites.md`](../../measurements/boa-sites.md), its section on repeating it.
4. and 5. `bench.py run OUT compatibility-target-sites.csv --label gate --runs 5 --count-runs 0 --first-only` with `PJM_BOA` and `PJM_SPIDERMONKEY`, the two release builds of `preck-js-measure` ([`boa-speed.md`](../boa-speed.md), section 1). `OUT` is the recording of the sites' scripts, which is not in the repository.
6. The `Windows build and test` part "servoshell on Boa" (the page tests of the window under the ban), and the job below.
7. The generator, then the count:

   ```sh
   cd components/script_bindings
   echo '{}' > /tmp/css.json   # the list of CSS properties changes no count
   PYTHONPATH="$(ls -d ../../third_party/WebIDL* ../../third_party/ply | tr '\n' ':')" \
       python3 codegen/run.py --engine boa /tmp/css.json /tmp/boa-glue
   cd ../..
   python3 docs/design/boa-swap/measure/stub_count.py /tmp/boa-glue --scripting
   ```

## 4. What the plan does not name

These trials are of earlier commits, named with each, and were not repeated by hand on `d4bec7ac98`. The push runs on `d4bec7ac98` passed (line 6). Tried on the window built on Boa. "Checks" means the steps of `Windows build and test` ([run](https://github.com/preck-dev/project-sisu/actions/runs/52031160666), `18c0fbfa6dc`) and of the Linux build; "job" means [`measure/window_on_boa.sh`](measure/window_on_boa.sh), a [job by hand](../../checks/jobs-by-hand.md).

"Job (Linux)" is [run 52039206039](https://github.com/preck-dev/project-sisu/actions/runs/52039206039) on `65084a3d1a`; the Linux checks are [run 52038000366](https://github.com/preck-dev/project-sisu/actions/runs/52038000366) on `cd530407c9`. All builds are debug builds.

| Tried | Windows | Linux |
| --- | --- | --- |
| Find in page and zoom | Works: checks (`find_page`) | Works: job (`find_page`) |
| Downloads | Works: checks (`downloads_page`) | Works: checks (`--check-downloads`) and job (`downloads_page`) |
| Private windows | Works: checks (self-check of a private window) | Works: checks (`--check-private`) |
| The blocker | Works: checks (`blocker_page`, `blocker_no_tab`) | Works: job (the same tests) |
| A profile that the other engine's window wrote: tabs, `localStorage` and a cookie, both ways, in one process and with content processes | Works: job, all trials ([run 52043430925](https://github.com/preck-dev/project-sisu/actions/runs/52043430925), `65084a3d1a`) | Works: job, all trials |
| The other page tests of `preck-shell`, in content processes under the test lockdown | All pass: checks | All pass but `zlib_names`, whose control does not hold on Boa ([#2075](https://github.com/preck-dev/project-sisu/issues/2075)) |

The Linux checks of those commits did not run the page tests of `preck-shell` on Boa. Since [#2209](https://github.com/preck-dev/project-sisu/issues/2209) they do: the part "page tests" builds the default engine, Boa, and [#2075](https://github.com/preck-dev/project-sisu/issues/2075) is closed.

**The longest pause** ([#2013](https://github.com/preck-dev/project-sisu/issues/2013), measured with young collections, [distance.md](distance.md#the-collector-with-young-collections)): on 14 sites the middle site's longest pause is 31 to 34 ms on Linux and 37 to 39 ms on Windows, the worst of all runs 196 and 490 ms; 0.8 to 3.6 times SpiderMonkey's where both collect. Above #2013's goal of 50 ms are four of the 14 on Linux and five or six on Windows, and all five heavier sites measured with them (190 to 1,248 ms). The plan has no line for it. A person notices it as a page that does not scroll or answer. Since the pin to `263aa912`, full collections that are expected to take 100 ms or more [run in slices](collector-slices.md#in-the-browser); the goal of 50 ms is not reached. The figures here are from before that pin.

**What goes with SpiderMonkey's debugger.** The window opens no server for developer tools on either engine, so a person who uses the window loses nothing. `servoshell --devtools` on Boa has no debugger panel, no evaluating in the console, no parameter names in a console preview and no stack for `console.trace()`; the inspector, style sheets, console messages and timeline stay ([building.md](../../building.md), "Building with SpiderMonkey"; [#2073](https://github.com/preck-dev/project-sisu/issues/2073)). Also not there on Boa: the engine's heap in `about:memory` ([#2072](https://github.com/preck-dev/project-sisu/issues/2072)). The release packages are built with SpiderMonkey until the switch.

## 5. Missing, and the order

`WebAssembly` is on ([#1953](https://github.com/preck-dev/project-sisu/issues/1953)), and the figures of the table in section 2 are of one commit, but for the times of line 3. What is still open:

| Order | What | Issue | Why here |
| --- | --- | --- | --- |
| Before the switch | The next move of the Boa pin, and site 88 answering | [#2200](https://github.com/preck-dev/project-sisu/issues/2200) | Line 3 |
| 1 | The collector's long pauses | [#2013](https://github.com/preck-dev/project-sisu/issues/2013) | No line of the gate asks for it, but a person notices it |
| 2 | The sites that do not work, or are usable much later, on Boa | [#2086](https://github.com/preck-dev/project-sisu/issues/2086), [#2140](https://github.com/preck-dev/project-sisu/issues/2140), [#2167](https://github.com/preck-dev/project-sisu/issues/2167) to [#2169](https://github.com/preck-dev/project-sisu/issues/2169); what 17 of them have in common: [late-sites.md](late-sites.md) | Line 3, and what a person notices most |
| 3 | The tests that end as `CRASH` by being too slow | [#2046](https://github.com/preck-dev/project-sisu/issues/2046), [#1955](https://github.com/preck-dev/project-sisu/issues/1955), [#561](https://github.com/preck-dev/project-sisu/issues/561) | Line 2 |
| Before a release | What a person who downloads may rely on | [download.md](download.md), section 3 | `WebAssembly` is off in the first release built on Boa while content processes are off |
| After the switch | `WebAssembly`'s garbage-collected types, then the JavaScript string built-ins, then promise integration when Wasmtime allows it ([order](wasm-features.md)); the legacy exception instructions, not in that order yet; the debugger; the engine's heap in `about:memory`; `CSS.paintWorklet` | [#2073](https://github.com/preck-dev/project-sisu/issues/2073), [#2072](https://github.com/preck-dev/project-sisu/issues/2072), [#2074](https://github.com/preck-dev/project-sisu/issues/2074) | Line 1 lacks only what these features bring, and one subtest |
