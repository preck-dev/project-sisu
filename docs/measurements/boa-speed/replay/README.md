<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A visit repeated without a network

The tools and figures of [boa-speed-against-v8.md](../../../design/boa-speed-against-v8.md) (issue [#2161](https://github.com/preck-dev/project-sisu/issues/2161)). Linux, x86-64, root for the kernel's perf events, nothing to install.

**A recording holds other people's scripts, and so does the output of some tools. Keep both outside the repository.** Sites are named by their position in [the list](../../compatibility-target-sites.csv).

| File | What it does |
| --- | --- |
| `replay_proxy.py` | Records the answers of a visit, and gives them again without a network |
| `counted_visit.py` | One visit through it: instructions, cycles, indirect jumps and time of each thread; with `PROFILE=time` samples too |
| `whole_visits.py` | Cycles and instructions of the script threads over whole visits, pairs of programs in turns (issue 2681). A count that stops some seconds after the load is no measure where a page stays busy longer, as at position 89 |
| `v8_sampler.py` | The samples for Chromium. Those for servoshell are taken by [`../pages/sampler.py`](../pages/sampler.py) |
| `by_kind.py` | The samples by kind of work, for both engines |
| `by_opcode.py` | What each opcode of Boa costs with everything it calls |
| `count-opcodes.patch` | For the fork at `b66d35d5`, only to measure: counts opcodes and the calls of each function and prints them (`OPCOUNT`, `CALLED`, `CALL`). Its `plain_run` runs one script file |
| `v8_calls.py` | How often each function runs in V8 on a replayed visit |
| `same_work.py` | Whether both engines called the same functions equally often |
| `small_functions.py`, `forms.py` | How many calls are of functions of one operator; how many make an array that never leaves them |
| `loops.py` | The small loops of section 4 |

| Figures | |
| --- | --- |
| `replays.tsv` | Every counted run. `series` are runs made in turns. `base` and `all` are the fork at `b66d35d5` without and with all topics (its branch `probe/all-2161`, for measuring only); `before-arrays`, `small-arrays` and `small-arrays-and-storage` are the builds of issue 2133, `before-texts` and `texts-and-outer` those of issue 2099, `before-constant-texts` and `constant-texts` those of issue 2167, `before-pin-554f5a71` and `pin-554f5a71` the two sides of the pin from `b66d35d5` (series 9; its runs of position 57 with the clock set back), `before-pin-2e919639` and `pin-2e919639` those of the pin from `554f5a71` (series 10; 57 with the clock set back as well; `-window` marks position 14 with `--multiprocess` and the preferences `dom_intersection_observer_enabled`, `dom_web_animations_enabled` and `dom_fontface_enabled`), `before-pin-263aa912` and `pin-263aa912` those of the pin from `2e919639` (series 11, again with the clock set back at 57), `before-pin-b5e514ce` and `pin-b5e514ce` those of the pin from `263aa912` (series 12, the clock set back at 57, position 14 in one process with the three preferences of `-window`; `-again` marks the second run of the build before the pin in each round). The page of position 26 works by the clock, so its runs are of two kinds, and series 9 has a third; `before-late-modules` and `late-modules` are the fork at `b5e514ce` without and with the change of issue 2249 (series 13, all with `--multiprocess` and those three preferences; position 28 never comes to rest, so its runs end at the limit of 120 s and their instructions say nothing), `before-pin-bab3e1ad` and `pin-bab3e1ad` those of the pin from `b5e514ce` (series 14, the clock set back at 57, position 14 in one process with the three preferences of `-window`, 28 and 94 with `--multiprocess` and those preferences; `-again` as in series 12), `before-pin-52c01cd1` and `pin-52c01cd1` those of the pin from `bab3e1ad` (series 15, settings and `-again` as in series 14, positions 78 and 100 with `--multiprocess` and those preferences; position 57 from a new recording of 29 December, replayed with `REPLAY_NAME='/(?:rch|rcv)/([^/]+)/'` and the clock left alone, so its figures do not compare with those of earlier series), `before-pin-7d0bee8d` and `pin-7d0bee8d` those of the pin from `52c01cd1` (series 16, settings, recordings and `-again` as in series 15) |
| `by-kind.tsv` | The table of section 3, each profile by itself |
| `opcodes.tsv` | How often each opcode of Boa ran, one run for each position |
| `loops.tsv` | The small loops: for one round, `nothing` taken off, median of five runs. `arrays` is the build with all topics |

## Again

```sh
cd docs/measurements/boa-speed/replay
export REPLAY_NAME='...'   # only if the page gives a frame a random name: see replay_proxy.py
python3 counted_visit.py record RECORDING https://SITE/ first.json .../servoshell
python3 counted_visit.py replay RECORDING https://SITE/ boa-1.json .../servoshell
python3 counted_visit.py replay RECORDING https://SITE/ sm-1.json .../servoshell-with-spidermonkey --pref=js_disable_jit=true
python3 counted_visit.py replay RECORDING https://SITE/ v8-1.json /usr/bin/chromium --js-flags=--jitless
PROFILE=time python3 counted_visit.py replay RECORDING https://SITE/ p.json /usr/bin/chromium \
    "--js-flags=--jitless --perf-basic-prof --perf-basic-prof-path=MAPS"
python3 by_kind.py v8 p.json CHROMIUM_SYMBOLS MAPS
python3 loops.py loops.tsv .../counting-plain_run base=.../plain_run v8=/usr/local/bin/node,--jitless,--no-warnings
```

- **A recording can expire.** The human check at position 57 stops early (Turnstile error 200100) when the clock is more than about 12 hours past the recording. Set the browser's clock back then, the same for every program that is compared: `LD_PRELOAD=.../libfaketimeMT.so.1 FAKETIME=-SECONDS FAKETIME_DONT_FAKE_MONOTONIC=1`, in a script that starts servoshell and has `servoshell` in its name (`counted_visit.py` takes any other program for Chromium).
- **After the first replay look at `missing.txt` in the recording:** what the page asked for and was not recorded. A page that stops early looks fast, so compare the time and the pages it asked for (`served.txt`) with the visit that was recorded.
- `CHROMIUM_SYMBOLS` is `nm -n --defined-only FILE | c++filt` of the debugging symbols that Debian has for exactly that Chromium (`chromium-dbgsym`; unpack it, do not install it).
- `by_kind.py` follows the machine code of the interpreter's loop from each opcode. To go by the nearest start of an opcode is wrong: the compiler puts the rarer half of an opcode far away, and `SetAccumulator` then seemed to take 5.8 % of the time, where it takes 0.6 %.
- `plain_run` is an example of `boa_engine` and is built with the features of the browser (`annex-b,float16,intl_bundled,xsum`, not `trace`), `lto=fat` and one codegen unit.
