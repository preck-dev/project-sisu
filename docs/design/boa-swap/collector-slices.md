<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: a full collection in slices

- **Issue:** [#2013](https://github.com/preck-dev/project-sisu/issues/2013). The goal: the longest pause on 14 sites is at most 50 ms, and scripts take no more than 2% longer.
- **State, 28 December 2026:** built as four trials in our fork of Boa and measured. The fourth trial, `paced`, keeps the rules for the length and the scripts, is merged into the fork ([pull request 195](https://github.com/Preckster/boa/pull/195)) and is in the browser since the pin to `263aa912` ([In the browser](#in-the-browser)). The rule for the memory failed at one site on Windows. That site ran again alone, and for that run the rule was changed from the median to the mean, after two of the three parts of the first run had been seen. It passes by both. From the third trial a higher limit, without slices, is merged into the fork ([pull request 191](https://github.com/Preckster/boa/pull/191)) and in the browser since the pin to `554f5a71`.

**In short.**

- **It works, and the pauses get shorter.** With marking in slices, the middle one of the 12 sites that collected at all goes from 43 to 27 ms, and the middle one of five heavy sites from 406 to 150 ms.
- **`paced`, the fourth trial, is the one to take.** It slices only full collections that are expected to take 100 ms, at both limits, with slices that grow when the room gets short. The middle one of the five heavy sites goes from 363 to 112 ms on Linux and from 460 to 147 ms on Windows. The points below are about the first three.
- **It costs too much where a script keeps a long queue.** That script takes about 14% longer or more in every version. The rule for the trial was 2% for this script and for `tree`, the two that slices made dearest. The mean of all 14 scripts stays within 2%.
- **It does not reach the goal either.** Four of the 14 sites stay above 50 ms with marking in slices. Dropping in slices was tried on test heaps only, not on sites.
- **Slices only where a full collection takes 100 ms or more do not help enough** (the second trial). The middle one of the five heavy sites gets no shorter longest stop, on Linux or on Windows, and three of the 14 scripts are more than 2% slower on Linux. For most of these the loss is probably not the work of the slices.
- **Most long stops on the heavy sites never ask for slices.** On Windows about 73% of them come from another limit, 64 MiB of memory reported outside the heap, which always collects in one stop.
- **A limit of 128 MiB makes fewer long stops, not shorter ones** (the third trial). The full collections of the heavy sites take 31% less time on Linux and 21% less on Windows, and no site needs much more memory. The goal for the longest stop is not reached, with slices at that limit either.
- **Most of the 4% that slices cost on `small arrays` was not work** (the fourth trial). 0.7% was, and is gone; the rest was where the compiler and the linker put the code.

## The idea

A full collection stops the page while it counts the handles to every object, marks what is alive, and drops and frees the rest. Counting and marking are about 75% of that time, sweeping 17 to 20%. So sweeping in slices alone is not enough.

**Marking in slices, without a write barrier.** The slices only guess what is alive. The last step proves it, in one stop: it is a young collection ([#1942](https://github.com/preck-dev/project-sisu/issues/1942)) over what the slices did not reach and what is new. It trusts the reference counts alone:

- Take any set of objects and count the handles found inside it. An object with more handles than were found is held from outside, so it is a root.
- That is true for every set, if everything outside it counts as alive, and if each weak entry whose key is in the set is in the set too.
- So a wrong guess costs time and never frees something alive.

A marking that is believed would need a barrier at every write, in the engine and in the browser, and one forgotten place would free live memory.

**Dropping in slices.** The last step decides what is dead and runs the finalizers. The dead go to a list of their own. Slices then drop the values, and free the memory only after the last value is dropped. A page that goes quiet must still finish that list, so the event loop has to do slices too. That part of the browser is written and was never compiled.

## What was measured

### Sites

[Run 52067788548](https://github.com/preck-dev/project-sisu/actions/runs/52067788548), Linux, content processes, two visits with each build. The longest stop of any kind, median of the two visits, ms. All builds but the first also have a change that stops counting large texts once they are freed.

| | `dev` | Large texts | And marking in slices |
| --- | ---: | ---: | ---: |
| The 14 sites, the middle one | 37 | 35 | 24 |
| The same without positions 7 and 42 | 38 | 43 | 27 |
| Of them above 50 ms | 13, 17, 41, 43, 50 | 13, 17, 41, 43, 50 | 17 (53), 41 (96), 43 (136), 50 (62) |
| Position 12 (heavy) | 511 | 406 | 201 |
| Position 36 (heavy) | 203 | 299 | 111 |
| Position 40 (heavy) | 298 | 295 | 103 |
| Position 44 (heavy) | 470 | 480 | 150 |
| Position 100 (heavy) | 460 | 420 | 297 |
| All collections, 19 sites, s | 48.6 | 47.5 | 49.3 |

Positions 7 and 42 had no collection in any visit and count as 0 ms in the first row.

Two visits to live sites are few. Differences of a few ms between the builds say nothing. With slices, the two visits lie far apart at position 43 (193 and 78 ms) and at position 50 (20 and 105 ms), so it is not certain that 50 stays above 50 ms.

### Scripts

[Run 52096156809](https://github.com/preck-dev/project-sisu/actions/runs/52096156809), Linux: 14 scripts that allocate much, 11 rounds, processor time against full collections in one stop.

| Build | Mean of 14 | `queue` | `tree` |
| --- | ---: | ---: | ---: |
| Marking in slices, a cycle starts a quarter below the threshold | -1.4% | +15.3% | +15.7% |
| Marking in slices, a cycle starts at the threshold | -0.2% | **+13.9%** | +2.4% |
| Marking and dropping in slices, at the threshold | -0.6% | **+18.4%** | +4.6% |
| The same program again (the noise) | +0.2% | +1.4% | +0.2% |

`queue` keeps the last 100,000 objects of two million, so each lives for a while and then dies. `tree` keeps 200,000 objects and replaces their children.

**Starting later mends `tree`, nearly, and not `queue`.** Two other rules for when young collections pause during a cycle did not help either: `queue` was 20 to 25% dearer with them (an earlier run on another machine).

### Why `queue` is dearer

The second part of the same run prints each stop. The expected cause was wrong: with the later start there are not more cycles than full collections, but 12 against 13. `queue`, medians of 7 rounds:

| | One stop | Marking in slices, at the threshold |
| --- | ---: | ---: |
| Processor time | 1.50 s | 1.76 s |
| Full collections, or cycles | 13 | 12 |
| Their time, slices included | 523 ms | 662 ms |
| The longest stop | 48 ms | 76 ms |

- **A cycle costs more than a full collection:** about 55 ms against 40. Our reading, not measured apart: much of what is old is dead here, and the last step still has to go through all of that.
- **The rest, about 0.1 s, is outside the collector's stops.** Its cause is not known.
- **Part of it is the allocator of glibc.** It joins small freed blocks later, all at once. With its fast bins off (`glibc.malloc.mxfast=0`, 5 rounds, all builds alike), `queue` is 7.4% dearer with marking in slices and 10.8% with dropping too. That is still far above 2%. Windows has another allocator; the scripts were not measured there.

### What dropping in slices would add

Test heaps from the same part, with glibc's fast bins off. The longest stop of any kind, ms:

| Heap | One stop | Marking in slices | And dropping |
| --- | ---: | ---: | ---: |
| `mixed` | 255 | 146 | 46 |
| `in order` | 211 | 90 | 42 |
| `old garbage` | 85 | 73 | 51 |
| `tree` | 97 | 94 | 57 |
| `queue` | 43 | 41 | 28 |

Both slice builds start a cycle at the threshold. With the fast bins on, single stops of up to 88 ms remain with dropping in slices.

## Slices only where a full collection takes long

A second trial, 27 December 2026, on top of a newer pin (b66d35d5). A full collection that is due is marked in slices only if a stop of 100 ms or more is expected; otherwise all is as today. Two ways to expect it:

- **`rule`:** the last full collection of the heap took 100 ms or more.
- **`forecast`:** the time of the last one, times the growth of the heap since, is 100 ms or more.

### Scripts, second trial

[Run 52136327034](https://github.com/preck-dev/project-sisu/actions/runs/52136327034), Linux, part 1: 21 rounds in turns, processor time against full collections in one stop. The two last columns are instructions, counted once with Callgrind on another machine.

| Script | `rule` | `forecast` | The same program again | Instructions, `rule` | Instructions, `forecast` |
| --- | ---: | ---: | ---: | ---: | ---: |
| `garbage` | +1.9% | **+7.0%** | +0.2% | +0.3% | +0.3% |
| `held` | +1.8% | **+6.0%** | +0.5% | +1.1% | +1.1% |
| `tree` | **+3.4%** | +1.9% | -0.4% | +0.2% | +0.2% |
| `queue` | +1.3% | **+3.3%** | +0.1% | +2.4% | +2.6% |
| `strings` | **+3.1%** | +0.8% | +0.6% | +0.1% | +0.1% |
| `named properties` | **+3.6%** | +0.9% | -0.4% | +0.0% | +0.0% |
| The mean of all 14 | +0.8% | +0.9% | 0.0% | | |

- **Neither keeps the limit of 2% for each script.** Three scripts are above it with each, and not the same three.
- **For most of them the loss is not more work.** Apart from `queue`, the scripts above the limit run at most 1.1% more instructions. `named properties` runs the same number and has no full collection at all. The likely cause is where the compiler puts the code; that was not shown directly.
- **The count is not of the same course.** Under Callgrind everything is much slower, so full collections reach 100 ms sooner, and slices can run where the timed run had none. For `queue` the count therefore says little about the +1.3% and +3.3%.

### Sites, second trial

The five heavy sites, content processes, six visits with each build in turns: Linux in part 3 of the same run, Windows in [run 52156117079](https://github.com/preck-dev/project-sisu/actions/runs/52156117079). The longest stop of any kind, median of the six visits, ms:

| | Linux: one stop | `rule` | `forecast` | Windows: one stop | `rule` | `forecast` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Position 12 | 469 | 478 | 408 | 312 | 454 | 546 |
| Position 36 | 215 | 238 | 251 | 224 | 205 | 217 |
| Position 40 | 254 | **166** | **119** | 218 | 106 | 98 |
| Position 44 | 435 | 471 | 472 | 1008 | 730 | 895 |
| Position 100 | 365 | 441 | 424 | 469 | 481 | 450 |
| The middle one | 365 | 441 | 408 | 312 | 454 | 450 |

- **Only position 40 on Linux gains clearly.** There every visit with `forecast` (97 to 183 ms) is below every visit with one stop (201 to 342 ms). At the other positions on Linux, and at all five on Windows, the visits of the three builds overlap.
- **Two gains on Windows are possible, not shown.** At position 40 the visits with one stop go from 71 to 375 ms, those with `rule` from 86 to 153. At position 44 they go from 850 to 1231 ms and from 608 to 928.
- **At position 36 no slice ran at all**, in any visit on either system. So its difference is the site and the machine, not slices. On Linux the time of all its collections differs more still (2.6, 4.3 and 4.7 s), so differences of this size at the other sites say nothing either.
- **Most long stops are not the first one.** The rule looks back, so the first long stop of a heap has to stay. But on Linux, with `rule`, there were 375 full collections of 100 ms or more in one stop, and only 76 of them came after a shorter one with no slice in between. 249 came after one that had taken 100 ms or more, and still no slice had run before them. In the other 50 a cycle had begun and was given up, often after one slice.

### Why the long stops pass the slices by

The builds for Windows also printed the collector's counts at the start of each full collection in one stop. They show which question of the collector led to it. With `rule`, 353 of these collections took 100 ms or more:

| Why it ran in one stop | Stops | Median, ms | Longest, ms |
| --- | ---: | ---: | ---: |
| More than 64 MiB reported outside the heap | 220 | 183 | 928 |
| The same, and a running cycle was given up | 38 | 270 | 964 |
| The heap jumped too far past the threshold for a cycle to start | 33 | 258 | 290 |
| The last full collection was short, or there was none | 30 | 131 | 374 |
| Neither limit was passed: something else asked for it | 22 | 125 | 305 |
| Too far past the threshold, a running cycle was given up | 9 | 331 | 571 |
| Not explained by the counts (a cycle was running) | 1 | 140 | 140 |

- **The limit of 64 MiB is the main cause** (`MOST_OUTSIDE`): 258 of the 353, about 73%. With one stop it is 256 of 392, with `forecast` 265 of 331. The limit bounds the error in the estimate of whose the memory outside is. It is asked apart from the threshold, also while a cycle is running, and collects in one stop without asking either rule.
- **It also makes the longest stops.** With `rule` it caused the longest stop in all 24 visits to positions 12, 36, 44 and 100. At position 36 it caused every long stop, which is why no slice ran there.
- **The limit was 256 MiB in the first trial.** Fork pull request 182, in the base of the second, lowered it to 64. That is a likely part of why the first trial shortened the stops of the heavy sites and the second did not. It was not measured apart, and the first trial also sliced the short full collections, not only the long ones.
- **So no rule at the threshold alone can mend these four sites,** however well it guesses the length.
- On Linux the counts were not printed in this trial. The third one has them.

### The rule depends on the speed of the machine

On the test heaps (part 2 of the run, medians of 9 rounds) `rule` made no slices at all, and `forecast` one cycle, on `mixed`. The longest stops stayed: `mixed` 212, 206 and 214 ms (one stop, `rule`, `forecast`), `tree` 89, 93 and 92 ms, `queue` 37, 37 and 40 ms.

On a slower machine with other work on it, one round each, three of the 14 scripts did cross 100 ms:

| Script | One stop: longest | `rule`: longest full, last step | `forecast`: longest full, last step |
| --- | ---: | ---: | ---: |
| `tree` | 164 ms | 187, 158 ms | 118, 157 ms |
| `queue` | 113 ms | 110, 92 ms | 101 ms, no cycle |
| `weak` | 103 ms | 194, 76 ms | 69, 109 ms |

- So the same script is sliced on one machine and not on another. A slow computer can pay the price of `queue` that the rule was meant to avoid.
- **On `tree` the last step is nearly as long as the full collection it replaces.** One round on a shared machine is little, but in the first trial the longest stop of `tree` hardly fell either: 97 and 94 ms.

## A higher limit for the memory outside the heap

A third trial, 28 December 2026, without slices first. One program held six rules for `MOST_OUTSIDE`, chosen by a variable, so the compiler placed the code alike for all:

- **`now`:** 64 MiB. **`flat`:** 128 MiB. **`heap`:** 64 MiB and what the last full collection left alive. **`gave`:** doubles, up to 256 MiB, when a full collection gave little back.
- **`cycle`:** at 64 MiB a cycle in slices starts in place of one stop, if a stop of 100 ms or more is expected. Above 128 MiB everything is collected in one stop. **`both`:** the same, and slices at the threshold too.

The goal was a longest stop of at most 50 ms, or half of today's, at the middle one of the five heavy sites. No site's largest process may grow by more than 10% or 100 MiB, whichever is less.

### Sites, third trial

Content processes, 12 visits to each site with each rule in turns, on Linux ([run 52195873011](https://github.com/preck-dev/project-sisu/actions/runs/52195873011)) and Windows ([run 52195898486](https://github.com/preck-dev/project-sisu/actions/runs/52195898486)), none failed. Medians; the full collections and their time (slices included) are summed over the five sites.

| Linux | Middle longest stop, ms | Full collections | Their time, s | Largest growth of the largest process |
| --- | ---: | ---: | ---: | ---: |
| `now` | 409 | 210.5 | 22.0 | |
| **`flat`** | 443 | 168.5 | 15.1 | +17 MiB |
| `heap` | 426 | 173.5 | 15.5 | +30 MiB |
| `gave` | 445 | 159.5 | 14.2 | **+201 MiB** |
| `cycle` | 334 | 193 | 20.9 | +4 MiB |
| `both` | 332 | 186.5 | 22.3 | **+66 MiB** |

| Windows | Middle longest stop, ms | Full collections | Their time, s | Largest growth of the largest process |
| --- | ---: | ---: | ---: | ---: |
| `now` | 420 | 144 | 18.2 | |
| **`flat`** | 478 | 119.5 | 14.3 | +13 MiB |
| `heap` | 468 | 131.5 | 14.0 | **+54 MiB** |
| `gave` | 443 | 120 | 13.9 | **+58 MiB** |
| `cycle` | 352 | 146 | 19.2 | +41 MiB |
| `both` | 246 | 142 | 17.5 | +14 MiB |

Bold growth is above the limit for that site. At position 36 on Windows the limit is 45 MiB.

- **No rule reaches the goal for the length.** The best, `both`, takes the middle one from 409 to 332 ms on Linux and from 420 to 246 on Windows, where 210 was the goal.
- **Slices help one site much.** At position 36 `cycle` takes the longest stop from 285 to 98 ms on Linux and from 241 to 113 on Windows.
- **`flat` makes fewer long stops, not shorter ones.** The time of the full collections falls by 31% on Linux and 21% on Windows. At position 36 there are 22 full collections in place of 37, and 13 in place of 21. The middle longest stop is not shorter in either table (443 for 409 ms, 478 for 420); the visits overlap widely.
- **The growth with `gave` on Linux may be chance.** The largest process at position 44 has two levels, about 970 and 1,400 MiB, with today's rule too.

### Why the longest stop stays

Full collections of 100 ms or more in one stop, 60 visits with each rule on each system:

| Why it ran | Linux, `now` | `flat` | Windows, `now` | `flat` |
| --- | ---: | ---: | ---: | ---: |
| Only the limit outside the heap was passed | 647 | 237 | 473 | 159 |
| The limit and the threshold | 88 | 1 | 76 | 3 |
| Only the threshold | 230 | 364 | 188 | 350 |
| Neither: something else asked for it | 79 | 37 | 14 | 11 |
| All | 1044 | 639 | 751 | 523 |

So the limit is the main cause on Linux too (70% with `now`; 73% on Windows). With a higher limit a part of these collections comes later, by the threshold, and is as long.

### Scripts, third trial

[Run 52206753360](https://github.com/preck-dev/project-sisu/actions/runs/52206753360), Linux, 15 rounds, the clean change without the variable against `preck-0.22` (a777a116):

| | Mean of 14 | Dearest script |
| --- | ---: | ---: |
| `flat` | -1.4% | `strings` +1.1% |
| `heap` | -1.3% | **`buffers 4 KiB` +2.4%** |
| The same program again | -0.4% | `weak`, -2.3% (the largest difference) |

- `queue` is 15% cheaper with `flat`. In the program with all six rules the choice of rule changed no script much, so do not count on that gain.
- The program with all six rules is 4.0 to 4.7% dearer on `small arrays`, whichever rule is chosen. So `cycle` and `both`, as built, are above the 2%.

### What `flat` costs

Garbage in small blocks that old objects keep is found later. A test loop made of it needs 145 MiB at its peak, not 89; with a large heap 289, not 233. That loop is why the limit was set to 64 MiB. The median of none of the five sites shows this growth. One visit of 12 to position 40 on Windows reached 703 MiB; the most with `now` was 517.

## Where the cost of the slices came from, and slices that keep up

A fourth trial, 28 December 2026, on `preck-0.22` 554f5a71 (with the limit of 128 MiB).

### Most of the 4% was not work

`small arrays` was 4.0 to 4.7% dearer in the program of the third trial, though no slice ran. Counted with the processor's own counters (Ryzen 7 5800X, user mode, 7 runs in turns), and each program linked six times, with its functions in the usual order and in five random ones:

| `small arrays` | Instructions | Cycles, the six orders |
| --- | ---: | ---: |
| `preck-0.22` | 0 | -4.3 to +0.6% |
| The program of the third trial on it | +0.70% | -6.2 to +0.3% |
| The same without the variable for the rule | +0.74% | -4.8 to -2.0% |
| The rare work in a function of its own | **-0.61%** | -5.8 to -3.3% |

All against `preck-0.22` in its usual order.

- **The real cost was 0.7%.** Of 51 million more instructions 39 are in `Allocator::manage_state`: 13 more for each of 3 million allocations. The rule for slices was asked at every allocation.
- **The rest is where the code lies.** The same program in another order of its functions is up to 4.3% faster, at the same instructions. In the usual order it misses the first cache for instructions about ten times as often.
- **The pair of the third trial, built again** (734588b1 and 25b00285): +0.70% instructions, +1.3% cycles as the mean of six orders, -0.7% in the usual order. The +4% was measured on another processor and was not repeated there.
- **So one link of each program cannot decide a rule of 2% here.** Compare instructions, and time only as a mean over several orders. That holds for the script tables above too.

**It can be taken away.** The allocator now asks two numbers, whether there may be something to do. All else is in a function that is not compiled into each place that allocates. The tracer no longer asks for each handle whether a slice runs. While no slice runs, 13 of the 14 scripts need no more instructions than before (0 to -1.1%), and `buffers 1 MiB` 0.5% more.

### Why the slices missed the goal

With `both`, the raw data of the third trial has 260 stops of 100 ms or more on Windows. The largest group, 63 with a median of 401 ms, are cycles that were given up and then done in one stop:

- **Too few slices fit.** From the threshold to the bound there were 16 MiB, one slice of 5 ms for each 256 KiB: 64 slices, about 320 ms. A heap of more than a million nodes needs more.
- **One large block jumps over the bound**, after one or two slices or before the first.

`paced` mends both. A slice takes 5 to 40 ms, longer the less room is left, and the cycle is given up only 64 MiB above the threshold (or at twice the threshold). `paced50` also slices full collections that are expected to take 50 ms.

### A fault of this trial, found by the memory

In the first runs of the fourth trial only the first cycle of a heap counted the handles. The next ones began with the tracer that marks, took every old node with a handle to it for reached, and never found old rings. Nothing alive was freed. At position 12 on Linux the largest heap grew to more than 200 MB, and one full stop then freed more than half of it. The third trial did not have this fault. It is mended (0f086b362f), and two tests fail without the mending. The figures of those runs are not used here.

### Sites, fourth trial

Content processes, 12 visits to each site with each rule in turns on Linux ([run 52251390074](https://github.com/preck-dev/project-sisu/actions/runs/52251390074)), 18 on Windows ([run 52251410322](https://github.com/preck-dev/project-sisu/actions/runs/52251410322)). One program holds all three rules. `flat` is `preck-0.22` as it is. The longest stop of any kind, medians, ms:

| | Linux: `flat` | `both` | `paced` | Windows: `flat` | `both` | `paced` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Position 12 | 420 | 289 | 240 | 460 | 358 | 263 |
| Position 36 | 293 | 94 | 96 | 279 | 131 | 127 |
| Position 40 | 157 | 88 | 76 | 252 | 123 | 105 |
| Position 44 | 452 | 309 | 112 | 879 | 912 | 297 |
| Position 100 | 363 | 276 | 214 | 547 | 559 | 147 |
| **The middle one** | 363 | 276 | **112** | 460 | 358 | **147** |
| Stops of 100 ms or more, all visits | 623 | 200 | 195 | 852 | 466 | 425 |
| Full collections with their slices, s | 14.5 | 19.9 | 20.8 | 12.8 | 20.2 | 20.7 |
| All collections, s | 32.4 | 39.1 | 38.3 | 29.6 | 35.7 | 37.3 |

The two rows of seconds are sums of the five medians. The goal was set before the run, from `now` in the third trial: 204 ms on Linux and 210 on Windows.

- **`paced` reaches the goal on both systems,** `both` on neither.
- **Memory:** on Linux no site's largest process grows by the median with `paced` (-22 to -9 MiB). On Windows four of the five sites change by -16 to +16 MiB. Position 44 grows by 382 MiB, and 100 were allowed, so **this run fails the memory rule there.**
- **Position 44 again, alone:** the site has two levels of memory, about 1,000 and 1,400 MiB, with every rule. In the run above `flat` was at the high one in 8 of 18 visits and `paced` in 12 (one-sided p = 0.16), and near a half one visit moves the median by 400 MiB. So the site ran alone on Windows, 40 visits with each rule in turns ([run 52276730188](https://github.com/preck-dev/project-sisu/actions/runs/52276730188)). **For it the rule was changed: the mean decides, no longer the median.** The limit stayed, and `paced` may not be high clearly more often. The change was made before that run, but after two of the three parts of the run above had been seen, with the growth in them. It decides nothing: the run passes by the median too. The mean is 1,373 MiB with `flat` and 1,346 with `paced` (27 ± 26 less), the median 1,397 and 1,394, and the high level came in 38 and 35 of 40 visits. So the growth in the first run was most likely chance. The largest script heap is the same at both levels, 180 to 188 MB; what the other 400 MiB are is not known.
- **The price is more work in all.** On Linux the full collections with their slices take 43% more time than in one stop, and all collections 18%; on Windows 62% and 26%.
- **50 ms is not reached.** Of the 195 long stops left on Linux with `paced`, 86 are last steps (median 120 ms), 74 came after a full collection of less than 100 ms, so none was expected, and 28 are cycles that were given up (median 297 ms). Of the 425 on Windows, 190 are last steps (median 141 ms), 126 young collections, 116 of them at position 44, 94 came after a full collection of less than 100 ms, and 8 are cycles that were given up (median 388 ms).

### Scripts, fourth trial

The clean form of `paced` (`topic/slices-in-time`, 0f086b36) against `preck-0.22` (554f5a71), each program linked in six orders of its functions.

**Instructions** (Ryzen 7 5800X, 30 runs of each program with each script):

| | Script | Against `preck-0.22` |
| --- | --- | ---: |
| No cycle ran | `buffers 1 MiB` | +0.5% |
| No cycle ran | the other 13 | -1.05 to 0.0% |
| Runs above +1%, 10 of 30 | `weak` | about +3% |
| Runs above +1%, 7 of 30 | `tree` | +1.3%, in two runs +3.1% |

We take the runs above +1% for those with a cycle: a cycle runs only where a full collection is expected to take 100 ms, and these runs came while other work ran on the machine. With the machine quieter, 9 of 9 runs of both scripts were at -0.12%.

**Processor time** ([run 52251433386](https://github.com/preck-dev/project-sisu/actions/runs/52251433386), Linux, two machines, 7 rounds in turns). The mean over the six orders and its standard error. These machines give no instruction counts, so whether a cycle ran is not known:

| Script | Part 1 | Part 2 |
| --- | ---: | ---: |
| `weak` | **+2.0 ± 1.4%** | -0.2 ± 0.3% |
| `tree` | +0.4 ± 0.4% | **+2.3 ± 1.4%** |
| `queue` | +1.3 ± 0.8% | -0.8 ± 1.0% |
| `named properties` | +0.1 ± 0.6% | +1.7 ± 1.8% |
| `buffers 4 KiB` | +0.4 ± 1.1% | +1.3 ± 0.7% |
| `small arrays` | -1.1 ± 1.6% | -1.4 ± 0.7% |
| The mean of all 14 | -0.3% | -0.2% |

- **Two values are just above 2%,** each on one machine only and within twice its error.
- **`weak` and `tree` again, 25 rounds on three machines** ([run 52257337013](https://github.com/preck-dev/project-sisu/actions/runs/52257337013)): `weak` +0.2 ± 0.6, -0.3 ± 1.4 and -1.0 ± 1.9%, `tree` -0.6 ± 0.8, -1.0 ± 0.9 and -0.1 ± 0.9%. No mean is above 2%. Single orders lie between -8.2 and +5.9%.

### Two recorded pages, fourth trial

Replays of positions 57 and 26 in the browser (`dev` 90a6a698 with 486df4e6), measured in the review of the pull request: one program, the rule chosen by a variable, 5 rounds in turns. Medians of the script thread against no slices:

| | Cycles that ended | Instructions | Processor time | Collector time | Longest stop, ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 57, `paced` | 0 | 0.0% | -3.5% | -3% | 33 to 35 |
| 26, `paced` | 0 | +0.1% | -0.5% | -4% | 61 to 59 |
| 57, slices from 30 ms on | 1 | 0.0% | -5.3% | -3% | 33 to 34 |
| 26, slices from 30 ms on | 11 | +1.2% | **+2.4%** | +34% | 61 to 25 |

- **As proposed, `paced` costs nothing here.** No full collection is expected to take 100 ms, so no cycle starts. The differences in time are noise.
- **Slices from 30 ms on stand for a machine about three times slower.** There position 26 would pay slightly more than 2% of its time for a longest stop of 25 ms, not 61.
- Other replays ran on the machine at the same time, so trust the instructions more than the times.

## What was checked

- **Marking:** the collector's tests, also with the address sanitizer, and the engine's tests pass; 14 of 15 mutants were caught. The one left takes out the second round over the weak entries, and changes no result. With wrong guesses on purpose, only tests that count collections or reported bytes fail.
- **Dropping:** the same tests pass; 25 of 27 mutants were caught. The two others change no result; one of them is the one named under marking.
- **The second trial:** the tests of the collector and of the engine pass with both rules; 6 of 6 mutants of `rule` and 4 of 4 of `forecast` were caught. With a cycle forced at every allocation, one test of the engine's library fails with each rule: it asserts that an allocation does not collect. The collector without the rules was not run with that setting.
- **The third trial:** the clean change with 128 MiB passes the tests of the collector, the strings and the engine, and 4 of 4 mutants of the limit were caught ([run 52218786444](https://github.com/preck-dev/project-sisu/actions/runs/52218786444)). With `both`, the collector's tests pass.
- **Run for the merge of pull request 191:** Test262 with `-O`, the same tree with and without the higher limit: 45,174 passed, 6,927 failed and no panic on both sides, no difference.
- **The fourth trial:** the tests of the collector and of the engine pass, and 13 of 13 mutants were caught. With a slice at every allocation, also with wrong guesses on purpose, one test of the engine's library fails (`new_memory_is_reported_once`, which expects no collection). Test262 before and after `topic/slices-in-time`: 44,973 passed, 7,128 failed and no panic on both sides, no difference. That run most likely never started a cycle, since a cycle needs a full collection of about 100 ms; it was not counted.
- **The fourth trial with slices always on,** from the review of pull request 195 (486df4e6): Test262 with a slice at every allocation, random guesses and the checks of the whole heap has 44,974 passed, 7,127 failed and no panic. The only difference to the normal run of the same program is `notify-all-on-loc`, a test that depends on timing. The address sanitizer finds nothing in random object graphs (1,500 seeds for each of 4 guesses and 2 sizes of slices), nor in the engine's library tests with a slice at every allocation, where only the test named above fails. One of those was left out, `large_patterns_do_not_end_the_process`: under the sanitizer the compiler of regular expressions overflows its small stack. Six more mutants were caught.
- **Not run:** the light sites with the higher limit, the scripts on Windows, and any site with dropping in slices.

## In the browser

The pin from `2e919639` to `263aa912` brought `paced`, on 28 December 2026. It costs more work in all on the five heavy sites (18% more collector time on Linux, 26% on Windows), and when a window is suspended while a cycle runs, the cycle ends in one full stop. The goal of 50 ms is not reached.

- **The browser's tests with a slice at every allocation** (`BOA_GC_SLICES_ALWAYS=1` at build time, [run 52330219037](https://github.com/preck-dev/project-sisu/actions/runs/52330219037)). The 16 runs of page tests in `tests/boa` pass. Cycles ended in every run in one process. In the runs with `--multiprocess` (`wasm-shares` is one of them) none was counted, because nothing can be counted there: a content process is not handed the variable that names the file of the count (`preck/process/src/environment.rs`). Slices were forced in content processes all the same, as `BOA_GC_SLICES_ALWAYS` is read at build time. In `preck-js` 396 tests pass and 6 fail: four count collections, which run far more often this way, and two examples in the documentation did not compile with the flags of that run.
- **Test262** with `-O` (features `annex-b`, `xsum`, `intl_bundled`): 44,974 passed, 7,127 failed and no panic on both sides, with identical results. No slices were forced.
- **Replays** (series 11 of [replays.tsv](../../measurements/boa-speed/replay/replays.tsv), no cycle started): at position 57, 5 rounds, instructions of the script thread -0.1% and processor time +1.2%. At position 26, 10 rounds, the page does two kinds of work: in the runs of the shorter kind (7 before, 8 after) instructions are +0.3%.
- **Five light sites,** live, 5 visits to each in turns, Linux, one process, 25 seconds each. No cycle started. Medians, before and after:

| Site | Peak memory, MiB | Longest collection, ms |
| --- | ---: | ---: |
| example.com | 238 and 238 | none |
| en.wikipedia.org | 356 and 346 | 7.7 and 7.2 |
| news.ycombinator.com | 224 and 224 | none |
| duckduckgo.com | 429 and 430 | 15.1 and 12.5 |
| developer.mozilla.org | 358 and 358 | 2.1 and 1.8 |

## If somebody takes it up again

- The code is in our fork of Boa: `topic/full-in-slices` (56761385) and, on top of it, `topic/dead-in-slices` (bcb5da85). The later start is on `trial/2013-start-at-threshold`, and with dropping on `trial/2013-late-dead`. The second trial is on `trial/2013-long-ones` (`rule`, d01b4417) and, on top of it, `trial/2013-forecast` (09a48ae1). The six rules of the third are on `trial/2013-limit` (25b00285). The fourth is on `trial/2013-slices-paced` (68c27930, all rules in one program) and, in its clean form, on `topic/slices-in-time`.
- **The open question is a heap in which much of what is old is dead.** Marking in slices from the threshold on gained nothing on `queue`. With the earlier start, and glibc's fast bins off, its longest stop fell from 43 to 26 ms, for 13.9% more time. A rule that sees this and collects in one stop might be enough: on `queue` the longest such stop is about 48 ms. The second trial asked only how long the last full collection took, not how much of the heap was dead. On a fast machine that keeps `queue` in one stop, on a slow one it does not.
- **What is left of the long stops with `paced`:** the last step, which still drops and frees all that died, and the first long stop of a heap, which nothing announces. Dropping in slices would shorten the first; it was not tried together with `paced`. And when a window is suspended while a cycle runs, `JS_MaybeGC` ends the cycle in one full stop: safe, but the pause that the slices were to save.
- The rule of 2% was set for the two dearest scripts. By the mean of all 14 the trial would have passed, so whether shorter pauses on heavy sites are worth a dearer `queue` can be asked again.
- Measure the scripts on Windows first, or on Linux with the fast bins off as well. Otherwise the figures for dropping show glibc.
