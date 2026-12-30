<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: the way from one opcode to the next (29 December 2026)

Issue [#2330](https://github.com/preck-dev/project-sisu/issues/2330). The fork is at `52c01cd1`, x86_64 Linux, Rust 1.99.1, a release build without `trace`. All figures are instructions counted by callgrind. The change is fork [pull request 210](https://github.com/Preckster/boa/pull/210), in the browser since the pin to `7d0bee8d` (30 December).

## In the browser (30 December)

The pin from `52c01cd1` to `7d0bee8d` brings this change and the copied functions of [`same-text.md`](../../design/boa-swap/same-text.md), so these figures are of both together. Same settings as below; medians of the busiest script thread, the old browser twice in each round ([`replays.tsv`](replay/replays.tsv), series 16).

| Position | Runs before / after | Instructions, G | | Seconds | Peak memory, MiB |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 78 | 10 / 5 | 49.0 to 40.3 | -17.8 % | 8.76 to 6.70 | 1,923 to 1,844 |
| 89 | 16 / 8 | 290.6 to 280.0 | -3.7 % | 22.8 to 22.4 | 1,042 to 1,019 |
| 99 | 10 / 5 | 102.0 to 98.7 | -3.2 % | 28.1 to 25.5 | 1,262 to 1,245 |
| 26 | 6 / 3 | 103.6 to 101.7 | -1.8 % | 8.93 to 8.86 | 641 to 642 |
| 100 | 16 / 8 | 90.3 to 88.7 | -1.7 % | 15.6 to 15.7 | 1,333 to 1,328 |
| 94 | 6 / 3 | 13.2 to 13.1 | -0.6 % | 2.42 to 2.27 | 881 to 877 |
| 57 | 6 / 3 | 9.72 to 9.67 | -0.5 % | 1.48 to 1.43 | 647 to 646 |
| 28 | 16 / 8 | 121.7 to 121.3 | -0.4 % | 14.2 to 13.9 | 1,071 to 1,085 |
| 14, runs with less work | 6 / 4 | 191.0 to 187.7 | -1.7 % | 18.6 to 18.0 | |
| 14, runs with more work | 10 / 4 | 231.8 to 228.4 | -1.5 % | 21.7 to 22.2 | |

- 14 does one of two amounts of work with either build, so its runs are split. Peak memory over all of them: 1,050 to 1,044 MiB.
- No loss of time shows. The other work on the computer moves single runs by more than the differences at 14, 26, 89 and 100.

## One step, instruction by instruction

The loop is `Context::run_simple`. Every simple opcode ends with a jump back to one shared piece of code, which is this for a `c = a;`:

| Instructions | What they do | Needed each time? |
| ---: | --- | --- |
| 1 | The next place in the code becomes the current one | No: only how the compiler chose its registers |
| 3 | Load the length of the code, the context and the address of the code from the machine's stack | No: they do not change inside the loop, but no register is left for them |
| 2 | Compare the place with the length, and branch | Yes, while nothing has checked the bytecode before it runs |
| 1 | Load the opcode byte | Yes |
| 4 | `mov`, `dec`, `cmp $0xd6`, `ja`: is the byte within the jump table? | No: the table ended at byte 215, the last opcode with an arm of its own |
| 1 | The address of the operands | Yes |
| 4 | Look the opcode up in the table of offsets, and jump | Yes, for a `match`. A table of addresses would save one |

Then each opcode checks that its operands are within the code (`add`, `cmp`, `jb`: 3 instructions, needed for the same reason as the first check). A `c = a;` is about 46 instructions, 16 of them the shared piece above.

## The designs tried

Instructions for one statement: the statement 16 times in a loop, less the empty loop.

| Design | `c = a` | `c = 7` | `c = a + b` | `if (t) c = a` | shifts and `^` | `d[a] + d[b]` | `h(a)` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| before | 46.1 | 41.1 | 50.2 | 42.2 | 220.5 | 895.4 | 1218.3 |
| The loop not inlined into the machine | 44.1 | 39.1 | 50.2 | 42.2 | 224.5 | 951.4 | 1296.3 |
| One check for the opcode and all its operands; the last bytes go to the handlers | 46.1 | 37.1 | 53.2 | 40.2 | 228.5 | 907.4 | 1263.3 |
| The same, the end of the code copied to a buffer with zeros | 48.1 | 40.1 | 56.2 | 46.2 | 248.5 | 925.4 | 1316.3 |
| Two more arms, at byte 0 and byte 255 | 44.1 | 41.1 | 50.2 | 42.2 | 220.5 | 895.4 | 1216.3 |
| **Every opcode named, no `_` arm** | **41.1** | **39.1** | **48.2** | **39.2** | **208.5** | **883.4** | **1198.3** |
| No check of the opcode byte or the operands (`unsafe`, only to see the most there is) | 41.1 | 34.1 | 49.2 | 39.2 | 216.5 | 878.4 | 1204.3 |

- **Every opcode named** was built. It is safe Rust, and the compiler refuses a new opcode that is in no arm.
- **Fewer checks by `unsafe`** would need a check of the bytecode before it runs. It was not built.
- **Pairs as one opcode:** `PushTemporary` and `PushFromRegister` are the most frequent pair ([`opcodes-2297.md`](opcodes-2297.md)). One opcode for both saves about 19 instructions for each pair, which is about 0.5 % of the instructions at positions 14 and 26. It was not built.
- No design makes machine code while the program runs.

## Before and after at the sites

The browser of `dev`, built twice: with the fork at `52c01cd1` and with the change on top of it. Replays of recorded visits on one computer, one at a time, in turns (before, after, after, before), with other work running beside them. Medians of the busiest script thread. 14, 26 and 57 have four runs of each, 89 and 100 two. The recording of 89 is new and was made for this; the others are older.

| Position | Instructions, G | | | Seconds | | Cycles, G | |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| | before | after | change | before | after | before | after |
| 89 | 290.6 | 280.1 | **-3.6 %** | 23.3 | 22.7 | 105.2 | 101.4 |
| 26 | 103.8 | 101.9 | -1.8 % | 8.42 | 8.31 | 39.2 | 38.7 |
| 14 | 191.0 | 188.4 | -1.4 % | 17.9 | 17.8 | 82.4 | 82.0 |
| 100 | 90.0 | 89.3 | -0.8 % | 16.6 | 16.1 | 74.2 | 72.3 |
| 57 | 10.69 | 9.57 | not claimed | 1.50 | 1.46 | 6.62 | 6.37 |

- 89 meets the issue's 3 %. No site takes more time or cycles in the medians.
- At 57 the visit does not always run the same code: one run of four after the change counted 10.63 G, like the runs before it. The change does not explain 10 % there.
- At 14 one run of four after the change counted 229.9 G instructions, far from the other three (187.8 to 188.4 G).
- Test262 with `-O`: 45,173 tests passed before and 45,174 after, no panics. The one difference is `built-ins/Atomics/notify/bigint/notify-all-on-loc.js`, which failed before and passed after. The change does not touch it.
