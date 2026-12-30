<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What the sites that are much later on Boa have in common

- **Status:** measured; nothing in the browser changes.
- **Date:** 28 December 2026
- **Measured again on 30 December,** with a newer Boa, and with a fault of these figures at 78 and 26: [late-sites-again.md](late-sites-again.md).
- **Issue:** [#2237](https://github.com/preck-dev/project-sisu/issues/2237). The 17 target sites that were over 3 seconds later on Boa than on SpiderMonkey on a quiet machine ([gate.md, section 2.1](gate.md#21-line-3-the-differences-on-the-target-sites)).

**In short.**

- **It is mostly one cause: running scripts.** Until they can be used, the 17 sites need 220 s on Boa and 106 s on SpiderMonkey, all added up. Of the 114 s between them, 67 are the running of scripts and 15 the engine's built-in functions. Collections are 11, reading scripts 10.
- **It is not waiting.** The time in which the page's thread does not compute is nearly the same, 73 and 70 s. The browser's own work (DOM, style, layout) is 9 s more on Boa, most of it at two sites, 28 and 95.
- **About half of the distance is there against SpiderMonkey without its compilers too:** it needs 165 s.
- **The three largest causes to be mended in the interpreter:** reading scripts ([#2249](https://github.com/preck-dev/project-sisu/issues/2249)), calls and returns ([#2245](https://github.com/preck-dev/project-sisu/issues/2245)) and collections ([#2250](https://github.com/preck-dev/project-sisu/issues/2250)). The largest part of all, the loop and the plain opcodes with 49 s, belongs to [#2215](https://github.com/preck-dev/project-sisu/issues/2215).

## 1. By site

Seconds until the page can be used, Boa / SpiderMonkey, means of three visits each. The parts are those of the page's script thread and add up to "usable", but for up to 0.3 s: SpiderMonkey's making of machine code and what no cause fits are left out here. "Built-ins" are regular expressions, texts, JSON, sorting and all others.

| Position | Usable | Reading | Running | Built-ins | Collections | DOM | Style, layout | Waiting |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 14 | 24.8 / 4.6 | 1.3 / 0.7 | 17.0 / 0.7 | 1.3 / 0.1 | 2.0 / 0.1 | 0.6 / 0.2 | 0.2 / 0.1 | 2.2 / 2.5 |
| 28 | 22.4 / 10.5 | 1.4 / 0.5 | 5.6 / 1.0 | 2.7 / 0.1 | 1.2 / 0.1 | 4.6 / 2.4 | 1.8 / 1.8 | 5.0 / 4.3 |
| 95 | 19.3 / 11.8 | 0.5 / 0.3 | 2.8 / 0.5 | 0.6 / 0.0 | 0.4 / 0.1 | 0.9 / 0.7 | 5.5 / 2.9 | 8.6 / 7.3 |
| 100 | 18.3 / 5.7 | 1.1 / 0.6 | 8.7 / 1.1 | 2.4 / 0.1 | 1.8 / 0.2 | 0.6 / 0.3 | 0.7 / 0.6 | 3.1 / 2.7 |
| 36 | 11.7 / 4.6 | 0.8 / 0.4 | 6.2 / 0.7 | 1.2 / 0.1 | 0.7 / 0.1 | 0.2 / 0.2 | 0.3 / 0.3 | 2.2 / 2.7 |
| 78 | 14.6 / 6.9 | 3.5 / 0.2 | 2.4 / 0.1 | 0.9 / 0.0 | 1.7 / 0.0 | 0.8 / 0.1 | 0.1 / 0.0 | 5.2 / 6.5 |
| 63 | 9.5 / 3.9 | 0.9 / 0.3 | 2.2 / 0.2 | 1.0 / 0.0 | 0.5 / 0.0 | 0.3 / 0.2 | 1.0 / 0.5 | 3.6 / 2.5 |
| 22 | 2.9 / 2.4 | 0.4 / 0.3 | 0.7 / 0.3 | 0.1 / 0.0 | 0.1 / 0.0 | 0.1 / 0.1 | 0.2 / 0.2 | 1.4 / 1.5 |
| 26 | 11.1 / 2.2 | 0.8 / 0.3 | 6.7 / 0.3 | 0.6 / 0.0 | 0.6 / 0.0 | 0.2 / 0.1 | 0.1 / 0.0 | 2.1 / 1.4 |
| 40 | 14.8 / 8.4 | 1.2 / 0.6 | 2.3 / 0.4 | 0.5 / 0.0 | 0.6 / 0.1 | 0.6 / 0.3 | 1.3 / 0.7 | 8.3 / 6.2 |
| 80 | 12.2 / 6.3 | 0.6 / 0.4 | 4.9 / 0.4 | 0.7 / 0.0 | 0.2 / 0.1 | 0.3 / 0.2 | 0.3 / 0.2 | 5.2 / 5.0 |
| 77 | 9.9 / 3.5 | 0.4 / 0.2 | 3.8 / 0.4 | 0.7 / 0.0 | 0.3 / 0.1 | 0.2 / 0.1 | 0.1 / 0.1 | 4.4 / 2.5 |
| 99 | 10.4 / 7.2 | 1.5 / 0.9 | 2.6 / 0.6 | 0.8 / 0.1 | 0.8 / 0.1 | 0.6 / 0.6 | 1.5 / 1.6 | 2.6 / 3.1 |
| 84 | 8.2 / 4.5 | 0.7 / 0.5 | 3.3 / 0.4 | 0.6 / 0.1 | 0.3 / 0.1 | 0.4 / 0.3 | 0.8 / 1.0 | 2.0 / 2.0 |
| 89 | 7.9 / 4.3 | 0.7 / 0.4 | 1.8 / 0.4 | 0.6 / 0.1 | 0.7 / 0.1 | 0.5 / 0.3 | 0.1 / 0.1 | 3.4 / 2.9 |
| 94 | 11.9 / 11.8 | 1.4 / 0.3 | 0.6 / 0.2 | 0.1 / 0.0 | 0.1 / 0.0 | 0.1 / 0.1 | 0.1 / 0.1 | 9.5 / 11.1 |
| 56 | 10.0 / 7.1 | 0.7 / 0.5 | 3.5 / 0.5 | 0.8 / 0.1 | 0.5 / 0.1 | 0.3 / 0.2 | 0.4 / 0.4 | 3.9 / 5.3 |
| **All** | **219.8 / 105.6** | **17.8 / 7.5** | **74.9 / 8.1** | **15.7 / 0.8** | **12.7 / 1.4** | **11.2 / 6.3** | **14.4 / 10.8** | **72.7 / 69.6** |

- **Regular expressions are 3.1 s of the built-ins, texts 1.6, JSON 0.7 and sorting less than 0.1.** SpiderMonkey writes many of its other built-ins as scripts or machine code, so they count as "running" there.
- **22 and 94 were not over 3 s later in these visits,** and three visits are few: at 14 Boa needed 17.4, 28.4 and 28.6 s, at 95 10.7, 13.2 and 33.9, at 40 10.6, 11.5 and 22.2. Position 14 alone is 20 of the 114 s; without it running scripts still leads by far, and reading comes just before collections (9.7 and 9.4 s).
- **At 95 the difference is a single visit.** Its middle visit is 13.2 s on Boa and 13.1 on SpiderMonkey.
- **28 has a timer that never rests** ([#2247](https://github.com/preck-dev/project-sisu/issues/2247)), on both engines. Until the page can be used, all that timers run there is 0.7 of the 17 s in which the thread computes. So it explains little of this table.

## 2. By cause

Boa's seconds over all 17 sites, taken apart further. A sample counts for the innermost opcode or built-in, so a script that is called does not count for its caller.

| What | Seconds | Most at |
| --- | ---: | --- |
| **The loop of the machine and the plain opcodes** | **49.3** | 14: 12.0, 100: 5.7, 26: 4.3, 36: 4.3 |
| **Reading scripts** | **17.8** | 78: 3.5, 99: 1.5, 94: 1.4, 28: 1.4 |
| of it the parser | 9.3 | |
| of it compiling and the rest | 5.1 | |
| of it the quick check of a whole script, and the scopes | 3.4 | |
| Style and layout | 14.4 | 95: 5.5, 28: 1.8 |
| **Calls and returns** | **13.1** | 14: 3.2, 26: 1.5, 100: 1.5 |
| **Collections** | **12.7** | 14: 2.0, 100: 1.8, 78: 1.7 |
| of it full ones | 7.1 | 14: 1.4, 78: 1.4 |
| of it young ones | 5.6 | 100: 1.2, 28: 1.0 |
| **Properties that no cache answers** | **12.6** | |
| of it properties added to an object | 5.1 | 14: 0.9, 100: 0.8 |
| of it reads by name | 4.4 | 28: 1.3, 100: 0.5 |
| of it other writes, and reads by a computed key | 3.1 | |
| DOM and bindings | 11.0 | 28: 4.5 |
| Other built-ins themselves | 8.9 | 28: 1.9, 100: 1.5 |
| Regular expressions | 3.1 | 100: 0.5, 14: 0.5 |
| Texts, JSON, sorting | 2.3 | 28: 0.5 |
| `instanceof` | 1.2 | 28: 1.0 |

## 3. What can be mended, and what it should bring

| Order | Cause | Issue | Expected gain over the 17 sites |
| --- | --- | --- | --- |
| 1 | **Reading scripts,** 17.8 s against 7.5 | [#2249](https://github.com/preck-dev/project-sisu/issues/2249) | **1 to 2 s** from the first step (an estimate): modules, `eval` and `Function` were parsed whole, which is 2.5 s for sure. 10 s if Boa read as fast as SpiderMonkey. **The first step is in the browser since the pin to `bab3e1ad`:** 0.9 s less at 94, 0.6 s at 28, nothing at 78 ([boa-speed.md](../boa-speed.md), "Modules, `eval` and `Function` wait too"). **The second step is built in the fork, not yet in the pin:** at 78 the reading falls from 3.2 to 1.8 s in a replay ([same-text.md](same-text.md)) |
| 2 | **Calls and returns,** 13.1 s | [#2245](https://github.com/preck-dev/project-sisu/issues/2245) | **About 8 s at most** (calculated): V8 without compilers spends 33 to 41 % of Boa's time on calls at 14, 26 and 57 |
| 3 | **Collections,** 12.7 s against 1.4 | [#2250](https://github.com/preck-dev/project-sisu/issues/2250) | **About 3 s** (an estimate) from fewer full collections: their time was halved at three of six sites in a trial (below). Built since, with figures for the young ones too: [collector-waits.md](collector-waits.md) |

- **All three together are 12 to 13 of the 114 s,** if calls reach their limit. So they do not bring these sites level; the first cause of section 2 does not get smaller by them.
- **Properties that no cache answers cost as much as collections.** They have no issue of their own: caches for added properties ([#2132](https://github.com/preck-dev/project-sisu/issues/2132)) and for members further up the prototypes ([#2130](https://github.com/preck-dev/project-sisu/issues/2130)) were built and gained nothing that could be shown at 26, 57, 64 and 89 ([boa-speed.md](../boa-speed.md)). Measured since at 14 and 100 (issue 2298): the cache for added properties takes 3.6% off the instructions at 100 and goes into the fork; the other one gains 3% nowhere ([boa-speed.md](../boa-speed.md), section 5).
- **For [#2215](https://github.com/preck-dev/project-sisu/issues/2215):** the loop and the plain opcodes, 49.3 s. SpiderMonkey runs the scripts of all 17 sites in 8 s with its compilers and in 60 without them. These visits do not show how much of that its compilers bring and how much its generated interpreter, which `js_disable_jit` switches off as well.

### Fewer full collections, tried

A build of the same fork in which the three limits that start a full collection can be raised: 16 MiB as the lowest threshold, 64 MiB of garbage, 128 MiB reported outside the heap. Replays of recorded visits without a network, the limits as they are and four times as high, five runs in turns, medians (memory: four or five runs):

| Position | Full collections | Their seconds | Longest, ms | Billion instructions | Script, s | Peak memory, MiB |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 14 | 12 to 6 | 1.69 to 0.97 | 241 to 290 | 263.1 to 259.2 | 24.3 to 23.9 | 992 to 1,078 |
| 78 | 14 to 6 | 1.48 to 0.76 | 298 to 369 | 54.4 to 51.8 | 9.3 to 8.8 | 1,625 to 1,665 |
| 26 | 14 to 6 | 0.56 to 0.26 | 63 to 65 | 156.8 to 151.9 | 13.9 to 12.9 | 634 to 628 |
| 22 | 5 to 3 | 0.27 to 0.23 | 125 to 114 | 41.6 to 41.6 | 6.8 to 6.6 | 654 to 653 |
| 77 | 4 to 2 | 0.12 to 0.10 | 64 to 63 | 48.0 to 47.8 | 5.8 to 5.9 | 562 to 556 |
| 36 | 4 to 3 | 0.09 to 0.15 | 51 to 68 | 39.9 to 37.1 | 4.7 to 4.7 | 577 to 566 |

- **Take the instructions at 36 for chance.** The runs above always began with the limits as they are. Three more pairs that began with the raised ones gave 38.9 billion with the raised limits and 38.4 without.
- **The longest pause gets longer** at 14 and 78. That works against [#2013](https://github.com/preck-dev/project-sisu/issues/2013), so the two belong together.

## 4. How it was measured

- **Builds:** servoshell, release, Linux x86-64. Boa: `dev` at `0190f6b0e7` with the fork at `2e919639`, which `dev` pinned about five hours later (`07a0773e46`; the commit itself pinned `554f5a71`). SpiderMonkey: `dev` at `498513202f`. SpiderMonkey without its compilers is the same program with `js_disable_jit`, two visits for each site. Long collections in slices ([#2013](https://github.com/preck-dev/project-sisu/issues/2013)) are not in the pin.
- **Visits:** live, one at a time, the engines in turns. "Usable" is that of [`visit.py`](../../measurements/boa-sites/visit.py). The machine was shared (load 3 to 8), so the times are not those of the quiet run.
- **Causes:** every script thread was sampled ([`until_usable.py`](../../measurements/boa-speed/pages/until_usable.py)). [`causes.py`](../../measurements/boa-speed/pages/causes.py) gives each sample to the innermost frame that says whose work it is. The page's thread is the script thread that ran the most.
- **Limits of the method:** machine code cannot be unwound, so on SpiderMonkey what lies below it may be counted as running. Of Boa's 17.8 s of reading, 3.2 have a stack that is cut off, so it is open whether they belong to a module or a script.
- **Figures:** [`until-usable-20261228.tsv`](../../measurements/boa-speed/until-usable-20261228.tsv), every visit by cause; [`collector-limits.tsv`](../../measurements/boa-speed/collector-limits.tsv), every replay of section 3 but the three pairs at 36.

**Not done:** Windows; a quiet machine; the pin with collections in slices; what the young collections spend their time on; the two first steps of section 3 tried out.
