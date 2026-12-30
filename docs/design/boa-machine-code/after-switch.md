<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# How the slowest sites get faster after the switch: the decision

- **Status:** a recommendation. No compiler is built. The answers of the second review are at the end of section 5.
- **Date:** 28 December 2026
- **Issue:** [#2215](https://github.com/preck-dev/project-sisu/issues/2215). It takes up the question that [weighed-again.md](weighed-again.md) (#2110) left for after the switch, and continues [boa-machine-code.md](../boa-machine-code.md), called "the note" below.
- **Tools and every figure:** [`after-switch/`](after-switch/README.md)
- **Checked again on 30 December:** the decision stays. Boa now runs scripts about as fast as SpiderMonkey's interpreter in C++, so the first step of section 1 has shrunk from half of the distance to between a fifth and a third ([loop-and-opcodes.md](loop-and-opcodes.md))

**In short.**

- **Recommendation: no compiler, also not after the switch, until the interpreter is near V8's.** The machine code that the slowest sites need is the interpreter's own, made when the browser is built. It needs no new process, and the ban on new machine code stays whole.
- **On the ten slowest sites the compilers are not what is missing most.** Of the distance to SpiderMonkey until a page can be used, half is there against SpiderMonkey's plainest interpreter already. More than a third is its better interpreter with inline caches. Its compilers make up about a tenth of the wait, and 15 % of the script's time.
- **A simple compiler on today's Boa would bring 1.1 to 1.6 times on these ten sites,** 1.25 in the middle, for the script's time until the page can be used.
- **The interpreter has more room.** V8 without any compiler needs 7 s for the script of the slowest site, position 14, where Boa needs 24.
- **The human checks are the exception, and the list of the ten does not show them.** At positions 57 and 89 a simple compiler is half of the distance, and all compilers three quarters. That is the case for one later, and section 5 says when.
- **First step, tried: a few more opcodes within the loop of the machine.** It takes 11 % off the instructions of the human check at 89 and about 1 % at 14, 57 and 100. It is small, and it is not what will help position 14: that is the second topic, calls.

## 1. Where the distance comes from

Ten of the eleven sites with the longest delay on Boa in the quiet run of the 100 sites on 28 December ([`quiet-run.tsv`](after-switch/results/quiet-run.tsv)). 40 is missing: its delay is tenth, 0.1 s longer than that of 80, but only since it was visited again, after these ten had been chosen. Each was visited three times with Boa and with SpiderMonkey, whose compilers were switched off one by one. Seconds until the page can be used, medians:

| Position | Boa | SpiderMonkey, interpreter in C++ only | with its generated interpreter and inline caches | with its simple compiler | with all compilers |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 14 | 5.4 | 4.6 | 3.7 | 4.3 | 4.0 |
| 22 | 2.9 | 2.5 | 2.6 | 2.4 | 2.5 |
| 26 | 6.6 | 7.9 | 6.9 | 1.0 | 1.1 |
| 28 | 21.9 | 18.5 | 13.6 | 11.7 | 10.8 |
| 36 | 12.6 | 12.4 | 5.2 | 4.4 | 4.2 |
| 63 | 9.8 | 4.1 | 3.7 | 3.9 | 3.7 |
| 78 | 14.3 | 4.8 | 4.1 | 4.4 | 3.9 |
| 80 | 11.4 | 10.0 | 5.2 | 3.4 | 6.6 |
| 95 | 13.0 | 11.4 | 9.6 | 9.9 | 9.4 |
| 100 | 17.9 | 10.2 | 7.8 | 6.0 | 5.6 |

The same as steps, summed over the nine sites without 26:

| Step | Time until usable | Script thread until then |
| --- | ---: | ---: |
| Boa to SpiderMonkey's interpreter in C++ | 30.7 s, **52 %** | 28.1 s, **50 %** |
| to its generated interpreter with inline caches | 23.0 s, **39 %** | 19.4 s, **35 %** |
| to its simple compiler | 5.1 s, **9 %** | 5.4 s, **10 %** |
| to all compilers | -0.3 s | 2.8 s, 5 % |

- **26 is left out of the sum** because SpiderMonkey with its compilers counts as usable there on a page that still loads ([boa-sites.md, section 7](../../measurements/boa-sites.md#7-the-fourth-run)). With it the steps are 46, 37, 17 and -1 %.
- **Three visits are few.** At 14 Boa needed 5.3, 5.4 and 21.4 s, and in the quiet run 29 s: its long script sometimes starts before the page has loaded and sometimes after. So the table shows too little of 14, and the replays below show it whole. At 80 the last two columns are chance. Five sites make most of the sums: 28, 36, 63, 78 and 100. At each of them all three visits with Boa took longer than the middle one with SpiderMonkey's generated interpreter.
- **"Usable" follows the page's load event,** because the driver waits for it. What the page does afterwards is not in the table. **So the human checks at 57 and 64 are not among the ten:** their box counts as usable after a second, and the check runs on behind it. The next table has them.

### The whole script, without a network

Replays of recorded visits, seconds of the busiest script thread, medians of two or three runs:

| | 14 | 26 | 57, a human check | 89, a human check | 22 | 77 | 78 | 100 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Boa** | 24.7 | 11.1 | 13.1 | 25.4 | 7.0 | 5.7 | 8.8 | 14.1 |
| SpiderMonkey, interpreter in C++ only | 17.9 | 11.6 | 17.4 | 32.9 | 4.3 | 3.0 | 4.3 | 7.3 |
| with its generated interpreter and inline caches | 7.6 | 5.4 | 10.9 | 19.9 | 3.2 | 2.0 | 4.1 | 4.7 |
| with its simple compiler | 5.3 | 2.9 | 4.9 | 8.5 | 2.9 | 1.0 | 3.8 | 3.1 |
| with all compilers | 3.7 | 2.0 | 2.0 | 3.0 | 2.5 | 0.9 | 3.8 | 2.4 |
| V8 without compilers | 7.1 |  |  | 4.7 |  |  |  | 3.5 |
| with its simple compiler | 5.2 |  |  | 3.0 |  |  |  | 3.0 |
| with all compilers | 2.9 |  |  | 1.4 |  |  |  | 2.5 |

- **Over the whole visit the compilers count for more.** Summed over these eight, Boa's own part is 12 %, the generated interpreter 46 % and the compilers 42 %. Without the two human checks it is 41, 38 and 21 %.
- **At the two human checks the simple compiler is half of the distance** (6.0 of 11.1 s at 57, 11.4 of 22.4 s at 89), and all compilers are three quarters or more (8.9 and 16.9 s). At 14 it is a ninth.
- **The issue says that about two thirds of the distance at 14 are SpiderMonkey's compilers.** That holds only if one counts its generated interpreter, which also makes machine code at run time, as one of them. Taken apart, that interpreter is half of the distance, and the compilers are a fifth.
- **V8's rows are another browser.** At 14 it spends the same time as Boa on parsing (1.1 and 1.2 s) and on the page itself (0.9 s each), so the work is about the same. At 100 it missed more files of the recording than Boa. At 89 it runs a sixth of Boa's instructions even without compilers, so it probably does not run the same check: read nothing from V8 there.

## 2. What a simple compiler would bring

Samples of Boa's script thread until the page can be used, in the groups of the note, one visit for each site. "At the speed of the experiment" is 1 / 3.7 of the interpreter's time, as in #2110:

| Times shorter | 14 | 22 | 26 | 28 | 36 | 63 | 78 | 80 | 95 | 100 | Middle |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Loop, handlers and calls as machine code: a simple compiler** | 1.60 | 1.22 | 1.46 | 1.12 | 1.38 | 1.18 | 1.10 | 1.48 | 1.23 | 1.28 | **1.26** |
| **And inline caches** | 1.74 | 1.27 | 1.58 | 1.16 | 1.51 | 1.24 | 1.12 | 1.63 | 1.26 | 1.37 | **1.32** |
| And properties and environments: a limit and no estimate | 2.11 | 1.44 | 1.81 | 1.39 | 1.80 | 1.41 | 1.21 | 1.89 | 1.38 | 1.62 | 1.53 |

Over a whole replayed visit a simple compiler is worth 1.60 at 14, 1.44 at 26, **1.76 at 57 and 1.90 at 89**, and 1.32 at 100.

**What it does not touch** on these sites: reading and compiling scripts (37 % at 78, 22 % at 22, 16 % at 63), the collector (19 % at 78, 12 % at 100, about 9 % elsewhere), and the page's own work (at 28, 63 and 95).

## 3. What the interpreter can still win

| Seconds of script, whole visit | 14 | 26 | 57 |
| --- | ---: | ---: | ---: |
| Boa on 27 December (pin `b66d35d5`; 14 with `554f5a71`) | 26.0 | 15.1 | 18.4 |
| **Boa today** (`2e919639`) | **24.7** | **11.1** | **13.1** |
| V8 without compilers | 7.1 | 3.7 | 8.5 |
| **Room, times** | **3.5** | **3.0** | **1.5** |

26 today is the median of runs that are mostly of its shorter kind ([boa-speed-against-v8.md](../boa-speed-against-v8.md), "With the pin"); like for like it gained 13 %. V8's figures for 26 and 57, here and in the next table, are of 27 December, the same program.

Where the room is, seconds by kind of work (one profile each):

| | 14: Boa | V8 | 26: Boa | V8 | 57: Boa | V8 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Numbers, tests, jumps, moves | 4.5 | 1.0 | 2.2 | 1.4 | 4.2 | 3.6 |
| Calls and returns | 4.2 | 1.4 | 2.4 | 0.9 | 3.0 | 1.2 |
| Properties and elements | 6.5 | 2.8 | 1.7 | 0.6 | 1.9 | 1.8 |
| Variables of outer functions | 1.7 | 0.3 | 0.6 | 0.1 | 1.1 | 1.2 |
| Collector and memory | 3.0 | 0.2 | 1.4 | 0.1 | 1.0 | 0.1 |
| Texts and built-ins | 1.7 | 0.2 | 1.1 | 0.1 | 0.9 | 0.1 |
| The rest | 2.4 | 2.2 | 1.6 | 0.9 | 0.8 | 0.6 |

- **The interpreter's topics have not run dry.** #2110 made that the first condition for a compiler: two topics in a row under 3 % on every slow site. The last ones brought 25 % at 57 and 13 % at 26 together (#2167 to #2169), and the newest pin 6 % of the instructions at 14 (#2086).
- **V8 without compilers is as fast as SpiderMonkey's generated interpreter or faster:** 7.1 and 7.6 s at 14, 3.7 and 5.4 at 26, 8.5 and 10.9 at 57. It makes no machine code at run time. So the second step of section 1 can be had, in principle, from code that is in the program already. **How near a loop written in Rust gets to it is open:** V8's handlers are made by its own optimising compiler at the build, and its values, calls and collector are built for them.

### The first step, tried

About fifty opcodes run within the loop of the machine; every other one leaves it, calls a handler and finds the frame again. `>>>`, `~` and the comparisons that give a value are not among the fifty, and a whole number above 2^31 is stored as a double, which sends `<<`, `|` and the others to the slow way. The human check at 89 is made of these.

A trial of 50 lines in the fork puts them into the loop (`numbers`), and in a second form also the reads by name that the inline cache answers (`names`). Replays, medians against the same build without the change:

| | Runs of each | Instructions: `numbers` | `names` | Time: `numbers` | `names` |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 89 | 3, 3, 3 | 359.2 to 320.4 (-10.8 %) | 359.2 to 327.5 (-8.8 %) | 28.3 to 25.1 (-11.3 %) | 28.3 to 24.3 (-14.1 %) |
| 14 | 8, 8, 8 | 254.0 to 251.2 (-1.1 %) | 254.0 to 250.8 (-1.2 %) | 23.9 to 24.1 (+0.8 %) | 23.9 to 24.2 (+1.2 %) |
| 57 | 3, 3, 3 | 121.2 to 119.8 (-1.1 %) | 121.2 to 120.1 (-0.9 %) | 13.2 to 13.0 (-1.7 %) | 13.2 to 13.3 (+0.8 %) |
| 100 | 3, 3, 3 | 88.7 to 88.4 (-0.4 %) | 88.7 to 87.4 (-1.5 %) | 13.2 to 13.1 (-1.0 %) | 13.2 to 13.7 (+3.5 %) |

- **`numbers` is worth it for one site:** 11 % of the instructions at 89. **How much time that saves is open:** the build of the visits, with the same fork and the same 359.2 billion instructions, took 25.4 s there, the trial's build without the change 28.3 s and `numbers` 25.1 s. So two builds without the change differ by as much as the change seems to bring. At 14, 57 and 100 it is about 1 % of the instructions or less, and the time does not differ from chance. 26 was not tried.
- **`names` is not worth it in this form:** no better than `numbers` anywhere beyond chance, and 2 % more instructions at 89. A hit in the cache has to become cheaper first (topic 3 below).
- The programs ran in turns, but the runs of `names` at 57 and 89, and three of its eight at 14, came after the others: compare their instructions and not their time. At 14 the instructions differ from run to run: 250.7 to 258.5 billion in the eleven runs of the two builds without the change, 239.3 to 258.2 in the sixteen with it. So 1 % is within chance there.

The fork's 1,609 engine tests pass with both. Test262 was not run: this was a trial to measure.

## 4. The two ways, and the ban on new machine code

Nothing of #2110's steps has become wrong. This is what has changed since, and what it means.

### A compiler in a process of its own

| Step of #2110 | What is new | What it means |
| --- | --- | --- |
| Before all | **Content processes and their lockdown are off in the download** ([download.md](../boa-swap/download.md), section 2), and stay off until the lockdown has been audited | With one process there is no ban to keep and no wall round the page. The compiler would have to be off there, so **no person who downloads the browser would gain anything until then** |
| 1 and 2: the arena, and a process that lives long | The compiler for `WebAssembly` ([check 68](../process-broker/1990-compiler.md)) shows that the first process can start one, limit it and end it. It ends after one module, shares no memory, and has 60 s of processor time | Its start and its channel can be used. The arena, the long life and the many messages are new, and so is every rule for them |
| 5: code is called at an address | On Windows a view can be mapped with every place in it refused as a target of Control Flow Guard (`FILE_MAP_TARGETS_INVALID`) [1]. To allow single places later, a process needs the section's handle [2], which the note wants closed after the start | **One fixed entrance, allowed at the start, through which all code is called.** The handle is closed after the start, as the note wants. Keeping it open, so that the first process could allow places later, is ruled out by the rule below this table. Not tried. **No build setting of ours turns Control Flow Guard on today,** so it protects none of our calls yet |
| 6: a wrong check in the code | Microsoft's newest count: people who had Edge's Enhanced Security Mode on were safe from 55 % of the faults in Chromium that are known to have been used in attacks since February 2022 [3]. The mode switches V8's compilers off, and also turns on the ban on new machine code (ACG) and the shadow stack (CET) | The figure is for the three together, and the source does not take them apart. So it says what a missing compiler **and** the ban are worth, and not what a simple compiler would cost. **Who has what today:** the download is SpiderMonkey with its compilers and without the lockdown, so it has neither the ban nor a missing compiler. The first download on Boa will have no compiler for scripts, but no ban either while the lockdown is off. Only content processes on Boa with their lockdown on have both, and that has to be switched on today |

**The rule for any compiler process: after the lockdown no other process changes the content process's mappings, its protections or its call targets.** Only the contents of the arena change, and the arena is mapped before the lockdown. Edge once had its compiler in a process of its own, under the same ban. Project Zero studied it in 2018, found several faults in that process, and expects similar ones in any design of this kind [6].

What an attacker gains is as #2110 has it, step by step: by taking over the compiler, any machine code in that one content process; and by a fault in one piece of code, without taking anything over, a fault of memory safety that a page can reach.

### Machine code made when the browser is built

#2110 weighed this for libraries, and that stays a no. For the interpreter it said "no new machinery". Two things are clearer now:

- **There is more to win than with the compilers, except at the human checks:** the first two steps of section 1.
- **Others have shown how far it goes.** V8's `--jitless` has its handlers and built-ins in the signed program, and its inline caches are data. A research build of SpiderMonkey does it with SpiderMonkey's own pieces: its generated interpreter and 1,757 pieces for inline caches, 549 kB, are made at the build. The pieces were collected from 24 sites and cover most of what eight other sites run [4]. It is not in Firefox, and its speed is given for benchmarks only.

| Step | What changes for the ban | What an attacker gains |
| --- | --- | --- |
| 1. More opcodes, calls and cache hits in Boa's loop, in Rust | Nothing. No new process, no permission, no executable memory | Nothing from a takeover. The loop has `unsafe` reads of registers today, and each new opcode in it adds some: a wrong one is a fault that a page can reach. **Calls and cache hits also change what keeps an object alive,** so they need a review of the collector too. Nothing fuzzes the engine on a schedule today, only the bridge to `WebAssembly` ([fuzzing.md](../boa-swap/fuzzing.md)). What each topic has to keep and to pass is in section 5 |
| 2. Handlers that call each other directly instead of a loop | Nothing | The same. Rust has this only as an unfinished feature, planned to be stable in 2027 [5]: not now |
| 3. Handlers or cache pieces in assembler, if ever | Nothing: they are in the signed program | A wrong piece is row 6 of the other way, without the compiler that can be taken over. Not proposed |

**So the way that is worth more on these sites is also the one that leaves the ban alone.**

## 5. Recommendation

**The interpreter, as machine code made at the build. No arena and no compiler process now.** In this order, each a topic of the fork, measured by replay and kept if one of 14, 26, 57 and 89 loses 3 % of its instructions and none takes longer beyond chance:

| | Topic | What it can reach | Size (an estimate) |
| --- | --- | --- | --- |
| **1** | **The rest of the number opcodes in the loop: `>>>`, `~`, comparisons, whole numbers stored as doubles** | Measured: 11 % of the instructions at 89, about 1 % at 14, 57 and 100; the time is open | 50 lines and their tests, **one pull request** |
| 2 | Calls and returns in the loop, with a frame that borrows what the function holds instead of counting references | "Call" and "Return" are 22 to 30 % of the time at 14, 26 and 57, with the built-ins they call. V8 spends 33 to 41 % of Boa's time on calls | 500 to 1,000 lines, two or three pull requests |
| 3 | Inline caches that answer by comparing addresses, without borrowing and without a weak reference taken up | Reads and writes by name are 10 % at 14 and 89 and 11 % at 100 | 300 to 800 lines, two pull requests |
| 4 | Not the interpreter, but much of the time at 78, and some at 63: functions parsed and compiled at their first call, and the young collections of a page that loads | At 78, until the page can be used: 22 % for functions compiled at their first call, with all that this calls, and 18 % for young collections ([`at-78.txt`](after-switch/results/at-78.txt)). The 37 % and 19 % of section 2 are all reading and compiling, and the whole collector | To be looked into first |

**What topics 1 to 3 have to keep, and what each runs before it is merged:**

| | The rule | Review | Checks |
| --- | --- | --- | --- |
| **1** | The results stay the same, also for -0, NaN, 2^31, 2^32 and objects with a `valueOf`. Nothing changes in what is kept alive | Of the `unsafe` code | Test262 with no new failure against the pin; the fork's fuzz target `vm-implied` for a night on the topic's head |
| 2 | What a frame borrows can be reached from a root that the collector follows, wherever a collection or a slice of one can run: also while a generator or an async function is put aside, and when a getter or a proxy runs script in the middle of a call | Of the `unsafe` code **and of the collector** | As topic 1, and the engine's tests with a collection at every allocation and again with collections in slices; `vm-implied` with a collection at every allocation too |
| 3 | **The collector clears an entry whose shape has died, before that memory can be used again.** The other safe way, an entry that keeps its shape alive, is simpler, but could keep objects of closed pages alive with it. It is the way back if the clearing costs too much | As topic 2 | As topic 2, and a test that lets a cached shape die, has its address used by another shape, and runs the same place again: it must miss |

**Topic 2, as tried (29 December 2026).** A call of a script function costs Boa about 1,100 instructions more than the same code written in place. Frames that borrow their code, realm, script and environments instead of counting them save about 40 of these; a spike of it (fork branch `spike/lean-call-2245`) made calls 1 to 6 % slower, because the larger frame is then copied instead of built in place, and replays of 14 and 26 showed no gain in time. At position 26, 5 % needs 127 instructions less for every call. The frame struct as a whole is about 250 of the 1,100; only a frame without a struct, written in place on the value stack, could win most of that, and it is one large change of every user of `CallFrame` and of the collector's rules, not a series of small steps. Three quarters of a call are the protocol around the frame: 12 more opcodes to dispatch, values pushed and popped with a count each, the generic call path. The next step for calls is there, without `unsafe`: fewer opcodes for passing the result and for returning (an estimated 3 to 4 % at 26), then `this` and the reads that the cache answers within the loop. The step by step table is in section 1 of `spike-2245/README.md` on that branch.

That next step is fork pull request 199, and it meets the rule of this section: 3 % fewer instructions at 26 and 57, and no more time beyond the spread of the runs. Script thread, medians of replays of the browser at `72e9cc0f2` with Boa exchanged, `7675faca53` (three runs) against `64474164ca`, which adds pull request 199 (six runs):

| Position | Instructions, billions | | Seconds | |
| ---: | ---: | ---: | ---: | ---: |
| 14 | 253.6 to 250.8 | -1.1 % | 25.8 to 24.6 | -4.5 % |
| 26 | 111.8 to 108.0 | **-3.4 %** | 10.0 to 9.5 | -5.7 % |
| 57 | 120.6 to 115.2 | **-4.5 %** | 13.3 to 12.8 | -3.9 % |
| 89 | 335.0 to 334.4 | -0.2 % | 26.6 to 27.5 | +3.3 % |

- **The times spread by several per cent,** so those at 14, 26 and 57 say "no more time" and not that time was gained.
- **A small loss of time at 89 is not ruled out.** A second series of eight runs of each, in the order A B B A, gave medians of 27.12 and 27.10 s and means 0.8 % apart (standard error 2.4). All 25 runs of both series together give +1.8 % (standard error 1.9). One run before the change had 28 missing answers (series 2, round 44 in [`calls.md`](after-switch/results/calls.md), where its answers are empty); without it the figure is +2.6 %. That is within the noise, and the rule is taken as met.
- **With pull request 200 on top** (`31f981152`, cheaper reads that the cache answers; not merged when this was written), three runs: instructions 245.8, 106.5, 113.8 and 330.6 billion at 14, 26, 57 and 89, that is 1 to 2 % fewer than with 199 alone; seconds 24.0, 9.7, 13.0 and 27.3.
- Position 14 ran in one process with the three preferences of `-window`. Every run is in [`results/calls.md`](after-switch/results/calls.md).

Together about 1,000 to 2,000 lines, all in the fork, each step of use by itself. The note's compiler is 6,000 to 10,000 lines for x86-64 and the lockdown's part of 1,000 to 1,500, of use only at the end, and a third more for aarch64.

**What it should reach:** half of the way to V8 in section 3 would be about 16 s at 14, 7 s at 26 and 11 s at 57. That is a goal and no forecast.

**The compiler is decided again when all three hold:**

1. **Content processes with their lockdown are the default in the download,** and the lockdown has been audited. Before that nobody would have the compiler. That audit cannot cover the arena and the compiler process, which do not exist yet: they get their own, below.
2. **Boa is within 1.5 times of V8 without compilers at 14, 26 and 57,** or two topics in a row brought less than 3 % at each of 14, 26, 57 and 89.
3. **A site of the 100 is still over 3 s behind SpiderMonkey with all its compilers,** and those compilers, without the generated interpreter, are more than half of that distance. Two clocks count, and one is enough: the time until the page can be used, and the script thread's time over a whole replay. The second is there for the human checks, whose work runs on after the page counts as usable: by the first clock 57 is only 0.3 s behind in the quiet run of 28 December (0.5 and 0.8 s, [`quiet-run.tsv`](after-switch/results/quiet-run.tsv)), and 0.1 s in the one of 27 December (0.9 and 1.0 s, [boa-sites.md, section 7](../../measurements/boa-sites.md#7-the-fourth-run)). Of the sites taken apart here the condition holds at the two human checks only, by replay: 11.1 s behind at 57 and 22.4 s at 89, of which the compilers are 80 and 75 %. At 26 the visits say so too, but "usable" is not sound there, and its replay says 37 %. `distance.py` works it out.

Then it is the small compiler in a process of its own, in the steps of [#2110, section 5](weighed-again.md#5-recommendation), and the first (step a) is the arena without a compiler. For it:

- **Step a changes the lockdown, so it has an audit of its own,** of the arena and of the compiler process, before any code goes into the arena.
- **Each content process has one compiler process of its own,** never a shared one.
- **The rule of section 4 holds:** after the lockdown no other process changes the content process's mappings, protections or call targets. On Windows that means the one fixed entrance.

**What stays "never":** a compiler inside the content process.

**What the Senior was asked, and the answers** (second review, 28 December 2026):

1. *Do topics 1 to 3 need no more than the usual review of `unsafe` code?* Topic 1: yes. Topics 2 and 3: no, they need a review of the collector as well. The table of rules above follows from this.
2. *No arena before content processes and an audited lockdown are the default?* Yes, with the audit of step a and one compiler process for each content process.
3. *Is there a point that makes the compiler process a no for good?* No. What Edge's compiler process showed is a rule and not a no, and the third condition stays.

## 6. Seen beside it

- **The script thread runs every task that waits before it draws again.** While the pages loaded, up to 7 s of script (at 14) and 9 s (at 28) passed without a drawing. How much of that is one long task was not taken apart. A limit there would let a person see and use a page sooner without any faster script.
- **28 keeps the script thread busy after it can be used.** In a replay on Boa it used 108 s of the 120, two thirds of it in the browser's event loop and not in the script; V8's whole visit took 4 s. SpiderMonkey's build was not looked at.

**What was not done:** Windows; the pin with long collections in slices; memory; Test262 for the trial; the human check at 64. The visits ran on a shared machine at a load of 2 to 10, the engines in turns.

## Sources

Read on 28 December 2026.

1. Microsoft, "MapViewOfFile function": <https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-mapviewoffile>. The page of `MapViewOfFile2`, which maps into another process, does not name the flag.
2. `SetProcessValidCallTargetsForMappedView`, its arguments: <https://microsoft.github.io/windows-docs-rs/doc/windows/Win32/System/Memory/fn.SetProcessValidCallTargetsForMappedView.html>
3. Microsoft Edge, "Reducing the Opportunity for Exploitation with Edge Lockdown Mode", 13 November 2026: <https://microsoftedge.github.io/edgevr/posts/Lockdown-Mode/>
4. Justin Meimar, "AOT SpiderMonkey Part II: AmberMonkey", 25 November 2026: <https://justinmeimar.com/posts/11_25_2026_ambermonkey/>
5. Trifecta Tech, "Rust should have stable tail calls", 2026: <https://trifectatech.org/blog/tail-calls-project-goal/>
6. Ivan Fratric, Project Zero, "Bypassing Mitigations by Attacking JIT Server in Microsoft Edge", 10 May 2018: <https://googleprojectzero.blogspot.com/2018/05/bypassing-mitigations-by-attacking-jit.html>
