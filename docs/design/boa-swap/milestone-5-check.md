<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Milestone 5's check: scripts run on the Boa build

- **Issue:** [#637](https://github.com/preck-dev/project-sisu/issues/637), issue 16 of [milestone 5](milestone-5.md)
- **Builds on:** [`milestone-5-kernels.md`](milestone-5-kernels.md) ([#636](https://github.com/preck-dev/project-sisu/issues/636)), [`reftests-on-boa.md`](reftests-on-boa.md) ([#635](https://github.com/preck-dev/project-sisu/issues/635)), the four directories to 90 % ([#634](https://github.com/preck-dev/project-sisu/issues/634), pull request [#1540](https://github.com/preck-dev/project-sisu/pull/1540))
- **Date:** 25 December 2026. Unless a row says otherwise, `dev` at `afd87562`

The plan's check for milestone 5 is in [the plan](../boa-swap.md), section 5, with what milestone 4's check added to it. This page has the table of its items (section 1), what is not met and what the figures do not cover (section 2), the web platform tests (section 3), the stub count (section 4), wall observation 3 (section 5), Windows (section 6) and how to repeat it (section 7).

## In brief

| Question | Answer |
| --- | --- |
| Does the milestone pass the plan's check? | **Not in full. One item is not met as written:** "crashes on none". 8 tests of the four directories end as `CRASH` on Boa. The same 8 do on SpiderMonkey (section 2). The other items are met, on Linux, two of them with figures of an older commit. |
| How much of what SpiderMonkey's build passes does Boa pass? | Without worker variants, from **92.59 %** (timers) to **99.97 %** (`html/dom/`); `dom/` is **99.86 %** (section 3). |
| What is the stub count? | **12** in the scripting crates and the stand-in (24 at the start of the milestone), none marked `5`. |
| Wall observation 3? | **Not reached:** 99.86 % of `dom/`, against the wall at under 70 %. |

## 1. The plan's check, item by item

| Item of the check | Issue | Command or figure that covers it | Met? |
| --- | --- | --- | --- |
| The build-check page with its script shows "The script ran: 6 x 7 = 42" | 1 ([#614](https://github.com/preck-dev/project-sisu/issues/614)) | [`pictures/check-page.sh`](pictures/check-page.sh) `plain`, `ban` and `same`, in `build-linux.yml` ([run on `afd87562`](https://github.com/preck-dev/project-sisu/actions/runs/51802867664)): the picture of Boa, with and without the ban on new machine code, is the same 23,847 bytes (SHA-256 `51971aa1…`) as the page that shows the text without a script, and as SpiderMonkey's | **Yes** |
| `./mach test-wpt` runs against the Boa build and reports | 4 ([#627](https://github.com/preck-dev/project-sisu/issues/627)) | `./mach test-wpt --processes 4`: 1,351 tests of the four directories ran to an end (section 3). CI runs `console/`, the timers, `dom/events/` and `dom/nodes/` with `etc/ci/boa_wpt.py`, in the run above: "The tests are as the list says", 430 s | **Yes** |
| In `dom/`, `html/dom/`, `html/webappapis/timers/` and `console/`, at least 90 % of the subtests that SpiderMonkey's build passes | 13 ([#634](https://github.com/preck-dev/project-sisu/issues/634)) | [`measure/wpt_both_builds.py`](measure/wpt_both_builds.py): 97.87 %, 99.86 %, 99.97 % and 92.59 % (`console/`, `dom/`, `html/dom/`, timers). Worker variants left out, as [milestone 5](milestone-5.md) decides (D8); section 3 has them | **Yes**, without worker variants |
| And crashes on none | 8, 13 | The same run: **8 `CRASH` on Boa**, the same 8 on SpiderMonkey, none only on Boa; no worker variant among them | **No** as written (section 2) |
| The kernels and the collection pause are measured again on this build | 15 ([#636](https://github.com/preck-dev/project-sisu/issues/636)) | [`milestone-5-kernels.md`](milestone-5-kernels.md), release builds at `a209a292`: the six kernels take 5,439 ms; one collection takes 22.5 ms with 100,000 nodes and 298 ms with 1,000,000 | **Yes**, at the older commit |
| The reference tests without script give the same results on both builds | 9, 14 ([#635](https://github.com/preck-dev/project-sisu/issues/635)) | [`reftests-on-boa.md`](reftests-on-boa.md), at `9651dfb3`: **21,065 of 21,065 have the same status**, no `CRASH`. Two tests that `FAIL` on both drew a different picture | **Yes**, for the status, at the older commit |
| `window`, `self`, `location` and `top` are defined on a window's global | 2, 3 ([#625](https://github.com/preck-dev/project-sisu/issues/625), [#626](https://github.com/preck-dev/project-sisu/issues/626)) | `python3 tests/boa/window-proxy/run.py target/debug/servoshell` on the Boa build, in the run above and again in the run of section 3: every page ends with no `FAIL` | **Yes** |

## 2. What is not met, and what the figures do not cover

1. **Boa's build does not "crash on none".** These 8 end as `CRASH` on both builds, each 12 s after its time limit (the limit is 60 s for the first six and 10 s for the last two). The logs of the run have no panic. Why the pages do not answer was not looked into.

   | Test | Listed as a crash in |
   | --- | --- |
   | `/dom/nodes/NodeList-static-length-getter-tampered-1.html`, `-2`, `-3`, `-indexOf-1`, `-indexOf-2`, `-indexOf-3` | `tests/boa/wpt/failures.txt` |
   | `/dom/nodes/crashtests/multiple-append-mutated-in-unload.https.html` | that list and `tests/wpt/meta` |
   | `/dom/xpath-evaluation-detached-nodes.html` | `tests/wpt/meta` |

2. **Worker variants do not run on Boa.** Workers are milestone 7's. With them counted, `console/` would be at 48.94 % and the timers at 59.52 %, below 90 %.
3. **Two items were not measured again on `afd87562`.** The kernels and the pause are those of `a209a292`, the reference tests those of `9651dfb3`. One of the two pictures that differed, `iframe-zoom`, differed because Boa had no `location` yet; `Location` was merged after that run, and the test was not run again.
4. **Real sites are not measured.** The pause with 1,000,000 nodes is six times the plan's limit of 50 ms (risk R3).
5. **What is known to be missing** is in [#1582](https://github.com/preck-dev/project-sisu/issues/1582) (among it `window[n]` and `frames[n]`) and in later milestones: structured cloning (`6d`), module scripts (`6c`), workers (7).

## 3. The web platform tests on both builds

Both builds of `dev` at `afd87562` (debug builds, `--processes 4`), one after the other in one job on one machine. Both ran the same 1,351 tests. The subtests are compared by name.

**Without worker variants** (1,291 tests):

| Directory | Tests | Passed on SpiderMonkey | Of those on Boa | Share |
| --- | ---: | ---: | ---: | ---: |
| `console/` | 12 | 47 | 46 | 97.87 % |
| `dom/` | 860 | 64,335 | 64,247 | 99.86 % |
| `html/dom/` | 401 | 66,103 | 66,086 | 99.97 % |
| `html/webappapis/timers/` | 18 | 27 | 25 | 92.59 % |

**Worker variants** (60 tests): SpiderMonkey's build passes 47, 737, 786 and 15 subtests in the same four directories, Boa's none of them, and none ends as `CRASH`.

**The 108 subtests without worker variants that only SpiderMonkey's build passes**, in 65 tests, by how the test ends on Boa:

| What Boa's build says | Tests | Subtests | Where it belongs |
| --- | ---: | ---: | --- |
| Writing a structured clone is not written (`6d`) | 41 | 54 | Milestone 6d |
| The test runs to its end and single subtests fail | 14 | 31 | Not sorted again here; [#634's comments](https://github.com/preck-dev/project-sisu/issues/634) sort an earlier run |
| `TIMEOUT` | 6 | 11 | Not looked into here |
| "cannot convert 'null' or 'undefined' to object" (`self-origin.sub.html`) | 1 | 9 | `frames[n]`, [#1582](https://github.com/preck-dev/project-sisu/issues/1582) |
| Creating a module script is not written (`6c`) | 3 | 3 | Milestone 6c |

## 4. The stub count

`python3 docs/design/boa-swap/measure/stub_count.py --scripting` at `afd87562`: **12** stubs in `components/script`, `script_webcrypto`, `script_webgpu` and `preck/js/src`.

| Marker | Milestone's work | Start of milestone 5 | Now |
| --- | --- | ---: | ---: |
| `5` | scripts run | 10 | 0 |
| `6a` | typed arrays and buffers | 1 | 1 |
| `6c` | modules | 6 | 7 |
| `6d` | structured cloning | 2 | 2 |
| `6e` | `WindowProxy` across origins | 2 | 0 |
| `7` | workers and stopping script | 3 | 2 |
| **Total** | | **24** | **12** |

The generator's output and `script_bindings` have **10** places, all `6e` (24 at [milestone 4's check](milestone-4-check.md), section 3): 1 note of glue not yet written and 9 library markers. The output for this count was made with an empty list of CSS properties (`{}` in place of `css-properties.json`, which a build makes).

The pull request of this page changes no code of the browser: the count is the same before and after it, and no line of Servo's files changes.

## 5. Wall observation 3

The [plan](../boa-swap.md), section 8: at milestone 5 the Boa build passes under 70 % of the baseline in `dom/` and the failures have no few common causes. It passes **99.86 %** (98.73 % with worker variants counted). **The wall is not reached.** The count of stubs has fallen from 24 to 12.

The baseline here is SpiderMonkey's build of the same commit (section 4, point 5 of [milestone 5](milestone-5.md)), not the recorded one of `e61b8e4`.

## 6. Windows

Issue 12 ([#633](https://github.com/preck-dev/project-sisu/issues/633)) is the part "servoshell on Boa" of `build-windows.yml`. **It covers:** `.\mach build --media-stack dummy --features boa`, and the build-check page, the page of classic scripts and the page with slots, each in one process and with `--multiprocess --sandbox`. The first two are compared with the page that shows the expected text without a script; the page with slots only has to render. It passed on [`dev` at `fb86c8d5`](https://github.com/preck-dev/project-sisu/actions/runs/51808046953), a later commit than the one above.

**It does not cover:** web platform tests, the reference tests, the pages of two origins, closing a tab with an endless script, the tests of the engine and of the glue on Boa, the ban on new machine code, and the kernels. Every other figure on this page is Linux's.

## 7. How to repeat it

From the root of a checkout on Linux, with the tools of [building.md](../../building.md):

```sh
T="console html/webappapis/timers dom html/dom"
./mach build --locked --features spidermonkey
./mach test-wpt --processes 4 --log-raw sm.log $T
./mach build --locked --features boa
./mach test-wpt --processes 4 --log-raw boa.log $T
python3 tests/boa/window-proxy/run.py target/debug/servoshell
python3 docs/design/boa-swap/measure/wpt_both_builds.py --sm sm.log --boa boa.log
python3 docs/design/boa-swap/measure/stub_count.py --scripting
```

`./mach test-wpt` ends with an error on both builds: it compares with `tests/wpt/meta`. `wpt_both_builds.py` fails if the two builds did not run the same tests. The job, both builds and both test runs, took 35 minutes on a build machine of the team (8 build jobs); the tests of SpiderMonkey's build took 8 of them.

The other items: [`milestone-5-kernels.md`](milestone-5-kernels.md), section 5; [`reftests-on-boa.md`](reftests-on-boa.md), "How it was run".
