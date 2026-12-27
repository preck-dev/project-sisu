<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The gate for the switch, line by line

- **Issue:** [#2069](https://github.com/preck-dev/project-sisu/issues/2069)
- **Date:** 27 December 2026
- **The gate:** [the plan](../boa-swap.md), section 5, milestone 10, as changed by [milestones 6 to 10](milestone-6.md), section 7.
- This page holds today's figures. [How far it is to the switch](distance.md) keeps the earlier ones and their detail.
- **The second page:** [before Boa is in a download](download.md), what a person who downloads the browser may rely on ([#2118](https://github.com/preck-dev/project-sisu/issues/2118)).

## 1. In brief

**Not yet: lines 1 and 2 of the gate are not met.** Line 3 is met in part: of 100 target sites 91 become usable on Boa's build and 92 on SpiderMonkey's (the quieter of two runs; the busy one had 90 and 93).

- **Not met:** two directories are short of 95 % (`wasm/`, `import-maps/`), and 5 tests crashed on Boa only, two of them by faults of WebDriver and not of Boa.
- **Met:** both speed lines (on the benchmarks, not in the browser) and the ban on new machine code.
- **Met but for one item:** one stub is left, `CSS.paintWorklet`, behind a preference that is off.
- **Outside the gate:** the window's features that were tried work on Boa on Windows and Linux. A person would notice that pages on Boa are usable later (a median of 4.3 s against 3.5 s on the target sites) and that its pauses are longer. Developers lose the debugger of `servoshell --devtools`.

## 2. The lines

| # | The gate asks | Today | Met? | Commit | Open issues |
| --- | --- | --- | --- | --- | --- |
| 1 | In every directory, 95 % of the subtests that SpiderMonkey's build passes (`wasm/` against the default build; a directory with fewer than 100 subtests may lack five) | 94 of 96 directories. Short: `wasm/`, 22 of 192,410 (`WebAssembly` is off on Boa). That figure is the whole directory, `wasm/core/` included; the line counts `wasm/jsapi`, `wasm/webapi` and `wasm/serialization`. With the preference on, a later run of those three has 3,463 of 3,688 (93.9%, `8d1d0b29b8` with the change of [2095](https://github.com/preck-dev/project-sisu/pull/2095); [milestone 8](milestone-8.md), section 9), still short. `wasm/core/`, the garbage-collected types and 64-bit memories are [#2092](https://github.com/preck-dev/project-sisu/issues/2092), open until it has its recommendation (before the switch or after it); `import-maps/`, 369 of 394 (one test ends as `CRASH`, by a fault of WebDriver, not of Boa, mended on `dev` by [2083](https://github.com/preck-dev/project-sisu/pull/2083) after this run). `focus/` passes by the floor only | No | `14e250768d6`, pin `2eae9432` | [#1953](https://github.com/preck-dev/project-sisu/issues/1953), [#2092](https://github.com/preck-dev/project-sisu/issues/2092) |
| 2 | No test crashes that does not crash on the baseline | 5 tests: two of WebGL (slow loops; since the run, [2091](https://github.com/preck-dev/project-sisu/pull/2091) made both faster, and `multisample-corruption` still runs out of time), one that another test leaves no browser for (a fault of WebDriver's close, mended on `dev` by [2064](https://github.com/preck-dev/project-sisu/pull/2064)), one too slow in a debug build on both engines, one of import maps (a fault of WebDriver when a window closes, not of Boa, mended on `dev` by [2083](https://github.com/preck-dev/project-sisu/pull/2083)) | No | `14e250768d6` | [#2046](https://github.com/preck-dev/project-sisu/issues/2046), [#1955](https://github.com/preck-dev/project-sisu/issues/1955) (its window test: [2064](https://github.com/preck-dev/project-sisu/pull/2064)) |
| 3 | Real pages load, scroll and navigate; the target sites on both builds, the differences recorded | Loading, 100 sites, three visits each: in the quieter run 91 usable within 60 s on Boa and 92 on SpiderMonkey, in the busy run 90 and 93. A link worked on 54 and 57 of the 90 usable on both (busy run). Scrolling was tried on 14 sites only, which scroll on both ([distance.md](distance.md), section 6). The differences are in section 2.1 | In part | `14e250768d6`, pin `2eae9432` | [#2014](https://github.com/preck-dev/project-sisu/issues/2014), [#2078](https://github.com/preck-dev/project-sisu/issues/2078), [#2079](https://github.com/preck-dev/project-sisu/issues/2079), [#2086](https://github.com/preck-dev/project-sisu/issues/2086), [#2101](https://github.com/preck-dev/project-sisu/issues/2101) |
| 4 | The kernels' total at most 3 times SpiderMonkey without compilers | 1.48 times: 1,743 ms against 1,181 ms of processor time for the six kernels (medians of 5 runs; SpiderMonkey with its compilers: 195 ms) | Yes | `cd530407c9`, pin `86c7a955` | |
| 5 | A first visit to the heavy sites at most 1.5 times SpiderMonkey without compilers | 1.20 times: 45.9 s against 38.2 s of processor time, added up over the 99 sites (medians of 5 runs; SpiderMonkey with its compilers: 28.5 s). Measured with `preck-js-measure` and jemalloc, not in the browser, on a machine that did other work | Yes | `cd530407c9`, pin `86c7a955` | [#561](https://github.com/preck-dev/project-sisu/issues/561) (the further goal; the gate does not need it) |
| 6 | Content processes start and load pages under the ban on new machine code, WebAssembly included | Linux: yes. The window's page tests run in content processes that say new machine code is banned, and `tests/boa/wasm-compile` passes with its pages in such a process (job). Windows: the page tests pass under the ban (checks); WebAssembly: `tests/boa/wasm-compile` passes with its pages in such a process ([job](https://github.com/preck-dev/project-sisu/actions/runs/52043430925)). `WebAssembly` was on by preference for that test; it is off by default on Boa. Since these runs, a module is compiled in a process of its own ([2042](https://github.com/preck-dev/project-sisu/pull/2042)); the job was not run again with that | Yes | `65084a3d1a`, `18c0fbfa6dc` | [#1953](https://github.com/preck-dev/project-sisu/issues/1953) (`WebAssembly` off by default) |
| 7 | No "not yet ported" mark remains | No mark: 0 `// not yet ported` comments, 0 stubs and 0 pieces of glue not written in the generator's output and in `script_bindings`. One stub is left in the scripting crates, marked `7`: `CSS.paintWorklet`, which is behind `dom_worklet_enabled` (off by default). That `WebAssembly` is off has no mark | Yes, but for that one stub | `cd530407c9` | [#2074](https://github.com/preck-dev/project-sisu/issues/2074) |
| Outside the gate | No line: the time until a site is usable, against SpiderMonkey **with** its compilers, which is what a person feels | Median of the 91 sites usable in both: 4.3 s on Boa, 3.5 s on SpiderMonkey. The middle of the ratios is 1.19. Boa is more than 1 s sooner on 4 sites, within 1 s on 51, 1 to 3 s later on 23, 3 to 10 s on 7 and more than 10 s on 6 (quieter run of section 2.1) | No line | `14e250768d6`, pin `2eae9432` | [#2101](https://github.com/preck-dev/project-sisu/issues/2101), [#2071](https://github.com/preck-dev/project-sisu/issues/2071), [#2013](https://github.com/preck-dev/project-sisu/issues/2013), [#2086](https://github.com/preck-dev/project-sisu/issues/2086) |

### 2.1 Line 3: the differences on the target sites

**The sites were run on `14e250768d6`, pin `2eae9432`, and not again since.** `dev` has pin `e023813c` (`00a7ef0428`), which brings among other things young collections ([2049](https://github.com/preck-dev/project-sisu/pull/2049)), the mend for site 56, constants computed through parentheses and a jump table for `switch` ([2068](https://github.com/preck-dev/project-sisu/pull/2068)), and variables that stay in registers beside a direct `eval` ([2091](https://github.com/preck-dev/project-sisu/pull/2091)), and quicker `charCodeAt` and `Math.imul` ([2098](https://github.com/preck-dev/project-sisu/pull/2098)). What they change on the sites is not measured.

The fourth run of [#1830](https://github.com/preck-dev/project-sisu/issues/1830): release builds, Linux, on Google's build machine. Sites are named by their position in the list. Its write-up is [2093](https://github.com/preck-dev/project-sisu/pull/2093), still under review: the figures were counted a second time there, and the wording of its verdicts is being corrected. There were two passes:

- **Busy:** all that is compared (times, search, link, pictures, memory), in two halves, the machine building other things (load over one minute: median 37).
- **Quieter:** the times alone, of all 100 again, in one slot. It was not alone: four other jobs were running when it started and one towards its end (load over one minute: median 2.6, about 10 over positions 1 to 10, at most 29 as a site's median).

| Three visits each; a time is the median | SpiderMonkey | Boa |
| --- | --- | --- |
| Usable within 60 s, quieter pass | 92 | 91 |
| Usable within 60 s, busy pass | 93 | 90 |
| Median time until usable, quieter pass, on the 91 usable in both | 3.5 s | 4.3 s |
| Median time until usable, busy pass, on the 90 usable in both | 4.8 s | 7.0 s |
| A link worked (first visit, of the 90 of the busy pass) | 57 | 54 |
| The search field took text (first visit, of the 90) | 49 | 48 |
| Sites where a script thread panicked, behind the link ([#2088](https://github.com/preck-dev/project-sisu/issues/2088)) | 2 (28, 76) | 0 |
| Memory of the browser's processes (PSS) after arrival, median of the sites | 1,124 MiB | 1,125 MiB |

Boa's processes hold more on 74 of the 100 sites (the median difference is 70 MiB), and 6 % more added up over all.

**The front pages by eye:** 79 look the same on Boa as on SpiderMonkey, and 3 more are the same by text and element counts where a picture is missing (24, 45, 90). 13 show the same block page, error page or human check in both. 2 are held up on Boa (35, 56), and 3 have no picture on Boa (37, 57, 64).

- **Usable in neither (quieter pass):** 20, 35, 46, 51, 62, 71, 86, 91.
- **Usable on SpiderMonkey only:** 88 (in 2 visits of 3 Boa stopped answering for more than 45 s; in a second look it was usable in all 3; not reduced, no issue of its own).
- **Usable on Boa only:** none.
- **Later on Boa:** by more than 10 s on 14, 28, 100, 36, 26 and 78; by 3 to 10 s on 89, 77, 80, 63, 99, 84 and 97. 14 is in [#2086](https://github.com/preck-dev/project-sisu/issues/2086), 36 in [#2071](https://github.com/preck-dev/project-sisu/issues/2071), 100 in [#2013](https://github.com/preck-dev/project-sisu/issues/2013), and 26, 28, 77, 78 and 89 in [#2101](https://github.com/preck-dev/project-sisu/issues/2101); 80, 63, 99, 84 and 97 are named in none of these. For 26, SpiderMonkey's 1.0 s was counted on a page still loading; about 5 s against 13 s is the fair pair.
- **14:** usable on Boa after 43 s, on SpiderMonkey after 4 s, in the quieter pass; not within 60 s in the busy one. Cause not known ([#2086](https://github.com/preck-dev/project-sisu/issues/2086)).
- **24:** the page stops answering at times, on both builds.
- **35:** blank in 2 visits of 3 on both builds and at its human check in 1, in the quieter pass; in the busy one Boa was blank in 3 of 3 and SpiderMonkey in 1 ([#2078](https://github.com/preck-dev/project-sisu/issues/2078)). A mend of its check box ([#2035](https://github.com/preck-dev/project-sisu/issues/2035)) came after the commit of the run.
- **56:** an error page of the site on Boa. The cause is known and mended in the Boa fork ([#1988](https://github.com/preck-dev/project-sisu/issues/1988)); the pin of this run did not have the mend, `dev`'s pin has it now. Not tried again in the browser.
- **37, 57, 64:** the screenshot timed out on Boa only, with equal counts of text and elements. 57 and 64 are human checks that keep the engine busy ([#2079](https://github.com/preck-dev/project-sisu/issues/2079)).
- **87:** the page behind a link stayed empty on Boa in the busy pass, because its script could not be fetched (`client error (SendRequest)`). In a second look, three visits each, it was empty on SpiderMonkey and filled on Boa. So it is not a fault of Boa's alone.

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

Tried on the window built on Boa. "Checks" means the steps of `Windows build and test` ([run](https://github.com/preck-dev/project-sisu/actions/runs/52031160666), `18c0fbfa6dc`) and of the Linux build; "job" means [`measure/window_on_boa.sh`](measure/window_on_boa.sh), a [job by hand](../../checks/jobs-by-hand.md).

"Job (Linux)" is [run 52039206039](https://github.com/preck-dev/project-sisu/actions/runs/52039206039) on `65084a3d1a`; the Linux checks are [run 52038000366](https://github.com/preck-dev/project-sisu/actions/runs/52038000366) on `cd530407c9`. All builds are debug builds.

| Tried | Windows | Linux |
| --- | --- | --- |
| Find in page and zoom | Works: checks (`find_page`) | Works: job (`find_page`) |
| Downloads | Works: checks (`downloads_page`) | Works: checks (`--check-downloads`) and job (`downloads_page`) |
| Private windows | Works: checks (self-check of a private window) | Works: checks (`--check-private`) |
| The blocker | Works: checks (`blocker_page`, `blocker_no_tab`) | Works: job (the same tests) |
| A profile that the other engine's window wrote: tabs, `localStorage` and a cookie, both ways, in one process and with content processes | Works: job, all trials ([run 52043430925](https://github.com/preck-dev/project-sisu/actions/runs/52043430925), `65084a3d1a`) | Works: job, all trials |
| The other page tests of `preck-shell`, in content processes under the test lockdown | All pass: checks | All pass but `zlib_names`, whose control does not hold on Boa ([#2075](https://github.com/preck-dev/project-sisu/issues/2075)) |

The Linux checks do not run the page tests of `preck-shell` on Boa ([#2075](https://github.com/preck-dev/project-sisu/issues/2075)).

**The longest pause** ([#2013](https://github.com/preck-dev/project-sisu/issues/2013), measured with young collections, [distance.md](distance.md#the-collector-with-young-collections)): on 14 sites the middle site's longest pause is 31 to 34 ms on Linux and 37 to 39 ms on Windows, the worst of all runs 196 and 490 ms; 0.8 to 3.6 times SpiderMonkey's where both collect. Above #2013's goal of 50 ms are four of the 14 on Linux and five or six on Windows, and all five heavier sites measured with them (190 to 1,248 ms). The plan has no line for it. A person notices it as a page that does not scroll or answer. Collecting in slices was [tried and not merged](collector-slices.md): it shortens the pauses, but one of 14 scripts takes about 14% longer or more.

**What goes with SpiderMonkey's debugger.** The window opens no server for developer tools on either engine, so a person who uses the window loses nothing. `servoshell --devtools` on Boa has no debugger panel, no evaluating in the console, no parameter names in a console preview and no stack for `console.trace()`; the inspector, style sheets, console messages and timeline stay ([building.md](../../building.md), "Building with Boa"; [#2073](https://github.com/preck-dev/project-sisu/issues/2073)). Also not there on Boa: the engine's heap in `about:memory` ([#2072](https://github.com/preck-dev/project-sisu/issues/2072)). The release packages are built with SpiderMonkey until the switch.

## 5. Missing, and the order

What is missing has an issue. The proposed order: first what the gate needs and takes longest, then what a person notices, then the rest.

| Order | What | Issue | Why here |
| --- | --- | --- | --- |
| 1 | `WebAssembly` on by default, with what is left of milestone 8 | [#1953](https://github.com/preck-dev/project-sisu/issues/1953), [#2092](https://github.com/preck-dev/project-sisu/issues/2092) | Line 1: by far the largest shortfall, and pages use it. [#2092](https://github.com/preck-dev/project-sisu/issues/2092) is an open line of the gate until it recommends before the switch or after it |
| 2 | The crashes (two were WebDriver's: [2064](https://github.com/preck-dev/project-sisu/pull/2064) and [2083](https://github.com/preck-dev/project-sisu/pull/2083) are on `dev`; the latter also mends the short `import-maps/`) | [#1955](https://github.com/preck-dev/project-sisu/issues/1955), [#2046](https://github.com/preck-dev/project-sisu/issues/2046) | Lines 1 and 2; beside order 1. The figures of both lines need a new run |
| 3 | The site that differs with no known cause: 14 (87's empty linked page showed on SpiderMonkey too) | [#2086](https://github.com/preck-dev/project-sisu/issues/2086) | Line 3 |
| 4 | The sites that are usable much later | [#2101](https://github.com/preck-dev/project-sisu/issues/2101), [#2071](https://github.com/preck-dev/project-sisu/issues/2071), [#2014](https://github.com/preck-dev/project-sisu/issues/2014) | No line of the gate asks for it, but a person notices it most |
| 5 | The collector's long pauses | [#2013](https://github.com/preck-dev/project-sisu/issues/2013) | No line of the gate asks for it, but a person notices it. Recommended before the switch |
| 6 | The page tests of `preck-shell` on Boa in the Linux checks | [#2075](https://github.com/preck-dev/project-sisu/issues/2075) | So that the window on Boa does not break unseen |
| 7 | The whole run and this page's figures again, on the commit that is to be switched | [#2069](https://github.com/preck-dev/project-sisu/issues/2069) (the commands of section 3) | The figures above are of several commits |
| After the switch | The debugger, the engine's heap in `about:memory`, `CSS.paintWorklet`, script-heavy pages 100 times as fast | [#2073](https://github.com/preck-dev/project-sisu/issues/2073), [#2072](https://github.com/preck-dev/project-sisu/issues/2072), [#2074](https://github.com/preck-dev/project-sisu/issues/2074), [#561](https://github.com/preck-dev/project-sisu/issues/561) | Nobody who uses the window meets the first three, and the gate does not ask for the last |
