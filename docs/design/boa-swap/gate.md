<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The gate for the switch, line by line

- **Issue:** [#2069](https://github.com/preck-dev/project-sisu/issues/2069)
- **Date:** 27 December 2026
- **The gate:** [the plan](../boa-swap.md), section 5, milestone 10, as changed by [milestones 6 to 10](milestone-6.md), section 7.
- This page holds today's figures. [How far it is to the switch](distance.md) keeps the earlier ones and their detail.

## 1. In brief

**Not yet: lines 1 and 2 of the gate are not met.** @@BRIEF3@@

- **Not met:** two directories are short of 95 % (`wasm/`, `import-maps/`), and 5 tests crash on Boa only.
- **Met:** both speed lines (on the benchmarks, not in the browser) and the ban on new machine code.
- **Met but for one item:** one stub is left, `CSS.paintWorklet`, behind a preference that is off.
- **Outside the gate:** the window's features that were tried work on Boa on Windows and Linux. A person would notice Boa's longer pauses. Developers lose the debugger of `servoshell --devtools`.

## 2. The lines

| # | The gate asks | Today | Met? | Commit | Open issues |
| --- | --- | --- | --- | --- | --- |
| 1 | In every directory, 95 % of the subtests that SpiderMonkey's build passes (`wasm/` against the default build; a directory with fewer than 100 subtests may lack five) | 94 of 96 directories. Short: `wasm/`, 22 of 192,410 (`WebAssembly` is off on Boa); `import-maps/`, 369 of 394 (one test ends as `CRASH`). `focus/` passes by the floor only | No | `14e250768d6`, pin `2eae9432` | [#1953](https://github.com/preck-dev/project-sisu/issues/1953), [#1990](https://github.com/preck-dev/project-sisu/issues/1990), [#2041](https://github.com/preck-dev/project-sisu/issues/2041) |
| 2 | No test crashes that does not crash on the baseline | 5 tests: two of WebGL (slow loops), one that another test leaves no browser for (a fault of WebDriver's close), one too slow in a debug build on both engines, one of import maps (cause not known) | No | `14e250768d6` | [#2046](https://github.com/preck-dev/project-sisu/issues/2046), [#1955](https://github.com/preck-dev/project-sisu/issues/1955) (pull request [2064](https://github.com/preck-dev/project-sisu/pull/2064)), [#2041](https://github.com/preck-dev/project-sisu/issues/2041) |
| 3 | Real pages load, scroll and navigate; the target sites on both builds, the differences recorded | @@SITES@@ | @@SITESMET@@ | | |
| 4 | The kernels' total at most 3 times SpiderMonkey without compilers | 1.48 times: 1,743 ms against 1,181 ms of processor time for the six kernels (medians of 5 runs; SpiderMonkey with its compilers: 195 ms) | Yes | `cd530407c9`, pin `86c7a955` | |
| 5 | A first visit to the heavy sites at most 1.5 times SpiderMonkey without compilers | 1.20 times: 45.9 s against 38.2 s of processor time, added up over the 99 sites (medians of 5 runs; SpiderMonkey with its compilers: 28.5 s). Measured with `preck-js-measure` and jemalloc, not in the browser, on a machine that did other work | Yes | `cd530407c9`, pin `86c7a955` | [#561](https://github.com/preck-dev/project-sisu/issues/561) (the further goal; the gate does not need it) |
| 6 | Content processes start and load pages under the ban on new machine code, WebAssembly included | Linux: yes. The window's page tests run in content processes that say new machine code is banned, and `tests/boa/wasm-compile` passes with its pages in such a process (job). Windows: the page tests pass under the ban (checks); WebAssembly: `tests/boa/wasm-compile` passes with its pages in such a process ([job](https://github.com/preck-dev/project-sisu/actions/runs/52043430925)). `WebAssembly` was on by preference for that test; it is off by default on Boa | Yes | `65084a3d1a`, `18c0fbfa6dc` | [#1953](https://github.com/preck-dev/project-sisu/issues/1953) (`WebAssembly` off by default) |
| 7 | No "not yet ported" mark remains | No mark: 0 `// not yet ported` comments, 0 stubs and 0 pieces of glue not written in the generator's output and in `script_bindings`. One stub is left in the scripting crates, marked `7`: `CSS.paintWorklet`, which is behind `dom_worklet_enabled` (off by default). That `WebAssembly` is off has no mark | Yes, but for that one stub | `cd530407c9` | [#2074](https://github.com/preck-dev/project-sisu/issues/2074) |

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
| Downloads | Works: checks (`downloads_page`) | Works: checks and job (`downloads_page`) |
| Private windows | Works: checks (self-check of a private window) | Works: checks (`--check-private`) |
| The blocker | Works: checks (`blocker_page`, `blocker_no_tab`) | Works: job (the same tests) |
| A profile that the other engine's window wrote: tabs, `localStorage` and a cookie, both ways, in one process and with content processes | Works: job, all trials ([run 52043430925](https://github.com/preck-dev/project-sisu/actions/runs/52043430925), `65084a3d1a`) | Works: job, all trials |
| The other page tests of `preck-shell`, in content processes under the test lockdown | All pass: checks | All pass but `zlib_names`, whose control does not hold on Boa ([#2075](https://github.com/preck-dev/project-sisu/issues/2075)) |

The Linux checks do not run the page tests of `preck-shell` on Boa ([#2075](https://github.com/preck-dev/project-sisu/issues/2075)).

**The longest pause** ([#2013](https://github.com/preck-dev/project-sisu/issues/2013), measured on 14 sites on both systems, [`distance.md`](distance.md), section 6): the middle site's longest pause is 79 to 128 ms, the worst 457 ms; 2 to 5 times SpiderMonkey's where both collect. The plan has no line for it. A person notices it as a page that does not scroll or answer.

**What goes with SpiderMonkey's debugger.** The window opens no server for developer tools on either engine, so a person who uses the window loses nothing. `servoshell --devtools` on Boa has no debugger panel, no evaluating in the console, no parameter names in a console preview and no stack for `console.trace()`; the inspector, style sheets, console messages and timeline stay ([building.md](../../building.md), "Building with Boa"; [#2073](https://github.com/preck-dev/project-sisu/issues/2073)). Also not there on Boa: the engine's heap in `about:memory` ([#2072](https://github.com/preck-dev/project-sisu/issues/2072)). The release packages are built with SpiderMonkey until the switch.

## 5. Missing, and the order

What is missing has an issue. The proposed order: first what the gate needs and takes longest, then what a person notices, then the rest.

| Order | What | Issue | Why here |
| --- | --- | --- | --- |
| 1 | `WebAssembly` on by default, with what is left of milestone 8 | [#1953](https://github.com/preck-dev/project-sisu/issues/1953), [#1990](https://github.com/preck-dev/project-sisu/issues/1990) | Line 1: by far the largest shortfall, and pages use it |
| 2 | The 5 crashes | [#2041](https://github.com/preck-dev/project-sisu/issues/2041) (also the short `import-maps/`), [#1955](https://github.com/preck-dev/project-sisu/issues/1955), [#2046](https://github.com/preck-dev/project-sisu/issues/2046) | Lines 1 and 2; beside order 1 |
| 3 | The collector's long pauses | [#2013](https://github.com/preck-dev/project-sisu/issues/2013) | No line of the gate asks for it, but a person notices it. Recommended before the switch |
| 4 | The page tests of `preck-shell` on Boa in the Linux checks | [#2075](https://github.com/preck-dev/project-sisu/issues/2075) | So that the window on Boa does not break unseen |
| 5 | The whole run and this page's figures again, on the commit that is to be switched | [#2069](https://github.com/preck-dev/project-sisu/issues/2069) (the commands of section 3) | The figures above are of several commits |
| After the switch | The debugger, the engine's heap in `about:memory`, `CSS.paintWorklet`, script-heavy pages 100 times as fast | [#2073](https://github.com/preck-dev/project-sisu/issues/2073), [#2072](https://github.com/preck-dev/project-sisu/issues/2072), [#2074](https://github.com/preck-dev/project-sisu/issues/2074), [#561](https://github.com/preck-dev/project-sisu/issues/561) | Nobody who uses the window meets the first three, and the gate does not ask for the last |
