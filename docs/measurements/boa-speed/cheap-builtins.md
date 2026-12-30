<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: four built-ins and `instanceof` (30 December 2026)

Issue [#2382](https://github.com/preck-dev/project-sisu/issues/2382). **The change described here is not in the browser.** It is [fork pull request 212](https://github.com/Preckster/boa/pull/212), which is open and not merged, and the browser's pin does not hold it. The issue stays open.

The calls were counted with the fork at `7d0bee8d` (before) and `ac6c42e5` (after), x86_64 Linux, Rust 1.99.1, a release build without `trace`.

**In short:** a call costs up to two thirds fewer instructions, but **no replayed position gains the 3 % that the issue asks for**. The most is 1.6 % at position 100. So the change is not merged alone: it is to be judged together with the next change of the fork that is measured ([#2381](https://github.com/preck-dev/project-sisu/issues/2381)), and it is closed if the two together miss 3 % too.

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
| | `re.flags`, the expression with a property of its own (read one by one) | 13,959 | 13,985 |
| | `s.replace(re, "d")` | 28,622 | 19,049 |
| Taking the arguments off the stack | a built-in with 1 argument | 1,760 | 1,760 |
| `instanceof` | of a class | 2,066 | 1,727 |
| | of a built-in constructor | 2,270 | 1,931 |

## What was built

- **Names:** built-ins read `next`, `done`, `value`, `then`, `exec`, `lastIndex` and `constructor` from their remembered place, as `o[k]` does. `flags`, `global` and `unicode` are getters on the prototype, which are never remembered, so they are read as before, like all other names.
- **Flags:** when the expression has its first shape and the eight getters are the realm's own, the flags are taken from the expression.
- **`Array.from`:** only an array with all its elements in one list, iterated as the realm began, is copied at once. Array-likes, sets and texts are iterated as before.
- **`instanceof`:** `Symbol.hasInstance` and `prototype` are read without a property descriptor.

**Not built:** another way of taking the arguments off the stack. It saves about 40 of 1,252 instructions for a call with no argument and of 1,760 with one, and nothing with two or four.

## At the sites

Replays of recorded visits on one computer, one at a time, in turns (before, after, after, before), with other work running beside them. Medians of the busiest script thread ([`cheap-builtins-replays.tsv`](cheap-builtins-replays.tsv)). The browser is `dev` with the fork at `7d0bee8d` and at `b822e3a9`. That is an earlier state of the change, which still read `flags`, `global` and `unicode` from a remembered place; the replays were not repeated after that was taken out. Positions 14 and 89 have only two runs a side.

| Position | Runs before / after | Instructions, G | | Seconds |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 4 / 5 | 89.38 to 87.91 | -1.6 % | 16.63 to 16.24 |
| 28 | 4 / 4 | 121.05 to 119.40 | -1.4 % | 14.41 to 14.52 |
| 14 | 2 / 2 | 227.68 to 225.89 | -0.8 % | 22.65 to 22.11 |
| 26 | 10 / 10 | 102.41 to 101.79 | -0.6 % | 9.08 to 9.17 |
| 89 | 2 / 2 | 282.51 to 281.96 | -0.2 % | 22.19 to 22.11 |

No position takes more time than the spread of its runs. One "after" run at position 100 loaded fewer frames (3 script threads instead of 8); without it the change there is -1.5 %.

## Checks

- Test262 with `-O`, built without `trace`, at `b822e3a9`: 45,174 passed before and after, no panics. Not run again at `ac6c42e5`, which reads three names as before the change.
- The fork's tests of `boa_ast`, `boa_parser` and `boa_engine` at `ac6c42e5`: 2,693 passed, none failed. Clippy: clean.
- Nine broken versions of the change, made at `b822e3a9`, are each caught by the fork's `core/engine/src/tests/cheap_builtins.rs`.
- Not checked: Windows, position 57, live visits.
