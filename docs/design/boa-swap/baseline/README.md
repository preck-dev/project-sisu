<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The SpiderMonkey baselines

- **Date:** 9 and 10 December 2026
- **Issue:** [#37](https://github.com/Preckster/project-sisu/issues/37)
- **Builds on:** [the plan for replacing SpiderMonkey with Boa](../../boa-swap.md), sections 4.9 and 6 (issue 4 of milestone 1), and [decision record 0003](../../../decisions/0003-boa-and-wasmtime.md)

This directory holds what the default build does today, so that every later milestone has something to be compared with: the web platform test results with SpiderMonkey's compilers on and off, the reference tests that contain no script, and the six kernels on SpiderMonkey and on Boa.

**What was measured.** Commit `e61b8e43317f0b90e0077ad217ae964e4fef12aa`, the tip of `dev` when the runs began. Its engine code is Servo's. The build is the default one, `./mach build`: a **debug** build of servoshell, SHA-256 `6aa5a23740a57a1ef2a42239d79f1869656d10b9307815ef40c5340c6f85d8d2`. Every slice of both runs was started from a checkout of that commit with only the files of this directory and of `measure/` added, and ran the same binary. The commits that landed on `dev` since (the `preck-js` crate, `preck-headless`, decision record 0003) do not change what the browser does, and are not in the binary.

**The machine.** An AMD Ryzen 7 5800X (8 cores, 16 threads), Linux 7.0.14, in a guest system that was allowed 8 cores, 12 GB of memory and 4 GB of swap. The guest is shared by the team's builds and tests, which take turns one at a time; the host also ran other guests, so the machine was not quiet. The test runner used 8 processes.

## Web platform tests

### What was run

`./mach test-wpt` with its defaults: the tests that `tests/wpt/include.ini` selects (it skips a large part of the suite, and every directory Servo does not support), of the types `testharness`, `reftest`, `wdspec` and `crashtest`. That is **63,968 test ids**, in 95 top-level directories (the mozilla and WebGL tests of the tree count as `_mozilla` and `_webgl`). A test with variants counts once per variant.

| Run | Command (one slice) | File |
| --- | --- | --- |
| Default preferences | `./mach test-wpt --processes 8 --log-raw LOG DIRECTORY...` | [`wpt-default.tsv`](wpt-default.tsv) |
| SpiderMonkey's compilers off | `./mach test-wpt --processes 8 --pref js_disable_jit=true --log-raw LOG DIRECTORY...` | [`wpt-nojit.tsv`](wpt-nojit.tsv) |

The runs were made in **slices**, each its own `./mach test-wpt` over some directories, because the system the team builds in lets one job work at a time, and a run of 3 hours must not hold it. [`wpt-slices.txt`](wpt-slices.txt) lists the slices. The raw logs of a run are combined by [`measure/wpt_summary.py`](../measure/wpt_summary.py).

Naming a directory on the command line also runs the tests below it that `include.ini` skips (2,932 more tests in all). The summary leaves them out with `--only`, so that it counts exactly the 63,968 tests of the default selection.

### What the files say

One line per top-level directory, tab separated, then a line `TOTAL`. The first lines of each file say how it was made.

| Column | Meaning |
| --- | --- |
| `tests` | tests that finished |
| `passed` | tests that passed completely: a reference test or crash test that reports `PASS`, or a script test whose harness reports `OK` and whose subtests all report `PASS` |
| `subtests` | subtests of script tests |
| `sub_passed` | subtests that report `PASS` |
| `timeout`, `crash` | tests that report `TIMEOUT` or `CRASH` |
| `seconds` | the sum of the tests' own running times; the tests run in parallel, so this is not elapsed time |

"Passed" means what the test reports now. It is not compared with `tests/wpt/meta`, which says what Servo expects: a test Servo is known to fail counts as not passed here, and so does one that fails intermittently when it fails in this run.

### The totals

| | Default preferences | `js_disable_jit=true` |
| --- | --- | --- |
| Tests | 63,968 | 63,968 |
| Tests passed completely | 40,920 | 40,475 |
| Subtests | 2,199,690 | 2,009,505 |
| Subtests passed | 2,073,158 | 1,880,789 |
| Tests that timed out | 1,001 | 1,060 |
| Tests that crashed | 53 | 56 |
| Time the tests ran, added over the slices | 2 h 52 min (19 slices) | 2 h 59 min (20 slices) |
| Time from the first slice's start to the last slice's end | about 7 h 50 min for both runs together, with the lock shared with other jobs | |

**What differs between the two runs.** Almost all of it is one directory. `wasm` has 413 tests that pass completely with the compilers on and 5 with them off, and 191,940 subtests that pass against 25: SpiderMonkey runs WebAssembly through its compilers, and `js_disable_jit` takes them away, so the engine without compilers cannot run Wasm at all. That bears on the plan: the "interpreter only" configuration has no WebAssembly in it, and the figures for it should be read without the `wasm` line ([4.5](../../boa-swap.md#45-webassembly-through-wasmtime) puts WebAssembly on Wasmtime). Everywhere else the two runs are within a few tests of each other (`content-security-policy` 28 tests, `streams` 4, everything else 3 or fewer), which is the size of run-to-run noise, not an effect of the compilers: **each configuration was run once, so the noise itself was not measured.**

**Time.** One run is about 3 hours of test time. The wall time of the slices was longer, because each slice started with 2 to 3 minutes of copying the checkout into the build system and updating the test manifests, and waited for the lock behind other jobs. A single `./mach test-wpt` with no directory would take about 3 hours and would hold the lock for all of it.

### The raw logs

The raw logs are 1.4 GB (default) and 1.4 GB (compilers off) of JSON lines, the `--log-raw` output of the slices put one after the other (most of it is the 1.15 million subtests of `encoding`). They are not in the repository. Each is attached to the ticket of this work, compressed with `xz -9` (28 MB and 27 MB) and cut into two parts each, to fit the size limit of an attachment. SHA-256 sums:

```
d744f7dcdb5352e617eee24e0b0f61f8aadf218c6850be3bd3e783cc7ca558fe  wpt-spidermonkey-default-raw.log.xz.part00
32932647f22d346fea0e35648dcc1e947c36d8ebaa1daccd0b3236847dcccc5e  wpt-spidermonkey-default-raw.log.xz.part01
e7a5fe0344b0c9d012597cb3547b8af4623f55c29fa6d327655862472f654131  wpt-spidermonkey-nojit-raw.log.xz.part00
25f0c3d1fdfc690eea38161e5b96e950f5641eb9dd9511e7ea74f3fc28e00fb3  wpt-spidermonkey-nojit-raw.log.xz.part01
```

To read one: `cat wpt-spidermonkey-default-raw.log.xz.part* | xz -d > default.log`.

### How to repeat a run

From the root of a checkout of the commit above, after `./mach build` (see [building.md](../../../building.md)):

```sh
# the list of test ids, for --only (a few minutes; it starts no browser)
.venv/bin/python docs/design/boa-swap/measure/wpt_list_tests.py | grep '^/' > ids.txt

# the run: all of it in one go, or slice by slice as in wpt-slices.txt
./mach test-wpt --processes 8 --log-raw default.log
./mach test-wpt --processes 8 --pref js_disable_jit=true --log-raw nojit.log

# the summary
python3 docs/design/boa-swap/measure/wpt_summary.py --only ids.txt default.log > summary-default.tsv
```

With slices, give every slice its own log and give all the logs to `wpt_summary.py`; the last result for a test wins. `./mach test-wpt` exits with 1 whenever any test has an unexpected result, which Servo's tree always has; that is not an error of the run. To compare a later run with these files, run the same command with the same options and read `TOTAL`; a different number of processes, a release build or another machine moves the timeouts.

**Not measured:** the noise between two runs of the same configuration (a second run of each would show it); a release build (all the figures here are of a debug build, the default one, which is slower and times out more than a release build does); any platform but Linux.

## Reference tests that contain no script

[`script-free-reftests.txt`](script-free-reftests.txt): **21,066 of the 26,195 reference tests** that `./mach test-wpt` runs. A test is on the list if neither it nor any reference it names, directly or through a reference's own `match` and `mismatch` links, has a `script` element, an event handler attribute (a name that starts with `on`) or a `javascript:` URL. The command that made it is in the first lines of the file. One test on the list is marked `reftest-wait`, which waits for script to say it is ready, so it cannot finish; the plan's milestone 4 should leave it out. Pages that a test loads through `iframe`, `object` or `img` are not followed.

By directory, the largest: `css` 19,088, `html` 577, `svg` 562, `_mozilla` 534, `mathml` 155.

## The six kernels

The kernels are [`probe/bench/kernels.js`](../probe/bench/kernels.js): one file, no DOM, run in servoshell through [`probe/bench/page.html`](../probe/bench/page.html) and in Boa through the probe's `bench` program. Milliseconds, **median of three runs** (the smallest and largest run in the table below), on the machine above, in the same container, in one sitting. The checksums agreed across all four columns and all twelve runs.

| Kernel | Boa 0.22.0 as pinned by 0003 | Boa 0.22.0, default features | SpiderMonkey, compilers off | SpiderMonkey, defaults |
| --- | --- | --- | --- | --- |
| `fib(27)`, calls | 96 (95 to 98) | 100 (99 to 102) | 54 (54 to 64) | 2 (2 to 3) |
| Sieve over a typed array, 2 million | 871 (868 to 877) | 868 (864 to 906) | 342 (337 to 363) | 8 (7 to 8) |
| Objects and methods, 300,000 | 968 (960 to 980) | 1,020 (1,016 to 1,025) | 285 (283 to 285) | 5 (5 to 5) |
| Array `map`, `filter`, `sort`, `reduce`, 200,000 | 446 (446 to 447) | 466 (462 to 471) | 123 (123 to 124) | 10 (10 to 10) |
| Strings and a regular expression, 40,000 | 3,089 (3,067 to 3,146) | 1,695 (1,674 to 1,727) | 54 (54 to 55) | 15 (15 to 15) |
| JSON, 20,000 objects 5 times | 1,833 (1,799 to 1,842) | 1,815 (1,787 to 1,841) | 76 (74 to 78) | 68 (68 to 69) |
| **Total** | **7,290** (7,273 to 7,365) | **5,969** (5,956 to 6,013) | **937** (928 to 963) | **108** (107 to 110) |

**The plan's table is confirmed for SpiderMonkey and for Boa with default features,** which is the build the probe made: every cell is within a few per cent of the plan's (940 and 109 against 937 and 108; 5,857 against 5,969), the order of the kernels is the same, and the plan's reading holds: Boa took 6.4 times as long as SpiderMonkey without compilers and 55 times as long as with them. The plan's table has been updated to carry both Boa columns.

**What is new is the pinned build.** Decision record 0003 pins Boa with default features off and `annex-b`, `float16` and `xsum` on. Boa's own defaults are `float16`, `xsum` and `temporal`. Built as pinned, Boa took **1.8 times as long on the strings kernel** (3,089 ms against 1,695 ms), and the other five kernels did not change beyond the noise (within about 5 per cent). So the figure to compare later builds with is the first column: Boa took 7.8 times as long as SpiderMonkey without compilers and 67 times as long as with them (7,290 against 937 and 108). On the strings kernel it took 57 times as long as SpiderMonkey's interpreter.

**The cause of that was looked for, and not found.** Four more builds, three runs each, in the same sitting as a second run of the pin (milliseconds, median; the other kernels were within 8 per cent of the pin's in all of them):

| Features switched on (default features off) | Strings kernel | Total |
| --- | --- | --- |
| `annex-b`, `float16`, `xsum` (the pin, run again) | 3,106 | 7,375 |
| `float16`, `xsum` | 3,093 | 7,277 |
| `annex-b` | 1,657 | 5,799 |
| `annex-b`, `float16`, `xsum`, `temporal` | 1,653 | 5,746 |

Together with the default features (`float16`, `xsum`, `temporal`: 1,695) the pattern is that the kernel is slow when `float16` and `xsum` are on and `temporal` is not, and fast in every other combination tried. `cargo tree` shows no difference between the pin and the `annex-b` build except the two crates the features add, `float16` and `xsum`, which the strings kernel does not use; so the effect looks like one of code layout or of the dependencies' own feature choices, not of the work done. It matters for what comes next: `temporal` cannot be switched on while SpiderMonkey is in the tree (record 0003, section 1), so the pin stays on the slow side of this, and issue #39 and later measurements of speed should compare with the first column and not with the plan's old one. Finding which of `float16`, `xsum` and `temporal` is the cause is a follow-up.

**Boa was upstream's, at the tag.** The fork of record 0003 does not exist yet. Its only change so far, `icu-range`, widens the range of ICU4X versions in Boa's manifests and changes no Boa source, and with `intl` and `temporal` off the pin does not build the code that uses ICU4X. The crate `boa_engine` 0.22.0 on crates.io was packaged from commit `337a3668a0dc86dd401ea20906e782249a64a228`, the tag `v0.22`, as record 0003 shows from its `.cargo_vcs_info.json`. The program that ran is therefore the source of the pin, and the kernels will be run again on the fork's commit when it exists, which should give the same figures.

The probe's `bench` program is built in a scratch directory of its own, with Boa as its only dependency, so that Wasmtime and the probe's other programs are not built and the probe's manifest is untouched. Cargo took the newest compatible version of everything below Boa, as it does for the probe; no lock file was kept.

### How to repeat the kernels

From the root of a checkout, after `./mach build --features spidermonkey`:

```sh
M=docs/design/boa-swap/measure
{
  $M/run_kernels.sh target/debug/servoshell default
  $M/run_kernels.sh target/debug/servoshell nojit --pref js_disable_jit=true
  $M/bench_boa.sh pin          # decision record 0003's features
  $M/bench_boa.sh defaults     # Boa's default features, as the probe built it
  $M/bench_boa.sh features=float16,xsum    # any other set of features, defaults off
} > kernels.txt
python3 $M/kernel_table.py < kernels.txt
```

`bench_boa.sh` needs `cargo` and the pinned toolchain; it takes about a minute to build. `kernel_table.py` prints the medians and the smallest and largest run, and exits with 1 if the checksums of any two runs differ.
