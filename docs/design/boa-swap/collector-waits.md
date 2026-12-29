<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: fewer full collections while a page loads

- **Issue:** [#2250](https://github.com/preck-dev/project-sisu/issues/2250).
- **State, 29 December 2026:** built and measured in our fork ([pull request 201](https://github.com/Preckster/boa/pull/201)). Merged into the fork as `ee938e1e95`; in the browser since the pin to `bab3e1ad` (29 December).

**In short.**

- **After a full collection that found next to no old garbage, the next one waits twice as long, and strings that are freed no longer count.** On ten recorded sites the full collections take 4.1 s instead of 9.0, all collections 10.1 instead of 15.1 (sums of medians, whole visits).
- **Position 14 saves 62 %, 78 saves 33 %.** A third was the goal, so 78 is right at the mark.
- **Two goals are not reached.** Peak memory grows by 7.7 % at 14 and 8.4 % at 26, 5 % were allowed. The longest stop gets 10 to 19 ms longer at six of the ten sites.
- **Young collections** spend most of their time on dropping the dead and on counting handles. The best lead is the `prototype` object that every ordinary function gets when it is made.

## The rule

A full collection starts at 64 MiB of garbage, or at 128 MiB reported outside the heap in small blocks (in slices from 64). If the last one freed less than an eighth of what was old, all three are twice as high. After one that found more, they are as before.

**Why.** A page that loads keeps nearly all that has become old. With slices in the fork, the full collections at 14 took 3.2 s; the trial for [#2237](https://github.com/preck-dev/project-sisu/issues/2237), without slices, had 1.7. Many were started by reports of memory outside the heap. Much of that was short strings that were already freed.

## Replays

servoshell, release, Linux, one process, before and after in turns. Medians of the page's thread, 12 rounds; 5 at 89, 28, 57 and 22.

| Position | Full collections, ms | All collections, ms | Longest stop, ms | Peak memory, MiB | Billion instructions |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 14 | 3,174 to 1,210 | 3,825 to 1,806 | 87 to 98 | 997 to 1,073 | 253.7 to 250.2 |
| 78 | 1,485 to 997 | 1,782 to 1,240 | 89 to 100 | 1,618 to 1,628 | 53.9 to 51.1 |
| 26 | 563 to 311 | 1,333 to 1,137 | 70 to 81 | 622 to 675 | 147.1 to 146.7 |
| 100 | 1,340 to 638 | 2,712 to 1,968 | 90 to 109 | 887 to 904 | 98.9 to 96.3 |
| 77 | 134 to 81 | 413 to 406 | 71 to 52 | 559 to 554 | 49.0 to 48.5 |
| 36 | 109 to 141 | 328 to 368 | 59 to 78 | 552 to 550 | 37.3 to 42.6 |
| 89 | 1,481 to 178 | 1,656 to 318 | 79 to 89 | 757 to 785 | 359.4 to 356.1 |
| 28 | 242 to 85 | 1,878 to 1,623 | 69 to 41 | 1,055 to 1,034 | 305.6 to 317.4 |
| 57 | 125 to 128 | 542 to 588 | 34 to 36 | 658 to 668 | 125.6 to 125.6 |
| 22 | 314 to 351 | 643 to 687 | 94 to 98 | 656 to 658 | 37.2 to 38.1 |

- **Time at 14, 26, 57 and 89:** -4.8, -1.2, +0.4 and -5.6 %. The machine was shared.
- **Position 36** does one of two amounts of work, 37 billion instructions or 103 when its video player starts. The long kind came 4 times in 12 after the change and never before it. 14 more rounds gave one each, and there full collections went from 167 to 147 ms.
- **1.5 times instead of twice** has too much memory as well: +5.4 % at 14, +10 % at 26 (6 rounds). The rule for that choice was written down before the runs. Ten other settings were tried before, with one to three rounds each.
- **At 28 and 22 the instructions rise** by 3.9 and 2.4 %. The cause was not looked for.

**14 scripts,** six link orders: instructions -2.7 to +0.6 %. The mean time of `strings`, `buffers 1 MiB` and `promises` is about 3 % up, with an error of 1.6 to 3.4 and no more instructions. Peak memory grows from 50 to 76 MiB in `kernels` and from 159 to 183 in `tree`. A script with old garbage all the time needs 289 MiB instead of 209; one with short texts behind small dead objects 42 instead of 141.

## Young collections

Parts of their time, from a clock in the collector, before the change (100: 6 rounds, 28: 5):

| | 100 | 28 |
| --- | ---: | ---: |
| All young collections of a visit, s | 1.31 | 1.69 |
| Dropping the values of the dead | 39 % | 37 % |
| Counting the handles inside the heap | 29 % | 28 % |
| Freeing the boxes | 14 % | 19 % |
| Marking what is alive | 13 % | 12 % |
| Finalizers | 5 % | 5 % |
| Of the new memory, survives | 11 % | 3 % |

What is new, by kind, from one run each:

| | 100 | 28 | 26 | 14 |
| --- | ---: | ---: | ---: | ---: |
| New objects, million | 10.2 | 20.3 | 8.7 | 4.2 |
| Plain objects | 33 % | 22 % | 40 % | 33 % |
| Arrays | 18 % | 44 % | 5 % | 25 % |
| Ordinary functions | 17 % | 22 % | 37 % | 13 % |

- **A function and its `prototype` object hold each other,** so only marking frees them. Making that object when it is first asked for would save at most about a fifth of the young collections at 28 and 100, 0.2 to 0.35 s each. That was an estimate; it has been built since, see [late-prototype.md](late-prototype.md).
- **Tried and left out: dropping first what no handle holds.** At 28 more than half of the dead are such values. For each MiB of new memory it saved 3 % of the time there (5 rounds). In 3 rounds it saved 2 % at 100, 10 at 26 and 19 at 14, and at 78 it took 88 % longer. The cause of that was not looked for. That is too uncertain for new `unsafe`.

## What was checked

- Tests of `boa_gc`, `boa_string` and the engine pass, and 14 of 14 mutants were caught. With a slice at every allocation one test of the engine's library fails, `new_memory_is_reported_once`, which expects no collection and failed before.
- Test262 with `-O`: 44,974 passed, 7,127 failed, no panic, also with a slice at every allocation.
- The address sanitizer found nothing in the tests of `boa_gc` and `boa_string` and in the engine's `gc_outside`. The engine's other tests were not run under it.
- **Not run:** Windows, live visits, several processes, the browser's own tests with this change. So the gain until a page can be used is not measured.

**Figures:** [`collector-waits.tsv`](../../measurements/boa-speed/collector-waits.tsv), every replay of the last three series.
