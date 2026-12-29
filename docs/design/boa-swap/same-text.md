<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: the code of a function is copied for another with the same text

- **Issue:** [#2140](https://github.com/preck-dev/project-sisu/issues/2140); the step after [#2249](https://github.com/preck-dev/project-sisu/issues/2249).
- **State, 29 December 2026:** built and measured in our fork ([pull request 207](https://github.com/Preckster/boa/pull/207)), not in the browser yet.

**In short.**

- **Position 78 needs 17 % fewer instructions** (50.1 to 41.3 billion in the page's thread) and 9.6 to 7.1 s of script time. Expected were 10 %.
- **28, 94, 99, 14 and 26 stay as they were,** in instructions and in time. Counted at 14 and 26: few functions take a copy there, and those are very short.
- **Four of five first calls at 78 take a copy** instead of being parsed, analysed, optimised and compiled.

## Where the time went at position 78

One replay each of the same recording, with a build that has a clock around each step. "Before" is the same build with the copying switched off. Milliseconds in all script threads:

| Step | Before | With copies |
| --- | ---: | ---: |
| The quick check of whole scripts | 291 | 288 |
| The parse of whole scripts, without the functions that wait | 627 | 639 |
| **Functions at their first call, all** | **2,246** | **839** |
| of it the parser | 986 | 308 |
| of it the scopes | 306 | 65 |
| of it the optimiser | 82 | 20 |
| of it compiling | 655 | 176 |
| of it copying finished code | | 191 |
| **Reading, all** | **3,164** | **1,766** |

- **"Checked, then parsed" is not the large double work.** The check of all scripts is 0.29 s. The large one is that the same functions were read again and again: 53,000 of the 61,500 functions that are called for the first time have a text that the thread has compiled before, in another frame or in another script.
- `read-before` kept the syntax trees of functions, but only for the same script, and the scopes and the compiler still ran each time.

## The change

The finished code of a function is kept by its text (the fork's topic `same-text`). When a function with the same text is called for the first time somewhere else, it gets a copy. In the copy the places in the source, the numbers of the functions inside and the scopes are put right, and the inline caches are empty. So each function still has code of its own, in its own realm.

- **When a copy is taken:** both functions are read in the same way (strict, module, kind of function), and the compiler knows the same of every name from outside: whether it exists, is a constant, and which number a constant has.
- **Compiled again, never copied:** functions in a `with`, in the text of an `eval` or around a direct `eval`, and functions with a tagged template.
- **What is kept is bounded:** twice 2 Mi code units of functions for each script thread. What nobody took for that long is dropped.
- **The kept syntax trees are gone.** With the copies they were still found 68, 2 and 17 times at positions 78, 26 and 14.

The section "A script that is read again" of [boa-speed.md](../boa-speed.md) had decided against this for syntax trees: a walk over every kind of node, for at most 0.6 s. Finished code is easier to move, because only a few of its fields hold a place, and the copy saves the scopes, the optimiser and the compiler as well as the parser.

## How often it is used

| Position | First calls | Copied | Milliseconds of copying |
| ---: | ---: | ---: | ---: |
| 78 | 61,500 | 50,343 | 191 |
| 14 | 19,382 | 3,155 | 6 |
| 26 | 14,500 | 1,415 | 2 |

One run each. At 14 and 26 the copied functions are very short, so nothing is saved there that shows.

## Replays

servoshell, release, Linux, with the settings of the window. Medians of the page's thread, before and after. The two builds are the fork at `0ed6a42e` without and with this change, so without fork pull requests 205, 206, 208 and 209.

| Position | Runs of each | Billion instructions | Script time, s | Peak memory, MiB |
| ---: | ---: | ---: | ---: | ---: |
| **78** | 3 | **50.1 to 41.3** | **9.6 to 7.1** | 1,927 to 1,838 |
| 28 | 4 | 121.9 to 121.6 | 13.3 to 13.5 | 1,100 to 1,097 |
| 94 | 6 | 13.7 to 13.7 | 2.8 to 2.8 | 876 to 887 |
| 99 | 3 | 106.3 to 106.2 | 33.6 to 33.2 | 1,263 to 1,260 |
| 14 | 6 | 230.3 to 231.9 | 24.0 to 23.8 | 1,086 to 1,086 |
| 26 | 8 | 106.7 to 106.4 | 9.1 to 9.2 | 656 to 699 |

- **At 78 the ranges do not touch:** 50.0 to 50.1 against 40.6 to 41.4 billion instructions, and 8.6 to 10.3 against 7.0 to 7.6 s.
- **26 looked slower at first.** In twelve rounds on a busy machine the mean was 9.7 s before and 10.2 after, with the same instructions. So a second series on a quieter machine took the old build twice: 9.16 s, 9.17 s for the same program again, and 9.16 s with the change (means of eight). The table has this second series for 26 and 28.
- **26 has two levels of peak memory,** about 650 and 700 MiB, with every build. The medians fall on one or the other.
- **14 does a different amount of work in each run** (200 to 241 billion instructions with the old build), so a loss below a few per cent cannot be ruled out there.
- **99 never comes to rest** and ends at the limit of 120 s, so its figures say little.
- Every run: [`same-text.tsv`](../../measurements/boa-speed/same-text.tsv).

## What was checked

- **Every copy is held against a fresh compile** in a build with debug assertions. The tests of the engine and 100,000 random programs of each of six kinds ran like that without a difference. A fault that was planted on purpose is found at once.
- **On real pages too:** about 54,000 copies at positions 78, 26 and 14, none differed.
- Tests of the parser, the syntax tree, the engine and the runtime: 2,781 passed, none failed.
- Test262 with `-O`: 45,174 passed before and after, no panic, and no test differs (against the fork at `52c01cd1`).
- 31 faults planted one at a time: 23 are caught. Two of the other eight guard each other, and both together are caught. Four are second guards behind another rule. Two cost only time.

**Not checked:** Windows, live visits, and the comparison of random modules with V8 (no file of the parser or of the check is changed).

## What is left at 78

The parse of whole scripts is the largest step now, 0.64 s. 15 of the 40 million code units belong to scripts that the thread has read before. Their check is kept, their parse is not; that would be about 0.25 s, or 4 % of the script time (an estimate, not built).
