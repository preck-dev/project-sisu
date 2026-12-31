<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A short way for `for`-`in` over an ordinary object (#2435)

A loop over an ordinary object no longer records each name as met. It ends after the object's own names when every
prototype is ordinary and has no name to list. Otherwise the names met are recorded then, and the loop goes up the
chain as before. What a script sees does not change. The change is the row `for-in-short` in the fork's `PRECK.md`.

## What one loop cost before

Fork `cf9ce1201`, release build of `boa_engine` without `trace`, features `annex-b,float16`, counted with callgrind.
Per loop: (3000 loops - 1000 loops) / 2000. The parts are from a second build in which they are never inlined (its
totals are 1 to 3 % higher). Inclusive instructions.

| part | object 0 | object 5 | object 50 | array 0 | array 5 | array 50 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| all steps (`ForInIterator::step`) | 15,711 | 22,639 | 73,306 | 56,636 | 62,564 | 113,573 |
| - collecting the keys along the prototypes | 3,603 | 5,099 | 12,157 | 11,195 | 14,125 | 32,067 |
| - the check for keys met twice | 5,386 | 7,887 | 24,887 | 19,482 | 20,263 | 32,865 |
| - `[[GetOwnProperty]]` of each key | 5,863 | 8,063 | 28,103 | 23,218 | 24,705 | 38,600 |
| - asking for the prototype | 145 | 145 | 145 | 230 | 230 | 230 |
| making the iterator | 338 | 338 | 339 | 338 | 340 | 9,915 |

## Instructions per loop, before and after

The same base, with the program without the loop taken off.

| walked | before | after | saved |
| --- | ---: | ---: | ---: |
| object, 0 keys | 17,983 | 2,889 | 84 % |
| object, 5 keys | 27,668 | 10,318 | 63 % |
| object, 50 keys | 103,112 | 66,915 | 35 % |
| array, 0 elements | 58,324 | 5,013 | 91 % |
| array, 5 elements | 68,301 | 13,313 | 81 % |
| array, 50 elements | 155,141 | 85,905 | 45 % |
| no own keys, prototype with 5 | 28,058 | 28,223 | -0.6 % |

It costs more where the look is in vain and the full way follows. Measured by the reviewer on the change as it
landed, against its base (`af9f2752`): 30 prototypes of which only the last has a name, 34,361 to 37,719 (+10 %);
a prototype with 500 hidden names and then one to list, 530,174 to 549,613 (+4 %).

## Replays

Two programs built with a recorded profile that differ only by this change, run in turns on recorded visits of the
sites 14, 77 and 100 of the list. Both programs are on `cf9ce1201` (fork pull request 214, which did not land), so the
absolute figures are not those of `dev`. CPU cycles of the page's script thread.

First set, 5 pairs for each site (median):

| site | without | with | change |
| --- | ---: | ---: | ---: |
| 14 | 69.79 G | 69.27 G | -0.8 %, within the spread |
| 100 | 59.45 G | 58.73 G | -1.2 %, within the spread |
| 77 | 22.92 G | 20.43 G | -10.9 %, within the spread |

The page of site 77 takes one of two courses, told apart by the count of indirect branches, so 10 further pairs were
run there. All 18 visits of each program (the first 5 pairs, the 10 further ones, and 3 pairs that were run again
because the load was above 6), split by course, mean and 95 % range:

| course | visits without, with | without | with | change |
| --- | --- | ---: | ---: | ---: |
| longer | 12, 10 | 24.4 G | 22.6 G | -7.3 % ±5.5 |
| shorter | 6, 8 | 20.5 G | 19.8 G | -3.5 % ±6.6 |

The further pairs alone, both courses weighed: about -5 % ±5. Over both courses and all visits: about -6 % ±4.
Without the visits of the 3 pairs that were run again, the means fall by 7.6 % (longer) and 5.7 % (shorter).

**Decided: the change lands, on the 95 % range over both courses.** It agrees with the count of the loops at this
site (0.26 of 5.1 s, 5 %) and with the instructions of the page's script thread (about 5 % fewer). 14 and 100 show
no loss.

**The weak spot:** single visits with and without the change overlap in both courses, and in the shorter course
the range includes no change. The first test that was set for the further pairs (one course without any overlap)
was not met. It was the wrong test, since the extreme values only move apart or grow as visits are added.

## Behaviour and tests

- Engine tests and Clippy pass. The tests are `core/engine/src/tests/for_in_short.rs` and `for_in_names.rs`.
- Test262 with `-O`, without `trace`: one difference from the base, `Atomics/notify/bigint/notify-all-on-loc`, a
  timing test. Its folder, run 20 times on each side, had no failure.
- Mutants: with both test files 11 of 13 are caught. The two that are not drop one of the two method checks in
  `is_ordinary`; no object was found that shows a difference.

## A possible follow-up

Not looking a key up again while the shape is unchanged, tried as a separate change on the same base with its own
scripts, took 16 to 30 % fewer instructions per loop than this change where the object has keys. Instructions per
loop, base / this change / that one: object with 10 keys 36,965 / 19,682 / 14,858; with 100 keys 204,131 / 158,115 /
112,065; array of 10 83,615 / 24,826 / 17,700.
