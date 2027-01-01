<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The loop and the plain opcodes: how far an interpreter goes, and what a small compiler brings

- **Status:** measured; a recommendation. Nothing in the browser changes.
- **Date:** 30 December 2026
- **Issue:** [#561](https://github.com/preck-dev/project-sisu/issues/561). It takes up the largest cause without a step in [late-sites-again.md](../boa-swap/late-sites-again.md), and checks the decision of [after-switch.md](after-switch.md).
- **Tools and every figure:** [`heat/`](../../measurements/boa-speed/heat/README.md). Section 1 has the pin `7d0bee8d`, sections 2 and 3 the pin before it, `52c01cd1`, whose visits summed to 148.2 s. The pin of `dev` since then, `ef9bd58b`, is in none of them

**In short.**

- **Recommendation: still no compiler. The interpreter first, and there the reads and writes of properties and of outer variables.** They are 14.9 of the 34.0 s; going from one opcode to the next, which only a compiler takes away, is 6.7 s.
- **Boa runs scripts about as fast as SpiderMonkey without its compilers:** 54.2 ± 1.8 against 57.6 ± 8.0 s at the 12 sites, and 39.0 ± 0.8 against 39.2 ± 0.3 s without position 14, where the visits differ most. With its compilers SpiderMonkey needs 8.6 s, and 7.9 without 14.
- **So a plain interpreter written in C++ is no longer ahead of Boa's.** With reading, built-ins and collections, Boa's whole script work is 63 s behind SpiderMonkey's. **Without position 14,** where the full SpiderMonkey's visits end before the long script, it is 46.0 s: an interpreter like SpiderMonkey's plainest one closes 15.1 s, its generated interpreter with inline caches 18.5 s, and its compilers 12.3 s (shares measured, section 1). With 14 the three are 14, about 32 and about 17 s; there the part of 14 stays calculated.
- **Nearly all of the time is in very little code.** The hottest 1 % of the functions have 92 % of this time at position 14, 65 % at 57, 98 % at 89 and 96 % at 95. So a compiler would have little to compile. That is not what speaks against it.
- **What speaks against it is the price:** the ban on new machine code in page processes would rest on one more process of ours, and a wrong check in the compiled code is a fault of memory safety that a page can reach. For that it would bring at most 24.5 of the 148.2 s, and nothing to anybody before the lockdown is on in the download.

## 1. SpiderMonkey without its compilers at the same 12 sites

Three quiet visits of each site with each engine, in turns, on 30 December. Seconds until the page can be used, summed over the 12 sites, with the standard error:

| | Boa, ordinary build | Boa with a recorded profile | SpiderMonkey without its compilers | SpiderMonkey |
| --- | ---: | ---: | ---: | ---: |
| Until usable | 161.0 ± 2.9 | 142.5 ± 3.2 | 147.5 ± 11.5 | 94.2 ± 7.9 |
| **Running scripts** | **54.2 ± 1.8** | 53.9 ± 2.3 | **57.6 ± 8.0** | **8.6 ± 0.2** |
| Built-ins | 11.8 ± 0.2 | 3.9 ± 0.1 | 1.8 ± 0.1 | 0.8 ± 0.0 |
| Reading scripts | 10.9 ± 0.2 | 9.1 ± 0.1 | 7.1 ± 0.2 | 6.9 ± 0.1 |
| Collections | 5.6 ± 0.1 | 4.9 ± 0.1 | 2.0 ± 0.1 | 1.3 ± 0.0 |
| Making machine code | - | - | - | 1.4 ± 0.0 |
| **All script work (the five rows above)** | **82.4 ± 2.0** | **71.8 ± 2.4** | **68.4 ± 8.3** | **19.0 ± 0.3** |
| The same without position 14 | 63.4 ± 1.2 | 53.6 ± 1.0 | 48.2 ± 0.4 | 17.4 ± 0.2 |
| Running scripts without position 14 | 39.0 ± 0.8 | 38.4 ± 0.8 | 39.2 ± 0.3 | 7.9 ± 0.2 |

- **Both columns of Boa are the pin `7d0bee8d`,** optimised, without and with a recorded profile ([#751](https://github.com/preck-dev/project-sisu/issues/751)). Between these two read only the sums: the profile moves work of the built-ins into the running of scripts.
- **Position 14 makes the large error.** It does one of two amounts of work: SpiderMonkey without its compilers ran scripts for 26.8, 25.9 and 2.4 s there, Boa for 18.4, 13.4 and 13.5 s. For a fixed 40 s Boa computed 23.9 s and SpiderMonkey without its compilers 29.5, so there Boa is ahead ([late-sites-again.md](../boa-swap/late-sites-again.md#the-same-work-counted-for-40-seconds)).
- **The full SpiderMonkey's visits of 14 do not hold the long script at all:** the page counted as usable before it, after 1.8 to 2.1 s of computing, against 5.5 s in the fixed 40 s. The third visit without compilers is the same case (3.9 s against 29.5). So the part of 14 in the sums compares different work, and the rows without 14 are the safer ones.
- **It is level in the sum and not at each site.** Boa is faster at 28 (6.2 against 9.9 s) and slower at 100 (8.4 against 6.7) and 63 (2.1 against 0.8).
- **The rounds of the same morning beside another job** (pin `52c01cd1`) say the same of running scripts: 50.2 ± 1.6 against 55.6 ± 3.2 s, and 35.4 ± 0.7 against 34.9 ± 0.9 without position 14.
- **One of the 144 visits is left out:** SpiderMonkey without its compilers at 95, round 2, never became usable.

### How much is for an interpreter, and how much only for a compiler

Boa's script work is 63.4 s behind SpiderMonkey's (82.4 and 19.0):

| Step | Without position 14, seconds | Share | All 12 sites, seconds |
| --- | ---: | ---: | ---: |
| To SpiderMonkey without its compilers: reading, built-ins, collections. In running scripts there is nothing left to win here | 15.1 ± 1.2 | 33 % | 14.1 ± 8.6 |
| To its generated interpreter with inline caches | 18.5 | 40 % | about 32, partly calculated |
| To its compilers | 12.3 | 27 % | about 17, partly calculated |
| **Together** | **46.0** | | **63.4** |

**The last two steps were visited on the same day,** in a second series about two hours after the first: the same program and sites, three quiet visits each, 144 in all, none left out. Seconds, without position 14:

| | SpiderMonkey without its compilers | with its generated interpreter and inline caches | with its simple compiler | with all compilers |
| --- | ---: | ---: | ---: | ---: |
| Until usable | 131.5 ± 4.1 | 101.3 ± 2.6 | 103.4 ± 4.0 | 89.2 ± 2.4 |
| Running scripts | 41.5 ± 0.5 | 22.5 ± 1.2 | 12.4 ± 0.2 | 8.6 ± 0.2 |
| Making machine code | - | 0.4 ± 0.0 | 0.7 ± 0.0 | 1.5 ± 0.0 |
| **All script work** | **51.1 ± 0.5** | **31.8 ± 1.2** | **21.7 ± 0.2** | **18.9 ± 0.2** |
| Won by this step | | 19.3 ± 1.3 | 10.1 ± 1.2 | 2.8 ± 0.3 |

- **So of SpiderMonkey's way from its plainest interpreter to all compilers, 60 % are inline caches and 40 % compilers** (19.3 and 12.9 of 32.2 s), and most of the compilers' part is the simple one. In the three rounds the inline caches had 60, 55 and 65 %.
- **How the first table comes from it:** the way was 30.8 s in the first series and 32.2 s in this one, because both ends were 6 to 9 % slower. The first table divides its own 30.8 s by the shares of this one.
- **The earlier estimate was too kind to the inline caches.** It took the shares of 28 December at nine sites (70 to 30) and gave about 22 and about 9 s without 14, about 35 and about 15 s with it.
- **Position 14 cannot be divided by visits.** With the generated interpreter all three ended before the long script (1.9 to 2.0 s of script work). In the plainest setting one visit held it and two held little or none of it (27.4, 3.2 and 7.2 s). The plain sums over 12 sites, 30.0 ± 7.6 and 12.6 ± 1.4 s, therefore compare different work. In the last column of the first table the 18.6 s of 14 are divided by the replays of 28 December, which hold the whole script: 17.9, 7.6 and 3.7 s ([after-switch.md](after-switch.md#the-whole-script-without-a-network)).
- **Position 56 makes most of the error:** 4.7, 6.2 and 2.1 s with the generated interpreter. Without it too, the steps are 18.6 and 10.2 s.
- **Until the page can be used,** the inline caches bring 30.2 ± 4.8 s and all compilers together 12.1 ± 3.6. The simple compiler alone shows no gain there (-2.1 ± 4.8): at 94, which mostly waits, single visits took 10 to 29 s.
- **The recorded profile has already taken 10.6 of the first 14.1 s,** and the workflow that builds releases uses one.
- **The middle row needs no compiler in principle, but it is not proven for Boa.** SpiderMonkey makes that interpreter as machine code at run time. V8 gets as far without making any ([after-switch.md, section 3](after-switch.md#3-what-the-interpreter-can-still-win)), with handlers that its own compiler makes at the build. How near a loop written in Rust comes is open.

## 2. Which opcodes, and how hot

"The loop and the plain opcodes" is what is left of running scripts without calls, added properties, long ways and built-ins: 34.0 of the 51.9 s.

### By kind of opcode

Seconds of the page's thread. "12 sites" is the sum of the quiet visits of 30 December until the page can be used, and so is 95; 14, 57 and 89 are whole replays, because the human checks at 57 and 89 run on after the page counts as usable.

| | 12 sites | 14 | 57 | 89 | 95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Properties and elements | 9.0 | 3.8 | 1.4 | 2.1 | 0.5 |
| **From one opcode to the next** | **6.7** | **1.8** | **1.8** | **5.2** | **0.5** |
| Numbers, tests, jumps, moves | 6.2 | 1.2 | 2.4 | 6.7 | 0.5 |
| Variables of outer functions | 5.9 | 1.7 | 1.6 | 1.1 | 0.6 |
| Arguments, returns and the like | 4.0 | 0.7 | 0.6 | 0.5 | 0.1 |
| Arrays, objects, functions made | 2.2 | 0.6 | 0.5 | 0.2 | 0.1 |
| **All** | **34.0** | **9.7** | **8.3** | **15.7** | **2.3** |

### The largest opcodes

Seconds at the 12 sites, and what one run of the opcode costs in nanoseconds, with an equal share of the way to the next opcode. "-": not among the 28 opcodes with the most time there.

| Opcode | 12 sites, s | Share of the 34.0 s | ns at 14 | 57 | 89 | 95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `GetName` (a variable of an outer function) | 4.3 | 12.7 % | 9.7 | 20.2 | 15.5 | 10.8 |
| `GetPropertyByValue` (`a[i]`) | 3.1 | 9.1 % | 11.2 | 13.9 | 7.6 | 12.4 |
| `GetPropertyByName` (`a.b`) | 3.0 | 8.8 % | 11.2 | 20.0 | 7.0 | 15.1 |
| `IteratorNext` | 1.6 | 4.8 % | 571 | - | 747 | 641 |
| `SetPropertyByName` | 0.9 | 2.7 % | 13.9 | - | 14.5 | 61.0 |
| `GetNameGlobal` | 0.9 | 2.6 % | - | 48.9 | - | 24.6 |
| `Add` | 0.8 | 2.3 % | 57.8 | 12.6 | 5.7 | 13.0 |
| `Move`, for comparison: it only copies a register | 0.7 | 2.1 % | 3.0 | 6.0 | 3.4 | 4.3 |

- **Three opcodes that read are 10.4 of the 34.0 s.** One of them costs two to five times a `Move`.
- **After them it is flat:** no other opcode has 5 %.
- **At 89, a human check, it is numbers instead:** `^`, `|`, `<<` and moves cost about 3 ns each, and 1.4 ns of that is the way to the next opcode. That way is what an interpreter cannot take away.
- **The prices at 14 are good to about a tenth:** the times are of runs with less work, and the two counts differ by 9 % (1,349 and 1,477 million opcodes), so `GetName` costs 9.7 or 8.8 ns.

### How hot the functions are

Share of the time of the loop and the plain opcodes, and in brackets the share of the functions that ran:

| | 14 | 57 | 89 | 95 |
| --- | ---: | ---: | ---: | ---: |
| In functions called more than 100 times | 98 % (9 %) | 86 % (45 %) | 99 % (7 %) | 76 % (7 %) |
| Called more than 1,000 times | 95 % (3 %) | 85 % (33 %) | 73 % (2 %) | 66 % (2 %) |
| **In the hottest 1 % of the functions** | **92 %** | **65 %** | **98 %** | **96 %** |
| These are, functions | 226 | 14 | 164 | 83 |
| Their bytecode | 456 kB | 64 kB | 1,014 kB | 462 kB |
| Spent after the function had 100 calls and rounds of loops behind it | 98 % | 99.7 % | 99 % | 98 % |

- **Calls alone do not find the hot code at 89 and 95.** A quarter to a third of the time is in functions called 1,000 times or less that loop for long. Whoever builds a compiler one day has to count the rounds of loops too, and to enter compiled code in the middle of a loop.
- **A second count of each site gives the same shares** to within 2 points.

- **The time of one function is an estimate:** each opcode has one price for the whole visit, its time by its count.
- 95 never comes to rest in a replay, so its counts are those of the first 20 s of a replay, and its times those of the visits.

## 3. What a small compiler would bring, and what it costs

**By our own profile: at most 24.5 of the 148.2 s at the 12 sites,** 7.7 of them at 14. With inline caches in the machine code it is 27.1 s. This is calculated, and kindly: the loop, the handlers and the calls (33.6 s of the samples) at 1 / 3.7 of their time, the speed of the note's experiment. That experiment had simple loops and no real calls. The time that compiling takes is not taken off.

**Over whole replays** the page's thread would be 1.6 times faster at 14 and 1.8 times at 57 and 89, calculated in the same way.

**SpiderMonkey's own compilers bring less once the interpreter is good:** 12.3 s without position 14 for all of them together, about 17 with it (section 1). The 24.5 s are higher because a compiler on today's Boa would also win what a better interpreter wins. **At the human checks, over whole replays, it is different:** there the compilers are 75 to 86 % of the distance (section 4).

**What it costs,** as [weighed-again.md, section 4](weighed-again.md#4-what-each-means-for-the-ban-on-new-machine-code) and [after-switch.md, section 4](after-switch.md#4-the-two-ways-and-the-ban-on-new-machine-code) name it:

- **The ban itself stays on in the page's process.** It gets one piece of memory mapped to read and execute before its lockdown, and never a way to write to it.
- **But the ban then rests on the compiler too,** a process of its own for each page process. Whoever takes it over by the opcodes that he sends has any machine code in that one page process, which is just what the ban refuses.
- **A wrong check in a piece of compiled code needs no takeover:** it is a fault of memory safety that a plain page can reach. The design calls this the largest new risk of the whole way.
- **The work:** 6,000 to 10,000 lines for x86-64, 1,000 to 1,500 in the lockdown, a third more for aarch64, and an audit of its own before any code goes into the arena.
- **Nobody would gain yet.** Page processes and their lockdown are off in the download, and with one process the compiler has to stay off.

## 4. Recommendation

**The decision of [after-switch.md](after-switch.md) stays: no compiler now, the interpreter first.** It names three conditions that must all hold before a compiler is decided again. Two do not:

| Condition | Now |
| --- | --- |
| 1. Content processes with their lockdown, audited, are the default in the download | **No.** They are off |
| 2. Boa is within 1.5 times of V8 without compilers at 14, 26 and 57, or two topics in a row brought less than 3 % at each of 14, 26, 57 and 89 | **No.** At 14 it is 2.6 times in the runs with less work (18.6 against 7.1 s) and 3.1 in those with more (21.7 s, [shorter-step.md](../../measurements/boa-speed/shorter-step.md)); which of the two V8's 7.1 s were is not known. At 57 it is 1.6 times (13.9 against 8.5); 26 was not replayed again for this. The last three pins each brought over 3 % of the instructions somewhere: `52c01cd1` 4.0 % at 14 (in the runs with less work and in those with more) and 10.9 % at 89, `7d0bee8d` 3.7 % at 89, and the change that `ef9bd58b` brings 4.0 % at 26 ([appends.md](../boa-swap/appends.md), measured without the rest of that pin) |
| 3. A site is over 3 s behind SpiderMonkey, more than half of it because of the compilers | **Yes, at the human checks:** 11.9 s behind at 57 and 19.7 at 89, of which the compilers are 75 and 86 %. At 14 they are 26 % of 14.9 s |

Boa's times are replays of 30 December with `52c01cd1`. Those of V8 and SpiderMonkey are of 27 and 28 December ([after-switch.md](after-switch.md)), on the same recordings and the same machine.

**What the quiet visits add:** the reason for "the interpreter first" has changed, the order has not. On 28 December half of the distance was there against SpiderMonkey's plainest interpreter already (of the whole script thread; here it is the script work alone). Now that is between a fifth and a third, and in running scripts nothing. The largest part, 18.5 of 46.0 s without position 14 (about 32 of 63 with it), is what inline caches and better handlers bring, and that needs no new machine code in a page process. The compilers are the smaller part, 12.3 s (with 14 about 17), and the only one that touches the ban. That is more than was first calculated here, but it changes neither the order nor the two conditions that do not hold.

**If the topics below bring little, condition 2 is met by its second half,** and then the compiler is decided again, once the lockdown is on.

**What to do in the interpreter, in this order:**

1. **Reads that the cache answers, and variables of outer functions:** `GetName`, `GetPropertyByName`, `GetPropertyByValue`, 10.4 s. This is topic 3 of after-switch.md, with its rules for the collector.
2. **`IteratorNext`,** 1.6 s, at 570 to 750 ns each. Most of it is `for`-`in` loops, which copy the names of the object and of its prototypes; array patterns are next to nothing ([counted for #2426](../v8-blood.md#counted-afterwards-ideas-1-and-2)).

If the three reads cost half, that is about 5 of the 148.2 s. That is a goal and no forecast.
