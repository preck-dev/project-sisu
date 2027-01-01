<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What Boa's interpreter can learn from j8's

- **Status:** measured; a proposal. Nothing in the browser changes.
- **Date:** 2 January 2027
- **Issue:** [#2653](https://github.com/preck-dev/project-sisu/issues/2653)
- **Versions:** [j8](https://github.com/0x00-Community/j8) `50de2d9509` (Rust 1.101.0, and nightly of 31 December 2026 for its tail calls), our Boa `e173b4ea8e` (Rust 1.99.1), V8 as `node --jitless` of Node 22.23.3.

**In short:** j8 is clearly faster at objects and at decoding a string, and level or behind in the other five loops. Its largest general difference from Boa, no checks at each step, was tried crudely: the replays show fewer instructions and no gain in cycles that could be landed. **It is not taken now.** Four smaller ideas remain (section 4).

## 1. Seven loops

The loops of [`boa-machine-code/again/shapes.js`](boa-machine-code/again/shapes.js) on one machine (Xeon Platinum 8581C), j8 without its compiler, each engine pinned to one processor, in turns, 7 rounds. j8 and Boa were built alike (full LTO, one codegen unit, no recorded profile), j8 without the network and without `jellygas` in its dependency graph. All seven loops run on all engines and give the same checksums. Middle time in milliseconds; the load was 8 to 10, so read differences under a fifth as none:

| Loop | j8, stable | j8, nightly | Boa | V8 without compiler |
| --- | ---: | ---: | ---: | ---: |
| calls | 35 | 41 | 24 | 11 |
| steps | 59 | 57 | 46 | 28 |
| mixing | 12 | 15 | 12 | 9 |
| sha256 | 24 | 24 | 21 | 15 |
| decode | 43 | 37 | 65 | 15 |
| objects | 27 | 25 | 68 | 12 |
| loop | 29 | 31 | 32 | 31 |

Instructions for one step of the loop (callgrind; one run of the program less a run with `n` = 0):

| Loop | A step is | j8, stable | j8, nightly | Boa | V8 |
| --- | --- | ---: | ---: | ---: | ---: |
| calls | a call by way of a second function | 4,329 | 4,974 | 3,225 | 1,384 |
| mixing | a turn of the inner loop | 514 | 642 | 668 | 510 |
| sha256 | a round of a block | 4,779 | 5,469 | 5,351 | 4,038 |
| decode | a letter | 3,199 | 2,913 | 3,823 | 1,000 |
| objects | an object made, two more writes | 3,974 | 3,828 | 9,414 | 1,708 |
| loop | a turn | 186 | 242 | 253 | 217 |

`steps` has no fixed step; its whole run takes 4,649, 4,635, 3,369 and 1,870 million instructions.

- **j8 is clearly faster at two loops: `objects` (2.5 times) and `decode` (1.5 times).** In the other five it is level with Boa or behind it. The times are the middle of five rounds, so the one slow round of Boa's caches in `objects` (section 2) hardly touches them: the 2.5 times is there without it. The instructions contain it.
- So j8's way from opcode to opcode is not the large gain it may seem: its stable build, a plain loop, does as well as the one with tail calls.
- `calls` does not compare the calls alone. The loop makes an array of one function at each call, as obfuscated scripts do; j8 allocates it, and Boa does not make it at all (topic `arrays-in-registers` of the fork).

## 2. Why j8 is faster where it is

### `objects`: the ways that no cache answers

Of Boa's 4,707 million instructions in this loop:

- **One round of five that no cache answers: about 907 million, 19 %.** Each round declares `class Point` anew. Boa's shape holds the object's prototype, so each round has a new shape; in the fifth the four entries of a cache are full, and Boa gives the cache up **for good** (`megamorphic`). That round's 300,016 writes by name cost about 1,500 instructions each (445 of the 851 million in all writes), and its 600,045 reads about 770 each (462 million). What cached ones would cost is not taken off.
- **j8 never misses here.** Its shape does not hold the prototype (the object keeps it beside its properties, and a cache compares the properties' shape), so the class declared anew has the same shape for its caches. In its profile all 1,000,018 writes that add a property go through the cache (`Entry::set`). This difference is also why Boa changes the prototype of the shape at each `new`. A page meets it where one function makes a class or a factory's objects, with new prototypes, more than four times.
- **`new` looks up `prototype` by name every time:** 242 million (`get_prototype_from_constructor`, 484 for each object), 5 %. With `initialize_instance_elements` (61 million, although the class has no fields) it is 6.4 %; with the prototype transition of the shape (50 million) about 7.5 %.
- **The rest is the call and the object:** `handle_return`, `function_construct`, `function_call`, `malloc` and `free`. j8 writes a call's frame in its loop (`called` in `interp/quick.rs`), and the callee's registers begin at the caller's arguments, so nothing is copied.

### `decode`: built-ins and a global

Of Boa's 3,823 million for a million letters:

- **Two calls of built-ins for each letter** (`charCodeAt`, `fromCharCode`) take about 500 instructions each on the way through `native_function_call`, the built-in counted.
- **The read of `scrambled.charCodeAt`,** a method of a string, takes the long way each time (`not_cached`, `get_by_name`, which first looks for `String.prototype`): 338 million, 8.8 %. j8 has a short way for it (`Ic::string_value`); what it costs there was not counted.
- **The global name read once a letter** (`String`) takes 287 million with what it calls, although a cache answers it. j8's `GlobalIc::get` takes 84 million with what it calls.
- And `malloc`, `free` and the drops of strings.

### The plain loops: what j8 does at each step and Boa does not

| What j8 does (`interp/quick.rs`, `ic.rs`) | In Boa today | What it would take |
| --- | --- | --- |
| **Operands checked once,** when the function is prepared (`fits`): every register is in the frame, every jump in the code. At a step nothing is checked. | Every operand read asserts that the bytes are there, every step that the next opcode is, and registers are indexed with a bounds check. | A check of the whole code block when it is made or first run, then `unsafe` reads. Tried crudely, section 3. |
| **The common case in one loop** (about 90 operations), the rest in one full handler each. | Alike for numbers (topics `plain-add`, `simple-opcodes`, `lean-handlers`). | Nothing new. |
| **Handlers reached by tail calls** | A `match` in a loop. | `become` is not stable Rust, and j8's stable loop is as fast. Not worth it. |
| **A callee's registers begin at the caller's arguments** | The arguments are copied. | A new layout of the stack and of every call. No loop here shows a gain from it: Boa's `calls` is the faster one. Not proposed. |
| **Fused instructions:** compare and branch, immediates, `LoopInc` (count, compare, jump back) | Compare and branch, `Inc`, constant operands. Counting the loop's turns is an instruction of its own (`IncrementLoopIteration`, 22 instructions a turn, 9 % of `loop`). | Small. It helps only the tightest loops. |
| **Inline caches,** also for globals and for writes that add a property | Both are there (topics `added-properties`, `name-access`). | The differences are those under `objects` and `decode`. |
| **`unsafe`** | Little in the loop. | `interp.rs`, `interp/quick.rs` and `ic.rs` have 32 `unsafe` blocks and 6 `unsafe fn`, 21 of them in `quick.rs`. Registers and steps are raw pointers, and all of them rest on `fits` and `runs` being right. |

## 3. Tried: no check at each step

The smallest form of the first row: the assertion that an operand's bytes are there became a `debug_assert`, and the read of the next opcode unchecked. The bounds checks of the registers stayed, and nothing verifies the code block. **Not for use as it is.**

| Loop | Instructions, change | Time: Boa | Time: trial |
| --- | ---: | ---: | ---: |
| calls | -7.7 % | 24 | 23 |
| steps | -7.0 % | 46 | 43.5 |
| mixing | -9.3 % | 12 | 12 |
| sha256 | -7.3 % | 22 | 21 |
| decode | -4.1 % | 65 | 59 |
| objects | -2.9 % | 69.5 | 68 |
| loop | -9.5 % | 33 | 34 |

Times: middle of 10 rounds in turns, in milliseconds. Fewer instructions explain and do not decide; the replays do.

### By replay

`servoshell` built with a recorded profile, once as pinned and once with the trial of section 3 (branch `probe/2653-unchecked` of the fork), replayed in turns at positions 57, 89 and 100. A round counts if it began and ended with a load of 6 or less. The change is that of the page's script thread, each counted round:

| Position | Rounds | Instructions | Cycles |
| ---: | ---: | --- | --- |
| 57 | 2 | -1.7 %, -1.7 % | -10.0 %, -0.1 % |
| 89 | 2 | -6.2 %, -5.9 % | +5.8 %, +4.0 % |
| 100 | 1 | -4.4 % | +6.6 % |

- **Fewer instructions, and no gain that could be landed.** Cycles do not fall beyond the spread at 57, and rose at 89 and at 100.
- **Not decided whether the build's layout is the cause.** Each side was also built a second time with the code moved (`probe/2653-layout`, `probe/2653-unchecked-layout`), but that pair was not replayed: the machine was too busy to finish rounds. So this is one build a side, not the two that the issue asks for.
- Five rounds were planned. The series was stopped with these.

## 4. Proposal

**No checks at each step: not taken now.** It would need a check of every code block before it runs and `unsafe` reads that rest on it, and the replays show nothing that pays for that.

Four other ideas, none of them tried, in the order in which to take them. The sizes are shares of the instructions of one loop of ours, so they are upper limits for that loop and say nothing yet about a site.

| Order | Idea | Size | Why here |
| ---: | --- | --- | --- |
| 1 | **A short way for a method read on a string,** as for an object. | Up to 8.8 % of `decode` (the whole read, 338 of 3,823 million). | Small, and scripts that scramble their texts call string methods for every letter. |
| 2 | **`new` without a lookup by name for `prototype`,** and nothing to do for a class without fields. | Up to 6.4 % of `objects` (242 and 61 of 4,707 million). | Small, and every `new` of such a class gains. |
| 3 | **A shorter way for a cached read of a global.** | Up to about 5 % of `decode` (287 million with what it calls against j8's 84, of 3,823). | Small, and pages read globals all the time. |
| 4 | **Places that went megamorphic:** first count on the sites how many there are and how often they are reached afterwards. If many: let such a cache start again once. | Up to 19 % of `objects` (907 of 4,707 million, less what cached ones would cost). | The largest number, but the loop itself makes this case, and how often pages do is not known. Keeping the four entries would gain nothing here, as the fifth shape is not among them; and one new start suffices only because the loop has five rounds. |

Taking code from j8 is not proposed: none of the ideas needs it. Its license (BSD-3-Clause) would allow it with the notice. Its compiler library `jellygas` is AGPL-3.0: its source was not read or copied from, and it was not built.

## 5. Not checked

- One machine, and loops of our own; j8 was not run on any site's script, and could not run a page.
- The loops' times were taken on a busy machine without a recorded profile.
- The replays of the second pair of builds, and rounds 3 to 5 of the first.
- Memory and the collector were not compared.
- The sizes of the four further ideas are counts of instructions in one loop, not gains that were shown.

The tables: [`boa-j8/`](boa-j8/); the replays are `replays.tsv` (cycles, instructions and milliseconds of the script thread).
