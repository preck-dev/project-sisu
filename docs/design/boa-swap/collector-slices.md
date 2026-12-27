<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: a full collection in slices, tried and not merged

- **Issue:** [#2013](https://github.com/preck-dev/project-sisu/issues/2013). The goal: the longest pause on 14 sites is at most 50 ms, and scripts take no more than 2% longer.
- **State, 27 December 2026:** built as two trials in our fork of Boa and measured. Nothing of it is in the browser.

**In short.**

- **It works, and the pauses get shorter.** With marking in slices, the middle one of the 12 sites that collected at all goes from 43 to 27 ms, and the middle one of five heavy sites from 406 to 150 ms.
- **It costs too much where a script keeps a long queue.** That script takes about 14% longer or more in every version. The rule for the trial was 2% for this script and for `tree`, the two that slices made dearest. The mean of all 14 scripts stays within 2%.
- **It does not reach the goal either.** Four of the 14 sites stay above 50 ms with marking in slices. Dropping in slices was tried on test heaps only, not on sites.
- **Slices only where a full collection takes 100 ms or more do not help enough** (the second trial). On Linux only one of the five heavy sites gets shorter stops, and three of the 14 scripts are more than 2% slower. For most of these the loss is probably not the work of the slices.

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
- **Part of it is the allocator of glibc.** It joins small freed blocks later, all at once. With its fast bins off (`glibc.malloc.mxfast=0`, 5 rounds, all builds alike), `queue` is 7.4% dearer with marking in slices and 10.8% with dropping too. That is still far above 2%. Windows has another allocator; the slices were not measured there.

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

Part 3 of the same run, Linux: the five heavy sites, content processes, six visits with each build in turns. The longest stop of any kind, median of the six visits, ms:

| | One stop | `rule` | `forecast` |
| --- | ---: | ---: | ---: |
| Position 12 | 469 | 478 | 408 |
| Position 36 | 215 | 238 | 251 |
| Position 40 | 254 | **166** | **119** |
| Position 44 | 435 | 471 | 472 |
| Position 100 | 365 | 441 | 424 |
| The middle one | 365 | 441 | 408 |

- **Only position 40 gains.** There every visit with `forecast` (97 to 183 ms) is below every visit with one stop (201 to 342 ms). On the other four the visits of the three builds overlap.
- **At position 36 no slice ran at all**, in any of the 12 visits. So its difference is the site and the machine, not slices. The time of all its collections differs more still (2.6, 4.3 and 4.7 s), so differences of this size at the other sites say nothing either.
- **Most long stops are not the first one.** The rule looks back, so the first long stop of a heap has to stay. But with `rule` there were 375 full collections of 100 ms or more in one stop, and only 76 of them came after a shorter one with no slice in between. 249 came after one that had taken 100 ms or more, and still no slice had run before them. In the other 50 a cycle had begun and was given up, often after one slice.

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

## What was checked

- **Marking:** the collector's tests, also with the address sanitizer, and the engine's tests pass; 14 of 15 mutants were caught. The one left takes out the second round over the weak entries, and changes no result. With wrong guesses on purpose, only tests that count collections or reported bytes fail.
- **Dropping:** the same tests pass; 25 of 27 mutants were caught. The two others change no result; one of them is the one named under marking.
- **The second trial:** the tests of the collector and of the engine pass with both rules; 6 of 6 mutants of `rule` and 4 of 4 of `forecast` were caught. With a cycle forced at every allocation, one test of the engine's library fails with each rule: it asserts that an allocation does not collect. The collector without the rules was not run with that setting.
- **Not run:** Test262 with slices, the browser's own tests with slices, and any site with dropping in slices.

## If somebody takes it up again

- The code is in our fork of Boa: `topic/full-in-slices` (56761385) and, on top of it, `topic/dead-in-slices` (bcb5da85). The later start is on `trial/2013-start-at-threshold`, and with dropping on `trial/2013-late-dead`. The second trial is on `trial/2013-long-ones` (`rule`, d01b4417) and, on top of it, `trial/2013-forecast` (09a48ae1).
- **The open question is a heap in which much of what is old is dead.** Marking in slices from the threshold on gained nothing on `queue`. With the earlier start, and glibc's fast bins off, its longest stop fell from 43 to 26 ms, for 13.9% more time. A rule that sees this and collects in one stop might be enough: on `queue` the longest such stop is about 48 ms. The second trial asked only how long the last full collection took, not how much of the heap was dead. On a fast machine that keeps `queue` in one stop, on a slow one it does not.
- The rule of 2% was set for the two dearest scripts. By the mean of all 14 the trial would have passed, so whether shorter pauses on heavy sites are worth a dearer `queue` can be asked again.
- Measure on Windows first, or on Linux with the fast bins off as well. Otherwise the figures for dropping show glibc.
