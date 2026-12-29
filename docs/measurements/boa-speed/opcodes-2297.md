<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: the opcodes at the slowest sites (29 December 2026)

Issue [#2297](https://github.com/preck-dev/project-sisu/issues/2297). The fork is at `0ed6a42e9b`. The sites are named by their position in [the list of target sites](../compatibility-target-sites.csv).

## How often

Counted in replays of recorded visits, with a patch that only counts (not committed). Share of all opcodes that the script thread ran, in percent. `*` marks an opcode that mostly leaves the loop of the machine for a handler. The replay of 36 stops early without a network, so its figures are the start of the visit. 89 was added because its human check is one of the longest scripts.

| Opcode | 14 | 100 | 26 | 36 | 89 | Instructions each |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| all, millions | 1,376 | 306 | 684 | 407 | 4,639 | |
| left the loop | 22.2 | 26.6 | 18.1 | 20.3 | 4.1 | |
| `PushTemporary` | 7.0 | 10.5 | 19.4 | 10.6 | 1.1 | 44 † |
| `PushFromRegister` | 7.0 | 8.4 | 9.8 | 9.6 | 1.6 | 48 † |
| `GetName` | 13.0 | 6.6 | 8.3 | 6.2 | 1.5 | 102 |
| `StoreInt8` | 3.9 | 1.0 | 1.7 | 4.4 | 18.8 | 40 |
| `GetPropertyByValue` | 12.8 | 1.6* | 5.0 | 3.0 | 4.2 | 44 to 259 |
| `Move` | 5.1 | 5.6 | 2.5 | 3.5 | 8.6 | 44 |
| `GetPropertyByName` | 5.3 | 8.5 | 1.7* | 6.4 | 1.3* | 140 |
| `Call` | 4.0* | 5.5* | 7.2* | 5.6* | 0.9* | about 900 with the return |
| `GetArgument` | 6.1 | 5.6 | 4.1 | 5.4 | 0.1 | 68 † |
| `JumpIfFalse` | 1.0 | 5.0 | 1.5 | 4.7 | 1.0 | 42 |
| `Jump` | 1.2 | 3.0 | 2.5 | 3.2 | 2.2 | not measured |
| `ShiftLeft` | 2.2 | 0.0 | 0.2 | 0.2 | 8.9 | 53 |
| `ReturnFrom` | 2.9* | 3.5* | 1.8* | 2.4* | 0.1* | not measured |
| `Add` | 0.3* | 0.2 | 1.7 | 0.6 | 7.8 | 50 |
| `StoreInt16` | 3.7 | 0.2 | 5.4 | 0.5 | 0.7 | 41 |
| `BitOr` | 2.2 | 0.5 | 0.3 | 0.4 | 6.9 | 53 |
| `Inc` | 4.1 | 0.4 | 2.0 | 1.3 | 1.9 | 48 |
| `BitXor` | 0.0 | 0.2 | 0.2 | 0.9 | 6.9 | 55 † |
| `PopIntoRegister` | 0.2 | 2.1 | 2.1 | 2.9 | 0.8 | not measured |
| `SetPropertyByValue` | 2.5* | 0.4* | 2.4 | 1.1 | 1.4 | 44 |
| `UnsignedShiftRight` | 0.1 | 0.0 | 0.1 | 0.1 | 7.2 | 61 † |
| `IncrementLoopIteration` | 0.6* | 1.3* | 1.9* | 1.7* | 1.4* | not measured |
| `LogicalAnd` | 0.7 | 2.1 | 0.9 | 1.8 | 0.7 | not measured |
| `StoreInt32` | 0.1 | 0.0 | 5.5 | 0.1 | 0.0 | 38 |
| `StoreZero` | 0.2 | 0.8 | 1.1 | 1.5 | 2.0 | 35 † |
| `Case` | 0.1 | 0.4 | 1.6 | 2.7 | 0.0 | about 87 †, with the number it compares |
| `SetPropertyByName` | 2.5* | 1.6* | 0.0* | 0.5* | 0.2* | 328 |
| `BitAnd` | 0.2 | 0.3 | 0.3 | 0.5 | 3.5 | 55 † |
| `StoreLiteral` | 0.2* | 1.9* | 1.4* | 1.0* | 0.1* | 118 |
| `StrictEq` | 0.6 | 1.5 | 0.6 | 1.5 | 0.0 | 110 |

**Instructions each** are callgrind's, in a release build without `trace`: one statement repeated in a loop, less the empty loop. A statement is mostly the one opcode, so read the figure as the cost of that statement, not of the handler alone. Reads and writes by name and by value differ with the object and the cache.

† Measured the same way in a second run, with the fork at `d6a839a2`. `Move` is 47 in that run and 44 in the first, so the two differ by a few instructions. `Jump`, `ReturnFrom`, `PopIntoRegister`, `LogicalAnd` and `IncrementLoopIteration` were not measured.

## The pairs that follow each other most often

Percent of all opcodes.

| First, then | 14 | 100 | 26 | 36 | 89 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `PushTemporary`, `PushFromRegister` | 3.8 | 3.6 | 4.2 | 3.2 | 0.8 |
| `GetName`, `PushTemporary` | 2.0 | 2.4 | 6.2 | 3.2 | 0.0 |
| `PushFromRegister`, `GetName` | 2.3 | 2.3 | 5.8 | 1.8 | 0.0 |
| `PushTemporary`, `Call` | 1.0 | 2.5 | 4.5 | 2.7 | 0.1 |
| `Call`, `GetArgument` | 3.7 | 2.8 | 1.3 | 2.3 | 0.1 |
| `GetArgument`, `GetArgument` | 2.3 | 2.1 | 2.8 | 2.7 | 0.1 |
| `PushFromRegister`, `Call` | 2.7 | 2.8 | 0.6 | 2.8 | 0.8 |
| `ShiftLeft`, `BitOr` | 2.1 | 0.0 | 0.1 | 0.0 | 6.9 |
| `StoreInt8`, `ShiftLeft` | 1.4 | 0.0 | 0.1 | 0.1 | 6.2 |
| `Call`, `PopIntoRegister` | 0.2 | 2.0 | 2.1 | 2.9 | 0.8 |
| `StoreInt8`, `UnsignedShiftRight` | 0.0 | 0.0 | 0.1 | 0.1 | 7.2 |
| `Jump`, `IncrementLoopIteration` | 0.6 | 1.3 | 1.9 | 1.7 | 1.4 |
| `UnsignedShiftRight`, `StoreInt8` | 0.0 | 0.0 | 0.0 | 0.0 | 6.2 |
| `PushFromRegister`, `PushFromRegister` | 1.3 | 1.0 | 1.2 | 2.5 | 0.0 |
| `PushTemporary`, `PushTemporary` | 1.9 | 1.8 | 0.3 | 1.6 | 0.1 |
| `StoreInt32`, `PushTemporary` | 0.0 | 0.0 | 4.7 | 0.0 | 0.0 |
| `PushTemporary`, `StoreInt32` | 0.0 | 0.0 | 4.7 | 0.0 | 0.0 |
| `GetPropertyByName`, `PushTemporary` | 0.2 | 2.1 | 0.2 | 2.0 | 0.1 |
| `GetName`, `Move` | 4.3 | 0.1 | 0.1 | 0.1 | 0.0 |
| `PushTemporary`, `StoreInt16` | 0.0 | 0.0 | 4.0 | 0.0 | 0.0 |

## The changes, each with a figure before it was built

What [after-switch](../../design/boa-machine-code/after-switch.md) tried (operators on numbers and reads by name within the loop) is in this fork already and was not tried again.

| Change | Expected | Built |
| --- | --- | --- |
| An operator that holds a written whole number (`x << 7`), so that no opcode of its own fills a register first | at 89 about 8 %: `StoreInt8` and the like before a shift are 15 % of the opcodes, about 40 instructions each. At 14 about 0.6 % | yes |
| `JumpIfNotGreaterThan`, `JumpIfNotGreaterThanOrEqual` and `IncrementLoopIteration` within the loop | at most 0.5 % at any of the sites | no, under 3 % |
| A shorter way from one opcode to the next (about 16 instructions today) | 4 fewer would be about 3 % at 14 and 6 % at 89; no design for it yet | no |

Calls, and properties that are added to an object, are other work.

## What the built change does

Fork pull request [Preckster/boa#208](https://github.com/Preckster/boa/pull/208): `AddInt`, `SubInt`, `BitAndInt`, `ShiftLeftInt`, `ShiftRightInt` and `UnsignedShiftRightInt`. No new `unsafe` block and no new machine code while the program runs. Instructions for one statement:

| Statement | Before | After |
| --- | ---: | ---: |
| `a + 7`, `a - 7` | 90 | 45 |
| `a & 255` | 94 | 54 |
| `a << 7`, `a >> 7` | 93 | 54 |
| `a >>> 7` | 99 | 60 |
| `(a << 7) \| (a >>> 25)` | 245 | 167 |
| `a + b` | 50 | 50 |

## The sites, before and after

The browser of one tree of `dev`, built twice: with the fork at `0ed6a42e9b` and with the change. Replays on one computer, in turns (before, after, after, before), one at a time, other work running beside them. Medians of the busiest script thread. 89 and 14 have four runs of each, the others two.

| Site | Instructions, billions | | Seconds of processor | |
| ---: | ---: | ---: | ---: | ---: |
| | before | after | before | after |
| 89 | 327.7 | 292.0 (-10.9 %) | 24.6 | 21.7 |
| 14 | see below | | see below | |
| 26 | 106.9 | 105.3 | 9.9 | 9.5 |
| 57 | 11.0 | 11.0 | 1.7 | 1.5 |
| 100 | 97.1 | 97.5 | 17.3 | 16.9 |

A replay of 14 takes one of two courses, about 200 or about 235 billion instructions, so a median over both says nothing. In the shorter course: 201.5 and 199.7 before, 199.4, 198.9 and 199.3 after. In the longer one: 231.4 and 235.9 before, 236.5 after. So 14 does not change.

89 meets the issue's 3 %. No site takes more time; the differences at 14, 26, 57 and 100 are too small to claim as a gain.

Test262 with `-O`, before and after: 43,947 passed, 8,154 failed, 1,477 ignored, 0 panics on both sides.
