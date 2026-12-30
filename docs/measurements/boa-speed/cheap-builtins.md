<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: four built-ins and `instanceof` (30 December 2026)

Issue [#2382](https://github.com/preck-dev/project-sisu/issues/2382). The fork is at `7d0bee8d` before and at `c31be8fc` after ([fork pull request 212](https://github.com/Preckster/boa/pull/212)), x86_64 Linux, Rust 1.99.1, a release build without `trace`.

**In short:** a call costs up to two thirds fewer instructions, but **no replayed position gains the 3 % that the issue asks for**. The most is 2.0 % at position 100.

## One turn of a loop

Instructions counted by callgrind with [`cheap-builtins.py`](cheap-builtins.py); the loop itself is 329. All rows are in [`cheap-builtins-turns.tsv`](cheap-builtins-turns.tsv).

| Of the five | Loop | Before | After |
| --- | --- | ---: | ---: |
| Names known when the engine is built | `re.test(s)` | 10,595 | 9,947 |
| | `a.map(f)`, one element | 8,362 | 7,924 |
| | `Array.from` of an iterator of a script, 8 elements | 50,008 | 45,128 |
| `Array.from` | an array of 8 | 13,924 | 4,894 |
| | a set of 8 | 33,031 | 29,010 |
| | `{length: 8}` with a function | 24,216 | 24,255 |
| The flags of a regular expression | `re.flags` | 13,959 | 4,784 |
| | `s.replace(re, "d")` | 28,622 | 19,466 |
| Taking the arguments off the stack | a built-in with 1 argument | 1,760 | 1,760 |
| `instanceof` | of a class | 2,066 | 1,727 |
| | of a built-in constructor | 2,270 | 1,931 |

## What was built

- **Names:** built-ins read `next`, `done`, `value`, `then`, `exec`, `flags`, `lastIndex`, `global`, `unicode` and `constructor` from their remembered place, as `o[k]` does. Other names are read as before.
- **Flags:** when the expression has its first shape and the eight getters are the realm's own, the flags are taken from the expression.
- **`Array.from`:** only an array with all its elements in one list, iterated as the realm began, is copied at once. Array-likes, sets and texts are iterated as before.
- **`instanceof`:** `Symbol.hasInstance` and `prototype` are read without a property descriptor.

**Not built:** another way of taking the arguments off the stack. It saves about 40 of 1,252 instructions for a call with no argument and of 1,760 with one, and nothing with two or four.

## At the sites

Replays of recorded visits on one computer, one at a time, in turns (before, after, after, before), with other work running beside them. Medians of the busiest script thread ([`cheap-builtins-replays.tsv`](cheap-builtins-replays.tsv)). The browser is `dev` with the fork at `7d0bee8d` and at the change before its last commit, which only formats.

| Position | Runs before / after | Instructions, G | | Seconds |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 3 / 5 | 89.69 to 87.91 | -2.0 % | 16.04 to 16.24 |
| 28 | 4 / 4 | 121.05 to 119.40 | -1.4 % | 14.41 to 14.52 |
| 14 | 2 / 2 | 227.68 to 225.89 | -0.8 % | 22.65 to 22.11 |
| 26 | 10 / 10 | 102.41 to 101.79 | -0.6 % | 9.08 to 9.17 |
| 89 | 2 / 2 | 282.51 to 281.96 | -0.2 % | 22.19 to 22.11 |

No position takes more time than the spread of its runs.

## Checks

- Test262 with `-O`, built without `trace`: 45,174 passed before and after, no panics.
- The fork's tests of `boa_ast`, `boa_parser` and `boa_engine`: 2,693 passed. Clippy: clean.
- Nine broken versions of the change are each caught by `core/engine/src/tests/cheap_builtins.rs`.
- Not checked: Windows, position 57, live visits.
