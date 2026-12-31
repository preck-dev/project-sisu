<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: what a read of an outer function's variable costs

- **Issue:** [#2403](https://github.com/preck-dev/project-sisu/issues/2403).
- **State, 30 December 2026:** measured. A faster read was built and **not taken into the browser:** it stays below the 3 % of instructions that the issue asks for at one of positions 14, 57, 89 or 95. It is the branch [`topic/fixed-names` of our fork](https://github.com/Preckster/boa/tree/topic/fixed-names) (`b699e000`, on the pin `ef9bd58b`).

**In short.**

- A read of a variable of an outer function costs 60 instructions more than a `Move`, and most of them find out where the variable is.
- Where no `with` and no direct `eval` can hide the name, the compiler knows the place. An opcode that uses it costs 26 instructions more than a `Move`.
- In replays that is 2.5 % fewer instructions at position 14, 2.0 % at 57 and 0.8 % at 89. Script time does not change beyond the spread of the runs.

## One read

callgrind, `boa_engine` in a release build with the optimiser on, at `ef9bd58b`. A function reads a variable 200,000 times in a loop. Instructions for each read, **over the same loop with a `Move` of a register**:

| What is read | today | with the change |
| --- | ---: | ---: |
| an object, one function out | 60.8 | 26.8 |
| an object, two functions out | 67.2 | 33.2 |
| an object, four functions out | 67.9 | 33.9 |
| a number, one function out | 33.8 | 0.8 |
| a `let`, which may not be set yet | 60.8 | 26.8 |
| a global `var` | 262 | 262 |
| a global `let` | 235 | 235 |

The steps of a read of an object one function out. The `Move` that it replaces is 54 instructions.

| Step | today | with the change |
| --- | ---: | ---: |
| read the opcode's operands | 7 | 6 |
| look up where the name was compiled to be, and whether a `with` or an `eval` has hidden it since | 45 | 0 |
| reach the environment and the slot | 11 | 28 |
| copy the value, store it in the register, drop the register's old value | 51 | 46 |
| **all** | **114** | **80** |

- **Whether the variable is set** is the test of the slot's own tag. It cannot be left out to any gain, also where the compiler could prove it.
- **A global** goes through `handle_get_name_global` (220 instructions) and a search for the binding (68). The change does not touch it.
- **Reaching the environment in fewer steps** was tried twice and counted with callgrind, not replayed. A read one function out costs, over a `Move`, 26.8 instructions with `b699e000` and:
  - **24.8** with a shorter walk to the environment and one test of the value fewer ([`79dd6801`](https://github.com/Preckster/boa/commit/79dd680115ae58f178ab774ecd0fc116af42ba9c); Test262 without `trace`: no case with another result than at `ef9bd58b`).
  - **19.8** with the checks on that way left out as well ([`1f0a4838`](https://github.com/Preckster/boa/commit/1f0a4838f44a0677caf267d04dd8375b2acef4f8)). It is **not safe** and was made only to see what the checks cost.
  - **The review's bar was about 18.** Scaled from the replay at 14, 3 % needs about 20 or less, so only the unsafe one comes to the edge of it.
- **Keeping the environment's place in a register** for as long as the function runs, the issue's first idea, was not built. It is another way to shorten the same step, and what it would save is not known.

`IteratorNext`, at `ef9bd58b`, for each element:

| Loop | instructions for each round |
| --- | --- |
| `for (v of array) {}` | 885 for the whole round, of which `ArrayIterator::step` with what it calls is 339 (113 its own) |
| `for (v of generator) {}` | 4,392 for the whole round with the generator's own loop, of which `Generator::next` with what it calls is 2,288 |

## The change that was measured

`GetFixedName` holds the environment's index and the slot in the code. The compiler emits it where the code is in no `with` and in no function with a direct `eval`, nor inside one. A variable without a value takes the old way and throws as before. A copy of a function's code for another function with the same text gets its own places written in.

- Test262 without the `trace` feature: 53,578 cases, none with another result than at `ef9bd58b`. The engine's tests and Clippy passed.
- Broken on purpose in three ways (the places of a copy not written, the `with` condition left out, the `eval` condition left out), the engine's tests fail each time.

## Replays

servoshell, release, Linux, `--multiprocess`, the busiest script thread, before and after in turns, five runs each. Medians; every run is in [`outer-variables.tsv`](../../measurements/boa-speed/outer-variables.tsv).

| Position | billion instructions before / after | runs in which after is lower | script time before / after, s |
| --- | ---: | ---: | ---: |
| 14 | 222.2 / 216.6 (-2.5 %) | 5 of 5 | 20.9 / 20.9 |
| 57 | 135.8 / 133.1 (-2.0 %) | 5 of 5 | 15.0 / 15.0 |
| 89 | 262.8 / 260.6 (-0.8 %) | 5 of 5 | 18.7 / 18.8 |
| 95 | 76.3 / 76.5 (+0.4 %) | 3 of 5 | 12.9 / 12.8 |

- **Position 95 never comes to rest,** so its runs end after 20 s. A faster browser does more in that time, and its instructions cannot show a gain.
- At 14 one run of each build does clearly less work than the others (208 billion before, 178 after). The medians do not depend on them.
- At 89 the visit ended later with the change (31.4 against 30.3 s, later in 4 of 5 runs), while the script thread's time did not change beyond the spread.
- The computer was busy with other work (one-minute load 2.2 to 7.6).

## Not measured

Windows. The other positions.
