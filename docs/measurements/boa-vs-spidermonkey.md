<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa against SpiderMonkey on the 200 target sites

- **Date:** 20 December 2026 (the measurements were made on 18 and 19 December)
- **Issue:** [#6](https://github.com/Preckster/project-sisu/issues/6)
- **Answers:** the open question in [`ROADMAP.md`](../../ROADMAP.md), "How much slower is Boa than SpiderMonkey on real sites today?"
- **Builds on:** [`compatibility-target-sites.csv`](compatibility-target-sites.csv) (issue #5), the Boa baseline of issue #37 ([`design/boa-swap/baseline`](../design/boa-swap/baseline/)) and the Test262 run of issue #38 ([`design/boa-swap/test262.md`](../design/boa-swap/test262.md))

**In short.** Boa is not wired into the page engine yet, so no site was loaded on it. Instead the scripts of each site were recorded under SpiderMonkey and then run, in the same order and with the same stand-in for the page, on Boa and on SpiderMonkey with its compilers on and off. On the scripts that all three ran to the end (8,161 of 9,440 timed steps, 86.5%):

- Boa took **11.6 times as long as SpiderMonkey with its compilers off** and **16.8 times as long as with them on**, added over every script (442 s against 38 s and 26 s). The ratio holds from run to run (11.2 to 11.7 and 16.4 to 16.8), although the machine itself drifted by 6% to 11% between the first and the third run.
- Per site, the middle site took **10.6 times** as long on Boa as on SpiderMonkey without compilers (10th to 90th percentile 5.1 to 19.8) and **12.1 times** as long as with them (6.0 to 21.3).
- The compilers are a small part of that gap on page scripts: SpiderMonkey gains only a factor of 1.4 from them on these scripts (38 s to 26 s), because a page script mostly runs once. Boa is 11.6 times slower than SpiderMonkey's *interpreter*. On six hot loops the compilers matter much more (the kernels, section 6): Boa is 5.9 times as slow as the interpreter and 52.7 times as slow as the compiled code.
- Boa spends **45% of its time parsing**. The ratio grows with the size of the script, from 2.7 times for scripts under 1 kB to 13.9 times for scripts of 100 kB to 1 MB, and those 1,195 scripts are 75% of Boa's time.
- On Boa the scripts of the middle site take **1.6 seconds** to run once at load (SpiderMonkey without compilers: 0.12 s, with them: 0.11 s). Of the 188 sites where every process finished, **48 are light** (under 250 ms on Boa), **32 moderate** (250 ms to 1 s) and **108 heavy** (over 1 s, 42 of them over 3 s). Five more sites did not finish on Boa within the time limit, and seven did not load in the recording step. Section 7 explains what that estimate can and cannot say.
- **Boa has gaps:** 46 scripts on 32 sites run to the end on both SpiderMonkey configurations and not on Boa: mostly its limit of recursive calls (30 scripts), no `Intl` (6, because our Boa is built without that feature), and a few type errors.
- **Test262:** our Boa at the measured commit passes 43,759 of 53,578 tests (81.67%), the figure of issue #38; at the commit that the repository pins today, section 8.

- **Lazy parsing would take 26% to 46% off Boa's time (18% for lazy compile alone), and does not close the gap.** Boa never calls 90.6% of the functions it compiles on these scripts, and 70% of their source is in such bodies (issue #496, section 13, on scripts recorded again on 21 December; the stand-in page calls fewer functions than a real page, so the figures are on the high side). The middle site would go from 10.2 to between 7.0 and 4.7 times SpiderMonkey's interpreter. Recommendation: build it after the page engine is in, lazy compile first (about 2 to 3 weeks in the fork), the pre-parse (6 to 10 weeks) if the measurement in the page confirms it.
- **A newer Boa changes nothing that this method can see.** On 20 December the repository's pin moved to the fork's commit `1c64cbd` (Boa milestone 4). One more pass of Boa alone at that commit, set against the matrix: the same outcome for each of 8,106 scripts, and 0.94 times the time of the matrix's second run (the runs differ by 6% to 11% among themselves); on the kernels it is 4% slower (6,149 ms against 5,898 ms). Test262 there: 43,759 passed, 8,038 failed and 1,781 ignored (81.67%), the same totals as at the measured commit. Section 8.

## 1. What was measured, and with what

| | |
| --- | --- |
| Boa | Our fork `Preckster/boa`, branch `preck-0.22`, commit `5174feedc5c2c653a0badfdab4fce8e4d5314366` (version 0.22.0), as the repository pinned it on 18 December 2026, with the features of [decision record 0003](../decisions/0003-boa-and-wasmtime.md) (`annex-b`, `float16`, `xsum`; no `intl`, no `temporal`). The pin has moved since: section 8. |
| SpiderMonkey | The one Servo builds: `mozjs` 0.28.0 over `mozjs_sys` 153.8.0-0, with the features `intl`, `libz-sys` and `jit` (Servo's `js_jit`, on by default in servoshell). "No JIT" is the same build started with `DisableJitBackend`, which is what Servo's preference `js_disable_jit` calls: every compiler off, the interpreter left. |
| Programs | `preck-js-measure` (`preck/js-measure`), built once with each engine, in the release profile, with the toolchain of `rust-toolchain.toml` (Rust 1.99.1). The workspace has no profile of its own for release builds, so Cargo's defaults apply (optimisation level 3, no link-time optimisation, 16 code generation units). |
| Machine | The team's build container, on a host with an AMD Ryzen 7 5800X (8 cores, 16 threads, up to 4.85 GHz); Debian 13 in the container. The container had **8 cores and 12 GB** until 18 December, about 15:50, and **12 cores and 20 GB** after that. Pass 1 and pass 2 for sites 1 to 60 ran before the change, the rest of pass 2 and all of pass 3 after it. |
| Sharing | **The machine is shared.** Before the change the container had one build lock, and this ticket held it while its processes ran (in slices, so that others could take it in between); only the host's other guests could disturb a run. After the change the container had two build slots and another ticket's build or test run could be going in the other slot while a pass ran. The measuring processes ran one at a time, but nothing kept the others away. Where the numbers drift (section 4) these are the candidates; the cause was not measured. |
| Network | The recording step fetched the 200 sites over the network from the container: nothing logged in, no cookies kept (every site was loaded by a new engine with an empty profile that was thrown away), the engine's own user agent. |
| What is stored | Only script sizes, counts, outcomes and times (`docs/measurements/boa-vs-spidermonkey/results/`). The scripts, the pages and the engines' error messages stayed in the container and were deleted. |

## 2. The method

The four steps are programs in [`boa-vs-spidermonkey/`](boa-vs-spidermonkey/). Every number below can be recomputed from the committed tables by `figures.py`.

1. **Record** (`record_sites.py`). For each site of the list, `preck-headless webdriver` loads `https://<site>/` in a new engine, waits 3 seconds after the load event and asks the page for its `script` elements. The external classic scripts are then fetched by a plain HTTP client (no login, the page as the referrer). 193 of the 200 sites loaded (not loaded: positions 40, 45, 103, 133, 141, 142 and 185). The classic scripts, in document order, are what is measured. Module scripts (305) are counted and not run: the program runs classic scripts only.
2. **Run** (`run_matrix.py`, `preck-js-measure`). For each site, configuration and run, one new process runs the site's scripts in document order in one fresh global object, with [`shim.js`](boa-vs-spidermonkey/shim.js) standing in for the page. The shim gives the global object the names a page has (`window`, `document`, `navigator`, `location` and the constructors a script tests for) as stubs: a stub is a function inside a `Proxy`, and reading, calling or constructing it gives another stub, so a script that touches the page goes on with its own work and does not stop at the first missing name. Timers and listeners for `load` are queued and run once at the end (`after`). The time of a script is taken from the start of its compilation to the end of the promise jobs it left. Boa's time also splits into parsing and the rest.
3. **Repeat.** Three passes over all sites, each pass one run per site and configuration, the configurations one after the other. A script's time is the **median** of its three runs, its spread the smallest and the largest.
4. **Compare** (`collect.py`, `figures.py`). A script is **comparable** if it ran to its end (`ok`) on all three configurations. Only comparable scripts are added up: a script that threw early on one engine did less work there, and one that was stopped did not finish. A site's time on a configuration is the sum over its comparable scripts. A **Boa gap** is a script that is `ok` on both SpiderMonkey configurations and not `ok` on Boa.

Two more measurements run beside the sites: the **six kernels** of the baseline of issue #37 ([`design/boa-swap/probe/bench/kernels.js`](../design/boa-swap/probe/bench/kernels.js)) in the same program on the same three configurations, five runs each; and **Test262** (section 8).

**Limits that the program sets on a run.** A file that runs longer than 10 s on SpiderMonkey, or for more than 10 million loop iterations on Boa (Boa 0.22 cannot stop on time), is stopped and counted as `aborted`. A process that is still running after 180 s is killed (pass 1; 60 s in later passes for processes that pass 1 had to kill). Files that pass 1 stopped on all three configurations are stopped again after a twentieth of the limit.

## 3. What was recorded

| | Sites | Total | Median per site | Largest |
| --- | ---: | ---: | ---: | ---: |
| Loaded | 193 | | | |
| Script elements | | 10,657 | 43 | 366 |
| Classic scripts fetched | | 9,538 | 35 | 363 |
| Bytes of classic script | | 875,137,889 | 3,444,735 | 29,255,584 |

Of those bytes 5% are inline, 95% external and 71% from another party than the site. External scripts that could not be fetched: 168.

The 9,440 timed steps (a site's scripts, and the `after` step of each site) ended as follows on Boa, SpiderMonkey with compilers and SpiderMonkey without:

| Boa / SM JIT / SM no JIT | Steps | Share |
| --- | ---: | ---: |
| ok / ok / ok | 8,161 | 86.5% |
| threw / threw / threw | 1,166 | 12.4% |
| aborted / aborted / aborted | 61 | 0.6% |
| aborted / ok / ok | 32 | 0.3% |
| threw / ok / ok | 14 | 0.1% |
| threw / ok / threw | 3 | 0.0% |
| aborted / threw / threw | 2 | 0.0% |
| aborted / ok / unstable | 1 | 0.0% |

The 1,166 steps that threw on all three are mostly scripts that need a real page (a measured size, a found element, a reply from the network): the stub gives them "nothing there", and they stop at the same place on every engine. They are left out of the ratios and they are a limit (section 9).

**The Boa gaps, after issue #495.** The 46 scripts of the table's two Boa-only rows ("aborted / ok / ok", 32, and "threw / ok / ok", 14; the other rows are as recorded) were looked at again in [`gaps-495.md`](boa-vs-spidermonkey/gaps-495.md): the 32 sites were recorded and run again on 21 December 2026, which gave 27 steps on 15 sites that run on both SpiderMonkey configurations and not on Boa (pages change between two loads). With Boa's pull request [#20](https://github.com/Preckster/boa/pull/20) (the call-depth and stack limits throw a `RangeError` that script can catch; an arrow function in an arrow function reads the right `this`; the left operand of a binary operator is read before the right one assigns; assigning `length` of an array is not cached), **18 of the 27 run to the end on Boa and 9 are left**: six that need `Intl` (#516), one that reads `arguments.callee.caller` (#518), and two in the page of one of the `Intl` scripts. The 13 steps that ended at the limit on recursive calls all run. Test262: 43,760 passed, one more than before, none lost. The table above is the matrix as it was measured and is not rewritten.

## 4. Time on the comparable scripts

| Configuration | Sum of medians (ms) | Median script (ms) | Slowest script (ms) |
| --- | ---: | ---: | ---: |
| Boa | 441,986 | 0.94 | 9,328 |
| SpiderMonkey, JIT | 26,328 | 0.19 | 349 |
| SpiderMonkey, no JIT | 37,993 | 0.19 | 907 |

Boa took 11.6 times as long as SpiderMonkey without its compilers and 16.8 times as long as with them. The same sum for each run alone:

| Run | Scripts | Boa (ms) | SM JIT (ms) | SM no JIT (ms) | Boa / no JIT | Boa / JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 8,161 | 427,913 | 26,051 | 38,247 | 11.2 | 16.4 |
| 2 | 8,161 | 459,155 | 27,378 | 39,864 | 11.5 | 16.8 |
| 3 | 8,159 | 475,024 | 28,476 | 40,677 | 11.7 | 16.7 |

The same scripts took 11% more time on Boa in run 3 than in run 1, 9% more on SpiderMonkey with compilers and 6% more on SpiderMonkey without (run 1 was made under the single build lock with 8 cores; runs 2 and 3 mostly after the change to two slots and 12 cores). Because the configurations drift together, the ratio moves by only 0.5 (no JIT) and 0.4 (JIT) between runs. **The absolute times are for this machine on those days; the ratios are the result.**

Spread between the three runs of one script, for the scripts that took 5 ms or more:

| Configuration | Scripts of 5 ms or more | Median spread | 90th percentile | Largest |
| --- | ---: | ---: | ---: | ---: |
| Boa | 2,642 | 14.4% | 49.8% | 292% |
| SpiderMonkey, JIT | 1,015 | 10.9% | 48.4% | 210% |
| SpiderMonkey, no JIT | 1,011 | 10.1% | 56.8% | 137% |

(Spread is the largest run minus the smallest, over the median.) A single script's time is therefore good to about 15%, and sometimes worse; the sums over thousands of scripts are much steadier.

### By size of the script

| Script size (bytes) | Scripts | Boa (ms) | SM no JIT (ms) | SM JIT (ms) | Boa / no JIT | Boa / JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 to 1,000 | 2,932 | 8,307 | 3,027 | 1,885 | 2.7 | 4.4 |
| 1,000 to 10,000 | 1,853 | 2,862 | 733 | 622 | 3.9 | 4.6 |
| 10,000 to 100,000 | 2,086 | 21,251 | 2,942 | 2,742 | 7.2 | 7.8 |
| 100,000 to 1,000,000 | 1,195 | 332,026 | 23,893 | 14,743 | 13.9 | 22.5 |
| 1,000,000 and over | 95 | 77,540 | 7,397 | 6,336 | 10.5 | 12.2 |

Boa's parse time is 45% of its total on the comparable scripts. SpiderMonkey does not parse the bodies of functions that are not called (it parses them when they first run); what Boa would gain from doing the same is measured in section 13. What the table shows is only that the gap grows with the size of the script, and that the big bundles of the sites are where Boa's time goes.

## 5. Per site

188 sites have comparable scripts and a Boa process that finished; the five where Boa's process had to be stopped (55, 84, 116, 145, 146) are left out.

| Ratio of the site's time | Smallest | 10th percentile | Median | 90th percentile | Largest |
| --- | ---: | ---: | ---: | ---: | ---: |
| Boa / SpiderMonkey, no JIT | 1.0 | 5.1 | 10.6 | 19.8 | 29.3 |
| Boa / SpiderMonkey, JIT | 2.8 | 6.0 | 12.1 | 21.3 | 80.3 |

Boa took more than 10 times as long as SpiderMonkey without compilers on 92 of the 166 sites whose SpiderMonkey time was over half a millisecond.

| Site's time | Smallest | 10th percentile | Median | 90th percentile | Largest |
| --- | ---: | ---: | ---: | ---: | ---: |
| Boa (ms) | 0.0 | 0.5 | 1,566 | 4,678 | 87,200 |
| SpiderMonkey, no JIT (ms) | | | 123 | 430 | 4,845 |
| SpiderMonkey, JIT (ms) | | | 107 | 338 | 1,086 |

The per-site table is [`results/per-site.tsv`](boa-vs-spidermonkey/results/per-site.tsv).

## 6. The six kernels

The kernels of issue #37, five runs each; median, with the smallest and the largest run in brackets (milliseconds).

| Kernel | Boa | SM no JIT | SM JIT |
| --- | ---: | ---: | ---: |
| fib(27) | 98 (96 to 99) | 57 (56 to 59) | 2 (2 to 5) |
| sieve(2e6) | 871 (867 to 896) | 350 (342 to 367) | 8 (7 to 9) |
| objects(3e5) | 973 (959 to 1,042) | 315 (314 to 363) | 6 (5 to 7) |
| arrays(2e5) | 446 (444 to 459) | 124 (119 to 135) | 11 (10 to 13) |
| strings(4e4) | 1,686 (1,660 to 1,755) | 54 (52 to 59) | 15 (13 to 17) |
| json(2e4 x5) | 1,799 (1,775 to 1,874) | 76 (76 to 85) | 71 (70 to 71) |
| total | 5,898 (5,811 to 6,101) | 992 (960 to 1,044) | 112 (111 to 122) |

Boa took 5.9 times as long as SpiderMonkey without compilers and 52.7 times as long with them (medians of the totals). These are hot loops: the compilers matter there (fib: 29 times faster with them), and on page scripts they hardly do (1.4 times). Strings and JSON are where Boa's interpreter is furthest from SpiderMonkey's even with the compilers off (31 and 24 times). The baseline of issue #37 had found a slow-strings anomaly on the old pin (3,089 ms); at the measured commit the strings kernel takes 1,686 ms.

## 7. Which target sites look usable on an interpreter

A site's *time on Boa* is the sum of what its scripts take to run once at load, with the stand-in for the page, on one thread. The classes are a judgement, not a measurement: **light** up to 250 ms (the delay is not noticed beside the network and layout), **moderate** 250 ms to 1 s (noticeable, acceptable), **heavy** over 1 s (the page waits for its scripts for a visible time, or longer than the user will).

| Class (time on Boa) | Sites | With a Boa gap | Median on Boa (ms) | Median on SM, no JIT (ms) |
| --- | ---: | ---: | ---: | ---: |
| Light: up to 250 ms | 48 | 4 | 3 | 1 |
| Moderate: 250 ms to 1 s | 32 | 8 | 578 | 65 |
| Heavy: over 1 s | 108 | 20 | 2,428 | 208 |
| Boa's process stopped (55, 84, 116, 145, 146) | 5 | | | |
| Not loaded in the recording step | 7 | | | |

- **Roughly 80 of the 188 sites (43%) look usable today on an interpreter** with the speed Boa has now: the light and the moderate sites. 12 of them have a Boa gap (a script that fails on Boa and not on SpiderMonkey), which can break a feature of the page or the whole page; the gaps are the first thing to fix, whatever the speed.
- **108 sites (57% of the 188) are heavy**, 42 of them over 3 s, and the heaviest (position 172) over 87 s. Ten sites make 37% of all Boa time. These are the sites that need the speed, and where a compiler (phase 3) or a faster interpreter has to bring Boa to the same order as SpiderMonkey's interpreter, which itself keeps 185 of the 188 sites under 1 s.
- **Position matters little, but it does matter:** the 50 highest-ranked sites are lighter (median 499 ms on Boa; 18 light, 10 moderate, 20 heavy of 48) than the 50 lowest (median 1,916 ms; 9 light, 5 moderate, 35 heavy of 49). The list's first 50 positions come from traffic rankings and the rest are leading sites by category (see the list).
- **What a faster Boa would do.** If a phase 3 baseline compiler makes Boa "a few times" faster than its interpreter, as the roadmap expects, then on page scripts, where compilers help SpiderMonkey by a factor of 1.4, a factor of 3 would bring the middle heavy site (2.4 s) to about 0.8 s, which is moderate. That is an extrapolation from SpiderMonkey's behaviour, not a measurement of Boa with a compiler.

13 of the 48 light sites have fewer than half of their script bytes in scripts that ran to the end on all three configurations, so part of their lightness is scripts that stopped early at the stand-in; their class may be too kind.

## 8. Test262, and the newer Boa

Test262 on the measured commit (`5174feed`, the features above; the script is `docs/design/boa-swap/measure/run_test262.sh`, variant `ours`): **43,759 passed, 8,038 failed, 1,781 ignored, none panicked; 81.67% of the 53,578 tests.** These are the figures of issue #38 for the upstream tag, test for test.

### The pin has moved

The measurement was made at `5174feed`. While it ran, milestone 4 of the Boa work moved the pin in `Cargo.toml` to `1c64cbd4192e927c805a43cd50d295bbcb9c7556`. To see whether that matters for the answer, `preck-js-measure` was built with the new pin as well, and two things were repeated (`compare_pin.py` compares the second with the matrix; its output is below). SpiderMonkey is the build of the matrix, unchanged.

**The kernels,** five runs each, median with the smallest and the largest run in brackets (milliseconds), Boa at the new pin against the table of section 6:

| Kernel | Boa at `1c64cbd` | Boa at `5174feed` |
| --- | ---: | ---: |
| fib(27) | 99 (97 to 122) | 98 (96 to 99) |
| sieve(2e6) | 924 (901 to 1,185) | 871 (867 to 896) |
| objects(3e5) | 1,004 (989 to 1,381) | 973 (959 to 1,042) |
| arrays(2e5) | 477 (458 to 575) | 446 (444 to 459) |
| strings(4e4) | 1,685 (1,662 to 2,344) | 1,686 (1,660 to 1,755) |
| json(2e4 x5) | 1,919 (1,829 to 2,506) | 1,799 (1,775 to 1,874) |
| total | 6,149 (6,003 to 8,113) | 5,898 (5,811 to 6,101) |

SpiderMonkey in the same run (no JIT 990 ms, JIT 110 ms) was where it was before (992 ms and 112 ms), so the machine had not changed; Boa's total is 4% higher and its runs are less steady. The differences are within the spread of the table.

**One more pass over the sites with Boa alone,** run like pass 2 (sites 55, 84, 116, 145 and 146 left out: their Boa processes are stopped or use the memory of the slot; section 9). Over the 8,106 scripts that were `ok` on all three configurations in the matrix:

| | |
| --- | --- |
| Scripts that were `ok` and are not `ok` at `1c64cbd` | 0 |
| Scripts that were not `ok` on Boa and are `ok` at `1c64cbd` | 0 |
| Boa in the matrix, sum of the medians of three runs | 439,197 ms |
| Boa in the matrix, sum of the second run | 456,283 ms |
| Boa at `1c64cbd`, one run | 427,916 ms (0.94 times the second run) |
| Per site (162 sites over 5 ms), ratio to the second run | median 0.97, smallest 0.52, largest 1.17 |
| By blocks of fifty positions (1 to 50, 51 to 100, 101 to 150, 151 to 200) | 1.04, 0.92, 0.88, 0.94 |

The first block overlapped with the compilation of Test262's tester for this section, in the other half of the container, and ran slower than the rest. Nothing in the outcomes changed: the Boa gaps of this report are the gaps at the new pin too, and the time is within the drift between runs (section 4).

**Test262 at `1c64cbd`** (the same script and variant): 43,759 passed, 8,038 failed, 1,781 ignored, none panicked: 81.67%. The same totals as at `5174feed` (the lists of failing tests were not compared one by one).

Nothing of this changes the answer. The figures of sections 1 to 7 are for `5174feed`; at `1c64cbd` they hold to within the drift between runs. The tables behind this section are [`results/kernels-newer-boa.tsv`](boa-vs-spidermonkey/results/kernels-newer-boa.tsv) and [`results/newer-boa.txt`](boa-vs-spidermonkey/results/newer-boa.txt) (the output of `compare_pin.py`).


## 9. What this method cannot show

1. **It does not run the sites.** The scripts run one after the other in a bare engine with a stub for the page. Nothing a script does to the DOM, to layout or to the network is done; a script that depends on a real answer takes the path for "nothing there", so some work is skipped (a script that stops early costs too little) and some is not what the page would do. 1,166 steps threw on every engine and are not in the ratios. The ratios are a statement about the engines on page-like code, not about the sites.
2. **It is one load.** Each script ran once, in the order of the document, and then the timers and listeners ran once. Interaction, scrolling, later timers, animation, `requestAnimationFrame`, workers and the second visit (a warm cache of compiled code) are not measured. Heavy web applications are mostly their later work, which this does not see.
3. **Scripts in the order of the document, without the network.** Real pages run scripts when they arrive, `async` and `defer` scripts interleave with parsing, and module scripts (305, against 9,538 classic ones) are not run at all.
4. **Boa's gaps shrink its time.** A script that Boa stopped or that threw there is not comparable and is left out, so Boa's totals are, if anything, too low. This is clearest at five sites whose Boa process had to be killed after the time limit (55, 84, 116, 145, 146) and where 286 scripts were not run on Boa at all; four of those five were stopped on SpiderMonkey with compilers too (at 55 only Boa was stopped), while SpiderMonkey without compilers finished at all five. They are not in the per-site tables. Sites 84, 116, 145 and 146 have only two runs: in pass 3 Boa used more memory there than the 9 GB that a build slot of the container allows, and the container killed the run, so the pass skipped them (their median is of two runs).
5. **The limits differ.** Boa cannot stop a file on time; it stops after 10 million loop iterations, and at its own limit of recursive calls. SpiderMonkey stops after 10 s. Scripts that one engine stops and the other finishes are in the gaps, not in the times.
6. **The machine is shared** and was not the same all through: 8 cores and 12 GB for pass 1 and the start of pass 2, 12 cores and 20 GB for the rest. Run 3 took 6% to 11% longer than run 1, depending on the configuration. The ratios hold; the absolute times are only for this machine on those days.
7. **One process per site, started cold.** The time includes the engine's own warm-up (SpiderMonkey's compilers need runs to start; Boa has nothing to warm up). The shutdown of the engine is not measured.
8. **Parse time is Boa's only.** SpiderMonkey does not report it, so the 45% is not set against anything. (Section 13 measures what Boa's parse would save if it skipped the functions that nobody calls.)
9. **Sizes are of what was fetched once.** The scripts of a site change from day to day (and A/B tests, consent pages and bot checks change what a site serves to a headless browser from a data centre). Another day gives other sites' numbers; the totals should move less.
10. **The sites' list is not a sample.** The first 50 positions are from traffic rankings; the other 150 are chosen by category (see the list).
11. **Our Boa lacked `Intl`** by choice of build (decision record 0003); six scripts failed on it. (It is built in since issue #516: decision record 0003, section 10. The parts of it that SpiderMonkey has and Boa 0.22 lacked, found by counting names in the scripts of the 155 readable front pages of the 200 sites (`intl_use.py`, `results/intl-use.txt`: `Intl.DateTimeFormat` on 83 sites, `Intl.NumberFormat` 52, `formatToParts` 44, `style: 'currency'` 38, `style: 'percent'` 21, `Intl.RelativeTimeFormat` 17, `Intl.DisplayNames` 15), are done since issue #523: numeric dates, currency, percent, unit, `formatToParts`, `formatRange`, `RelativeTimeFormat`, `DisplayNames` and `DurationFormat`. Left: the lines of section 10 of the record.)

## 10. The edit to the roadmap

The pull request proposes this edit to `ROADMAP.md`: the open question is answered and replaced by a narrower one, and the figures go into the JavaScript section where the roadmap says that heavy web apps run slowly until phase 3. See the diff of the pull request.

## 11. Rerunning it

From a checkout, with Rust 1.99.1 and a debug build of `servoshell` and `preck-headless` (`./mach build --features spidermonkey`; the first step only needs them to load the pages):

```sh
M=docs/measurements/boa-vs-spidermonkey
cargo build --release -p preck-js-measure --no-default-features --features spidermonkey
cp target/release/preck-js-measure /tmp/pjm-spidermonkey
cargo build --release -p preck-js-measure --no-default-features --features boa
cp target/release/preck-js-measure /tmp/pjm-boa
export PJM_BOA=/tmp/pjm-boa PJM_SPIDERMONKEY=/tmp/pjm-spidermonkey
OUT=/tmp/pjm-out
python3 $M/record_sites.py $OUT docs/measurements/compatibility-target-sites.csv 1 200 --jobs 3
python3 $M/run_kernels.py $OUT --runs 5
python3 $M/run_matrix.py $OUT docs/measurements/compatibility-target-sites.csv 1 200 --runs 1                 # pass 1
python3 $M/run_matrix.py $OUT docs/measurements/compatibility-target-sites.csv 1 200 --runs 2 --run-start 2   # passes 2 and 3
python3 $M/collect.py $OUT $M/results
python3 $M/figures.py $M/results
python3 $M/figures.py $M/results --per-site
python3 $M/errors.py $OUT          # for the person who runs it; not committed
```

To see whether a newer Boa changes the answer (section 8), build `preck-js-measure` with it, make a second output directory `NEW` with a link `NEW/scripts` to `$OUT/scripts`, and run `PJM_BOA=<the new build> PJM_PASS1_DIR=$OUT python3 $M/run_matrix.py NEW docs/measurements/compatibility-target-sites.csv 1 200 --runs 1 --run-start 2 --configs boa`, then `python3 $M/compare_pin.py $OUT NEW`.

Pass 1 must come first: the later passes use it to stop files and processes that it had to stop. Make each step short, run it when nothing else is using the machine, and delete `$OUT` afterwards: it holds the scripts of the sites (875 MB). The scripts of one pass add up to about 8 minutes of running time, and the processes that have to be killed add up to 27 minutes in pass 1 (nine of them at 180 s). `figures.py` needs only the tables in `results/`, so the numbers of this report can be checked without a browser, a network or an engine:

```sh
python3 docs/measurements/boa-vs-spidermonkey/figures.py docs/measurements/boa-vs-spidermonkey/results
```

## 12. Follow-ups

Not done in this issue; each is for the owner or the orchestrator to turn into a ticket if wanted.

- **Boa gaps.** Issue #495 did the recursion limit (30 of the 46 scripts; on the second recording, 13 of 27 steps) and the type errors that came from three faults of Boa itself: see section 3 and [`gaps-495.md`](boa-vs-spidermonkey/gaps-495.md). What is left: `Intl` (#516: six scripts on six sites; done since, and its gaps against SpiderMonkey since #523, see section 11), `arguments.callee.caller` in a function that is not strict (#518: one), and a stack overflow on deeply nested script and data, which the 46 do not hit (#517).
- **Does Boa parse more than it needs?** Answered in section 13 (issue #496): yes. Boa never calls 90.6% of the functions it compiles on these scripts, and lazy compile and a pre-parse would take 18% and 26% to 46% off its time. The recommendation there: build it after the page engine is in, lazy compile first.
- **Lazy parsing in the page.** Section 13's saving is for the stand-in page and is too high by an amount not known. When Boa is the page engine, count the functions that run on the real load, and decide step B of section 13.6 from that.
- **Measure again on the engine in the page.** When Boa is wired in as the page engine (milestone 4), the load time of the sites on Boa and on SpiderMonkey, with the DOM, is what the roadmap's question really asks. `preck-js-measure` and the scripts keep the standalone numbers to compare it with.
- **Module scripts** are not run in this measurement (305 of them); Boa's module loader is needed first.

## 13. How much would lazy parsing save? (issue #496)

- **Date:** 21 December 2026
- **Issue:** [#496](https://github.com/Preckster/project-sisu/issues/496)
- **Fork branch:** `lazy-parse-probe` on `Preckster/boa`, commit `21f551a7`, one commit on top of the pinned `1c64cbd`. It holds the measuring hooks and the tool `tools/lazy-probe`. It is **not merged and the pin has not moved**.

**In short.** On the scripts of 188 sites, run once at load as in sections 1 to 8, **Boa never calls 90.6% of the functions it compiles** (2.6 of 2.9 million), and 70% of the source text of the scripts sits in function bodies that nothing calls. Skipping those bodies in the parser and the compiler would take **26% to 46% off Boa's time** (the likely range, from a pessimistic and an optimistic way of costing the pre-parse), **52% at the very best**; skipping only their compile (keeping the parse as it is) takes **18%** off. That brings the middle site from 10.2 times SpiderMonkey's interpreter to between 7.0 and 4.7 times, not to parity: Boa stays 4.9 times slower than SpiderMonkey's interpreter even if the pre-parse cost nothing. **Recommendation: build it, later, not now** (section 13.6): lazy compile first, in the first Boa milestone after the page engine is in, then the pre-parse if the measurement in the page confirms it. The cost in the fork is about 2 to 3 weeks of one developer for lazy compile and 6 to 10 weeks for a pre-parser that keeps the early errors (estimates from the size of the code that changes; nothing was prototyped).

### 13.1 What Boa does today

Boa 0.22 at `1c64cbd` does everything for every function, whether it is ever called:

1. **Parse.** `FunctionBody::parse` (`core/parser/src/parser/function/mod.rs`) builds the tree of every function body as the parser reaches it, nested functions included, and reports its early errors.
2. **Scope analysis.** `analyze_scope` (`core/ast/src/scope_analyzer.rs`, 2,581 lines) walks the whole tree of the script once and decides, for each function, which bindings live in registers and which in environments, from the variables that inner functions capture.
3. **Compile.** The compiler (`core/engine/src/bytecompiler/mod.rs`, `FunctionCompiler::compile`) compiles each nested function when it compiles the function around it, and keeps the bytecode in the constants of the outer code block (`Constant::Function`). When the script has been compiled, every function of it has its bytecode, and the script keeps the code block in place of the tree (`ScriptPhase`).

Nothing in the fork is lazy. The probe shows where the time goes: **parse, scope analysis and optimiser are 52.6% and compile 30.3% of Boa's time on these scripts; running the code is 16.8%.** A baseline JIT (phase 3) can only speed up the last part: if the run time fell to nothing, Boa would still take 83% of today's time, 8.4 times SpiderMonkey's interpreter.

### 13.2 Method

Not a prototype of a lazy parser (section 13.5 says why that is not small), but a measurement of what one would skip. The branch `lazy-parse-probe` adds hooks to Boa at the pinned commit and a program, `lazy-probe`, that runs the recorded scripts of one site in one process the way `preck-js-measure` does (same `shim.js`, same order, same limits). For every function body it takes:

- the **time to parse the body** (inclusive of the bodies nested in it), and the time of scope analysis and of the optimiser for the whole script;
- the **time to compile the function**, when its code block is made;
- **whether a call frame of the function was pushed**, by the end of the process: that is, by the end of the scripts and of the `after` step that runs the queued timers and listeners once;
- the **time to tokenise** every body that was never called, once more on its own (a lexer that picks regular expression or division from the previous token, without a grammar). This is the least that a pre-parser does.

A function is **maximal uncalled** when it is never called and the function around it was called or it is at the top level of a file: a lazy parser skips exactly these bodies, and the ones nested in them go with them. The scenarios take these bodies out of the plain run:

| Scenario | What is saved |
| --- | --- |
| compile only | the compile of the maximal uncalled functions; the parse stays as it is (the tree is kept and compiled at the first call) |
| lazy, free pre-parse | that, plus the parse of their bodies, plus the share of scope analysis and optimiser that their size is in the script: the best case, where skipping costs nothing |
| lazy, lexer only | the same, less the measured time to tokenise those bodies |
| lazy, half a parse | the same as the free pre-parse, less half of the parse time of those bodies (an assumption: a syntax-only parse that builds no tree costs about half) |
| lazy, cautious | the pessimistic end: compile, plus half of the parse of the bodies, nothing for scope analysis (a pre-parser still has to find the free variables of what it skips), less the tokens of the called bodies, which are read twice (by the pre-parse and by the full parse at the first call) |

"Boa afterwards" is the plain run's time less the saved time, with the saved milliseconds scaled from the probe to the plain run (the probe's total is within 2% of the plain run's). Every number below is computed from [`results/lazy-scripts.tsv`](boa-vs-spidermonkey/results/lazy-scripts.tsv) by `lazy_figures.py`.

**The scripts are not those of sections 1 to 8.** The recorded scripts were deleted after that measurement, as the ticket asked, so the 200 sites were recorded again on 21 December by the same procedure. 192 sites loaded; the recording step got an HTTP 500 for positions 45, 55, 103, 133, 141, 142, 172 and 184 (positions 40 and 185, which did not load the first time, did). Position 172, the heaviest site of section 7, and position 55 are therefore not in this table. Sites 84, 116, 145 and 146, whose Boa process went over the memory of a build slot in sections 5 and 9, failed here too (the processes were capped at 7 GB so that each failed alone) and are not in it either. The comparable steps are 7,952, against 8,161 in section 4, and there is one run of each configuration, not three.

### 13.3 What was measured

| | Sum over the comparable scripts (ms) |
| --- | ---: |
| Boa, plain run | 353,361 |
| SpiderMonkey, no JIT | 35,085 |
| SpiderMonkey, JIT | 25,991 |
| Boa / no JIT, Boa / JIT | 10.1, 13.6 |
| Boa's parse in the plain run (section 4: 45%) | 185,223 (52.4%) |
| Boa under the probe | 346,061 |

The ratios are close to those of section 4 (11.6 and 16.8). The share of parsing is not: **52.4% here against 45% there.** The scripts are not the same, one run is not the median of three, and the heaviest site is missing; which of these moves the share by 7 points was not tested. What this section says about parsing is about these scripts.

Where Boa's time goes (probe):

| Phase | Milliseconds | Share of Boa's time |
| --- | ---: | ---: |
| Parse proper (lexer and parser) | 107,711 | 31.1% |
| Scope analysis | 64,737 | 18.7% |
| Optimiser (constant folding and the like) | 9,494 | 2.7% |
| = `Script::parse`, what the plain run calls parse | 181,942 | 52.6% |
| Compile to bytecode (every function body, at once) | 104,911 | 30.3% |
| Run (and the promise jobs) | 58,281 | 16.8% |
| Not in a phase (between the clocks) | 927 | 0.3% |

The functions:

| | Count |
| --- | ---: |
| Functions compiled (all comparable scripts) | 2,885,743 |
| of them called at least once | 270,800 (9.4%) |
| never called | 2,614,943 (90.6%) |
| maximal uncalled (a lazy parser skips these bodies) | 1,161,177 |
| Source of the scripts (UTF-16 code units) | 622,934,576 |
| in function bodies at the top of a file | 589,232,890 (94.6%) |
| in maximal uncalled bodies | 433,083,188 (69.5%) |

What lazy parsing could save (probe, milliseconds):

| | Milliseconds | Share |
| --- | ---: | ---: |
| Parse of all function bodies at the top of a file (inclusive of nested) | 90,395 | 83.9% of parse proper |
| Parse of the maximal uncalled bodies | 66,564 | 61.8% of parse proper, 19.2% of Boa |
| Compile of the maximal uncalled functions | 61,446 | 58.6% of compile, 17.8% of Boa |
| Tokenising those bodies only (the least a pre-parser does) | 20,888 | 31.4% of their parse; 16 bodies that the tokeniser stopped on |
| Tokenising every file only | 26,536 | 24.6% of parse proper |

The **share of parse time that a lazy parser could skip** is thus 62% of the parse proper (the bodies that nobody calls); the least that a pre-parser has to spend on those bodies is 31% of their parse. With scope analysis and the compile of the same bodies, the scenarios are:

| Scenario | Saved (probe ms) | Share of Boa's time | Boa afterwards (plain-scale ms) | Boa / no JIT | Boa / JIT | Share of the gap to no JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| compile only | 61,446 | 17.8% | 290,619 | 8.3 | 11.2 | 19.7% |
| lazy, free pre-parse | 178,734 | 51.6% | 170,857 | 4.9 | 6.6 | 57.3% |
| lazy, lexer only | 157,846 | 45.6% | 192,186 | 5.5 | 7.4 | 50.6% |
| lazy, half a parse | 145,452 | 42.0% | 204,841 | 5.8 | 7.9 | 46.7% |
| lazy, cautious | 88,616 | 25.6% | 262,876 | 7.5 | 10.1 | 28.4% |

By the size of the script (the saving is in the big ones):

| Script size (bytes) | Scripts | Boa (ms) | Boa / no JIT | Functions called | Source in maximal uncalled bodies | Saved: compile only | Saved: lazy, lexer only |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 to 1,000 | 2,771 | 1,088 | 2.9 | 45.2% | 23.8% | 0.9% | 2.7% |
| 1,000 to 10,000 | 1,747 | 2,906 | 3.5 | 16.1% | 56.0% | 6.9% | 25.0% |
| 10,000 to 100,000 | 2,057 | 22,050 | 6.8 | 12.0% | 70.6% | 13.5% | 48.6% |
| 100,000 to 1,000,000 | 1,109 | 251,138 | 12.2 | 10.3% | 67.6% | 18.6% | 44.8% |
| 1,000,000 and over | 88 | 68,722 | 9.8 | 5.4% | 74.0% | 18.5% | 53.4% |

Scripts of 10 kB and over are 98.8% of Boa's time. A lazy mode that starts at 10 kB would lose almost nothing and would leave the small scripts (where 45% of the functions run) on the plain path.

Per site, Boa against SpiderMonkey's interpreter, and the classes of section 7:

| Boa / SpiderMonkey no JIT, per site | 10th percentile | Median | 90th percentile |
| --- | ---: | ---: | ---: |
| Now | 4.9 | 10.2 | 19.3 |
| Lazy compile only | 4.5 | 8.2 | 14.8 |
| Lazy parse, cautious | 4.0 | 7.0 | 13.7 |
| Lazy parse, lexer only as the pre-parse | 2.6 | 4.7 | 9.1 |

| Class of the site's time on Boa | Light (up to 250 ms) | Moderate (250 ms to 1 s) | Heavy (over 1 s) |
| --- | ---: | ---: | ---: |
| Now | 52 | 30 | 106 |
| Lazy compile only | 52 | 34 | 102 |
| Lazy parse, cautious | 58 | 39 | 91 |
| Lazy parse, lexer only as the pre-parse | 67 | 54 | 67 |

The ten sites with most Boa time are 24.6% of all of it; lazy parsing (lexer only) takes 39.7% off their time. Per script of over 5 ms of parse, the parse of the uncalled bodies is 52% of the script's parse at the median (2,141 scripts).

### 13.4 Limits

1. **The stand-in page calls fewer functions than a page does.** A function counts as called if a frame was pushed by the end of the `after` step. On a real page, events, later timers, the DOM's own callbacks and interaction call more, and the scripts that threw early on the stub (1,242 steps) did not reach the code that calls some functions. So the share of uncalled functions is **too high**, and the saving with it. By how much is not known; it is the main reason for the recommendation to measure again in the page (section 13.6). The cautious scenario is the one to plan with.
2. **No prototype.** The scenarios say what the bodies that were never called cost, not what a lazy mode saves: a real one adds work (the pre-parse, the full parse of the called functions, the compile at the first call, bookkeeping for the placeholder). The scenarios put numbers on that work by assumption (a lexer; half a parse; reading the called bodies twice); none of them is measured on a real pre-parser. The lexer-only scenario is a floor of the pre-parse cost, not a plan: it finds no early errors (section 13.5). The tokeniser stopped on 16 of 1,161,177 bodies (a regular expression that it took for a division), so a token-level skipper is nearly, not wholly, right without the grammar.
3. **The split of scope analysis and the optimiser is by size.** They run once per script, not per function; a body's share is its bytes over the script's. Their cost for the skipped bodies is probably not proportional (a pre-parser must still find the free variables of what it skips), which is why the cautious scenario takes no saving there.
4. **One run per configuration and one probe run,** on a shared machine (section 1), over scripts recorded once. A single script's time is good to about 15% (section 4); the sums are steadier.
5. **The data are not those of sections 1 to 8** (section 13.2): another recording, no heaviest site, and the parse share is 52% against 45%. The sites that are not in the table are among the heaviest, where a saving would count most in seconds.
6. **Memory is not measured.** Lazy compile keeps the tree of every function that is not yet called, where Boa now drops the tree after the compile, and Boa's tree is larger than its bytecode. Sites 84, 116, 145 and 146 already go over 7 GB on Boa. Whether lazy compile saves or costs memory is open (a pre-parser that keeps only the source, which Boa keeps anyway, would not have the problem).
7. **Only the first run of a script.** Code that a browser keeps between visits (SpiderMonkey and V8 can cache the bytecode of functions that ran) is not in this measurement.

### 13.5 What a lazy mode needs in the fork

An estimate from reading the code at `1c64cbd`, not a measurement. There are two separate things, and the first is much smaller than the second.

**A. Lazy compile (keep the tree; compile a function at its first call).** Saves the 17.8% of the table above, nothing of the parse.

- A placeholder code block for a function that has not been compiled: the function object needs only its length, name, kind and `this` mode, which come from the tree, not from the bytecode. `Constant::Function` and `create_function_object_fast` (`core/engine/src/vm/code_block.rs`) have to accept it.
- The tree of the function (parameters, body, scopes) must outlive the compile of the script: a reference-counted body instead of one owned by the script's tree.
- Every way to enter a function (call, construct, generator and async entry, class constructors and field initialisers, `Function.prototype.toString` for the source) has to trigger the compile; `push_frame` in `core/engine/src/vm/mod.rs` is the common point.
- Size: about 1,000 to 2,000 lines in `core/engine` and `core/ast`, with tests; **2 to 3 weeks** of one developer, and a Test262 run to show that nothing changed. Early errors, scope analysis and the output of the parser do not change.

**B. Lazy parse (a pre-parse that skips a body; the full parse at the first call).** Saves the rest of the table (8 to 28 points more than A).

- **A pre-parse that finds the end of the body and its early errors.** The language reports a syntax error in a function that nobody calls when the script is parsed; SpiderMonkey's lazy parse is a full syntax check without a tree. A lexer that only matches braces (the probe's) would lose those errors, and Test262 has negative tests for them (not tried here). A syntax-only mode in Boa's parser means that every production (15,000 lines in `core/parser/src/parser`, all of which build the tree directly) needs a way not to build one, or a second, smaller recogniser for the same grammar that has to be kept equal to it.
- **Free variables of a skipped body for scope analysis.** Which bindings of the outer function are captured decides where they live, so the pre-parser must report the names that a skipped body reads, writes or declares, and whether it uses `arguments`, `this`, `super`, `new.target` or direct `eval` (and `with`). `scope_analyzer.rs` is built on the whole tree and would have to take these summaries for skipped bodies.
- **A full parse from the middle of a script.** An entry in the parser that parses one function body from its source offset, with the flags the outer context gave it (strict, `yield`, `await`, `super`, class fields, private names), in the scope of the outer function, and with correct line and column numbers; then the same compile as in A.
- Size: about 5,000 to 8,000 lines in `core/parser` and `core/ast`, **6 to 10 weeks** of one developer with reviews, and then the cost of keeping the fork's parser in step with upstream Boa, whose parser changes often (every merge of upstream touches it). Test262 must be run for the early errors.

### 13.6 Recommendation

**Build lazy parsing, but later, not now, and in two steps.**

- **Not now.** The saving shown is for a stand-in page and is too high by an amount not known (limit 1). The Boa milestone 4 work that is open (the page engine, with issue #443 after #435 and #440) is what makes a measurement in the page possible, and speed does not help a page that does not run yet. A lazy mode touches the parser and the scope analysis of a fork that is still being brought in step with upstream. Nothing is lost by waiting one milestone.
- **Not "not at all".** Even in the cautious case the middle site goes from 10.2 times SpiderMonkey's interpreter to 7.0 and the heavy sites from 106 to 91; in the likely best case to 4.7. Parse and compile are 83% of Boa's time on page scripts and running is 17%, so a baseline JIT (phase 3) works on the 17% only and cannot bring Boa near SpiderMonkey on these pages without this. It is the largest single item that the measurements of this report have found.
- **Later, in the first Boa milestone after the page engine is in** (before the phase 3 JIT):
  1. **Step A, lazy compile** (2 to 3 weeks; 18% of Boa's time on the stand-in page). First measure the memory of keeping the tree on the four sites that already go over 7 GB; if it costs more than it saves there, keep the tree only for scripts of 10 kB and over.
  2. **Step B, the pre-parse** (6 to 10 weeks; 8 to 28 more points) **only if** the measurement in the page (the follow-up in section 12) still shows parse and scope analysis at 40% of Boa's time or more on the heavy sites after step A. It should start at scripts of 10 kB, keep the early errors (a syntax-only recogniser, not a brace matcher) and be behind a switch until Test262 shows no change.
- The fork's branch `lazy-parse-probe` stays as it is, for the measurement in the page to reuse. It is not meant to be merged, and **the pin does not change**.

### 13.7 Rerunning it

The recorded scripts were deleted after the run, so a rerun records them again. From a checkout of this repository and of the fork at the branch `lazy-parse-probe`, with the two programs of section 11 built:

```sh
M=docs/measurements/boa-vs-spidermonkey
( cd <fork> && cargo build --release -p boa_lazy_probe )          # target/release/lazy-probe
export PJM_BOA=/tmp/pjm-boa PJM_SPIDERMONKEY=/tmp/pjm-spidermonkey PJM_PROBE=<fork>/target/release/lazy-probe
OUT=/tmp/pjm-out
python3 $M/record_sites.py $OUT docs/measurements/compatibility-target-sites.csv 1 200 --jobs 3
python3 $M/run_matrix.py $OUT docs/measurements/compatibility-target-sites.csv 1 200 --runs 1    # pass 1 only
python3 $M/run_probe.py $OUT docs/measurements/compatibility-target-sites.csv 1 200
python3 $M/lazy_collect.py $OUT $M/results
python3 $M/lazy_figures.py $M/results
```

Run Boa and the probe under a memory cap (`ulimit -v 7000000` in a small wrapper script named by `PJM_BOA` and `PJM_PROBE`), so that a site that goes over the memory of a build slot fails alone and does not make the kernel kill the whole command (that happened to the first attempt at site 84). The recording took 14 minutes, the matrix about 1 hour 5 minutes for the three configurations, the probe 13 minutes. `lazy_collect.py` needs `OUT/record-*.jsonl`, `OUT/scripts/*/meta.tsv` and `OUT/raw/`; `lazy_figures.py` needs only the committed table. Delete `OUT` afterwards (the scripts of the second recording are 399 MB).
