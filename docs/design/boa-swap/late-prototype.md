<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: a function's prototype object is made when it is first asked for

- **Issue:** [#2284](https://github.com/preck-dev/project-sisu/issues/2284).
- **State, 29 December 2026:** built and measured in our fork ([pull request 205](https://github.com/Preckster/boa/pull/205)), in the browser since the pin to `52c01cd1` (29 December).

**In short.**

- **Nearly none of these objects are needed.** At positions 26, 28 and 100, scripts make 1.8 to 5.6 million functions that can have a `prototype`. Between 0.1 and 0.3 % of them are ever asked for it.
- **Young collections** take 38 % less time at 26 and 21 % less at 28. At 100 it is about 10 % less, but there the runs overlap.
- **No more time was found at 14, 26, 57 and 89,** in three rounds on a shared machine. Instructions are 0.1 to 5 % fewer there.

## The change

The function holds its `prototype` object, and that object holds the function as its `constructor`. No reference count of the two ever reaches zero, so only a collection could free them.

A new function now has only `length` and `name`, and three internal methods of its own. They make the object first when a script reads `prototype`, adds a property (the order of the keys would show it) or lists the keys. From then on the function has the ordinary methods. No script can tell. Generators and classes are as before.

## How many are still made

One run each, with a build that counts, on the script thread that makes the most functions:

| Position | Functions that can have one | Made | Of these by reading / adding a property / listing the keys / the host |
| ---: | ---: | ---: | ---: |
| 26 | 3,780,608 | 9,891 (0.26 %) | 1,753 / 8,038 / 89 / 11 |
| 28 | 5,623,808 | 5,158 (0.09 %) | 1,334 / 3,792 / 32 / 0 |
| 100 | 1,810,432 | 3,924 (0.22 %) | 1,788 / 2,134 / 2 / 0 |

The count is written every 4,096 functions, so the last few are missing.

## Replays

servoshell, release, Linux, one process. Three rounds in turns: before, after, and the program from before a second time. The table has medians of the page's thread, from six runs before and three after.

| Position | Young collections, ms | Their number | All collections, ms | Peak memory, MiB | Billion instructions | Script time, s |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 26 | 894 to 557 | 188 to 145 | 1,279 to 818 | 684 to 645 | 140.2 to 133.3 | 14.2 to 12.7 |
| 28 | 1,697 to 1,338 | 368 to 308 | 1,799 to 1,413 | 1,007 to 977 | 294.5 to 295.4 | 33.4 to 33.5 |
| 100 | 1,136 to 1,027 | 197 to 175 | 1,705 to 1,504 | 922 to 890 | 90.7 to 87.7 | 14.9 to 14.6 |
| 14 | 599 to 564 | 93 to 92 | 1,913 to 1,789 | 1,080 to 1,056 | 231.1 to 229.7 | 23.5 to 24.2 |
| 57 | 479 to 400 | 116 to 101 | 617 to 518 | 659 to 661 | 118.2 to 117.9 | 13.9 to 13.8 |
| 89 | 174 to 171 | 37 to 35 | 382 to 349 | 789 to 777 | 327.5 to 327.2 | 26.3 to 27.2 |

- **Time at 14 and 89:** the medians are 3 and 4 % up, the means 1.6 and 0.7 % down. Runs of one and the same program lie up to 29 % apart there, because other work on the machine grew from round to round. So a loss of a few per cent cannot be ruled out by time; the instructions give no sign of one.
- **Position 26** does one of two amounts of work, about 117 or 140 billion instructions. Round by round, before and after had the same kind, and the time was 5 to 11 % less in each.
- **Position 100:** the young collections took 21 % less, 13 % more and 8 % less in the three rounds. Their number fell in each.
- **The estimate in the issue** was at most a fifth of the young collections at 28 and 100. 28 saves 0.36 s, which is just that; 100 saves about half of it.

**Scripts,** instructions before and after: `closures` -25.0 %, `kernels` -0.2 %, `garbage`, `small arrays` and `promises` the same.

## What was checked

- The tests of the engine, new ones for this change among them, and 16 of 16 mutants were caught.
- Test262 with `-O`: 44,974 passed before and 44,973 after, no panic. The one difference is `Atomics/notify/bigint/notify-all-on-loc.js`, which goes both ways without this change too.
- 400 random programs that read, write, freeze, extend and construct functions of 17 kinds print the same before and after.
- **Not run:** Windows, live visits, several processes, the browser's own tests with this change.
- The replays are of the change on the fork's `0ff8064783`. What the fork has gained since (203, 204 and 206) is not in them.

**Figures:** [`late-prototype.tsv`](../../measurements/boa-speed/late-prototype.tsv), every replay but the three that count.
