<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What a call costs, and which of its steps could go

- **Status:** measured with a trial; a safe form of part of the step of section 5 was built on 1 January 2027 and is **not** landed (section 6). Taken apart on the same day: **the step is not worth building** (section 7)
- **Date:** 31 December 2026; the sites (section 4) in the night to 1 January 2027
- **Issue:** [#561](https://github.com/preck-dev/project-sisu/issues/561). It follows [#2245](https://github.com/preck-dev/project-sisu/issues/2245) (a trial of frames that borrow) and goes beside [#2476](https://github.com/preck-dev/project-sisu/issues/2476) (the frame written in place, landed). The step proposed here is [#2585](https://github.com/preck-dev/project-sisu/issues/2585).
- **Code of the trial:** branch `spike/bare-call-561` of the fork, on `dab28f42d`. **Not for merging.**
- **Tools and figures:** [`measurements/boa-speed/calls/`](../../measurements/boa-speed/calls/README.md). Sites are named by their position in [the list](../../measurements/compatibility-target-sites.csv).

**In short.**

- **The answer, from section 7: do not build the step.** No single part wins the 103 cycles of the short way: the frame and registers written in place win 26 to 36, the straight return about 15, and about 45 are left without any of the parts. The form that changes nothing about `unsafe` code wins about 2 % at 57 by the number of calls, under the 3 % that make a step worth it, and makes other calls dearer. Forms that come near 3 % there need the loop's `unsafe` code to promise more than today.
- **Built afterwards, a safe form of part of the step did not win what is promised below** (section 6). The other parts were tried after that (section 7). Read the sections before section 6 as the study of a crude trial.
- **A call of a one-line function costs 298 cycles, V8 without its compilers 52.** The gap is three decisions: V8 does not count what is on its stack, its frame holds only what the return needs, and what a function is stands in one word.
- **A crude call that does only the needed steps costs about half of today's.** On the sites it takes **9.7 % ± 2.7 of the script thread's cycles off at position 57**; the number of calls explains about half of that. At 89 it is 4.1 % ± 3.2, but calls explain only 0.5 % there. At 100 (2.9 % ± 3.7) a gain is **not shown**.
- **The gain is in a short way for plain functions, taken as a whole:** the call and the return stay in the machine's loop, one flag takes the place of the tests, the arguments move during the call, the result goes straight to the caller, and the frame is written in place. Section 7 takes them apart. The frame is 16 of about 120 cycles in section 3 and 26 to 36 of 103 in section 7: the first is #2476 alone, in safe code, the second comes on top of it, written field by field and with the registers. Borrowing the frame's pointers, making `this` later and an opcode that names registers each win nothing that stands out of the spread.
- **So one step looked worth building, not three,** and for sites like 57 (section 7 says no). By the number of calls it brings **3.6 % there on top of #2476**, which has landed since (section 6). That is not far above the 3 % below which it would not be worth it.
- **At 100 a gain is not shown; calls explain up to 3.3 %. At 89 they explain 0.5 %.** For these two alone I would not build it.

## 1. Today: 298 cycles for a call, V8 without compilers 52

The call is `one(i)` with `function one(a) { return a; }` in sloppy code, in a loop of a million rounds; the same loop without the call is taken off. Boa is the fork at `dab28f42d`, in a small program with the browser's features, fat link-time optimisation and one codegen unit, **without a recorded profile**. V8 is the one of Node 22.23.3 with `--jitless`. The processor's own counters, five runs in turns, medians; the machine (Ryzen 7 5800X, 16 threads) had other work, load 4 to 5. V8's figure moved between 52 and 64 from one series to the next, Boa's by one cycle.

Instructions come from running single steps, cycles from the processor's precise samples. **Cycles for a single step are a guide, not a measurement:** a processor works on many steps at once.

| Step in Boa | Instructions | Cycles | V8 in the same place | Can it go? |
| --- | ---: | ---: | --- | --- |
| Pushing `this`, function and argument; reading the argument | 214 | 56 | Pushes three values, 3 instructions. It counts no references, and the argument is read where it was pushed | Cheaper. The argument can move to its register while the call is made: no opcode of its own |
| Leaving the machine's loop for a handler and coming back, three times | 85 | 42 | Nothing: each handler jumps to the next | **Goes** for calls and returns. The third time is the check of the loop itself |
| Making the frame and moving it to its place | 97 | 39 | Seven pushes | Cheaper: written in place (#2476), and most fields are constant |
| The result: register, accumulator, stack, the caller's register | 76 | 34 | Stays in one machine register | **Goes** but for one move |
| `this` of sloppy code | 101 | 25 | About 10 instructions: one flag of the function, then the global object is loaded | **Goes** where the function does not read `this`: worked out when it is first read |
| Dropping `this`, function, arguments and registers | 114 | 24 | One addition to the stack pointer | Stays, as long as values on the stack are counted |
| Counting code, realm, script and environments up | 80 | 21 | Nothing: its collector finds them by walking the stack | **Goes**: the function object is on the stack and holds all four |
| Is it a function, which kind, is it a class, is it compiled | 75 | 20 | Two tests: the object's type, and one word of flags | **Goes** but for one test: one flag, worked out when the function is compiled |
| Finding the function (`GetName`) | 68 | 15 | One load from the outer function's variables, 16 instructions | Cheaper; it is not part of the call. Not looked at here ([outer-variables.md](outer-variables.md)) |
| Dropping the frame | 48 | 10 | Nothing: `leave` | **Goes** if nothing in it was counted and its lists are empty |
| Interrupt and the two limits | 22 | 5 | Two comparisons with one stack pointer; an interrupt changes the limit | Stays; three tests in place of four instructions each |
| `undefined` into the registers | 22 | 4 | The same, a loop of pushes | Stays |
| Not attributed | 12 | 2 | | |
| **All** | **1,014** | **298** | **187 instructions, 52 cycles** | |

**Why V8 need not do it.** Three decisions, not many small ones:

1. **Its stack is not counted.** The collector walks the stack and finds what is alive, so pushing, borrowing and dropping cost nothing. Boa's collector counts handles; each value that is pushed or dropped may need a count.
2. **The frame is only what the return needs:** the caller's place, the function, its variables, its bytecode, the number of arguments. Boa's frame also holds rare things in every call: open iterators, a second list for bindings, a loop counter, a replaced realm.
3. **What a function is gets decided once,** when it is compiled, and stands in one word.

V8 also does something that Boa does not: it notes at each call which function was called, for its compilers. That is most of the 31 instructions of its call opcode.

## 2. What the trial of #2245 saved, and what has landed since

That trial changed only the counts: the frame borrowed its four pointers. **It saved about 40 instructions of a call and lost them again,** because the larger frame was built first and then copied; calls became 1 to 6 % slower, and replays showed nothing. Its verdict named the cheaper way: fewer opcodes around a call.

| From its list | State at `dab28f42d` |
| --- | --- |
| One opcode that returns a register; the result written into the caller's register; an argument read straight into its variable; the realm no longer counted for a body of one operator | In the fork, topic `call-bytecode` |
| `this` and reads that the cache answers stay in the loop | In the fork, topic `cheap-reads` |
| Frames that borrow | Not taken up; tried again here, this time written in place |
| The frame written in place | #2476, landed since: written in place with safe code only; failed store forwards at 57 fell from about 1.44 to 1.15 G (three visits each). Cycles in ten rounds: −5.4 % ± 5.6 at 57, −3.0 % ± 4.0 at 89, neither beyond the spread. Before it landed, twenty rounds at 57 gave −5.0 % ± 1.7; with the next build, the one in the browser's pin, five rounds gave −0.03 % ± 2.4 |
| A call and a return that stay in the loop | Not begun before this trial |

## 3. The crude call

It does what the table says and nothing else. A call from script of an ordinary function that is compiled stays in the loop; everything else (constructors, generators, async functions, built-ins, proxies, functions with a name of their own in a scope) goes the old way after one test.

- **One flag** says that the function is plain, set when it is compiled.
- **The frame is written field by field into its place** and borrows code, realm, script and environments from the function object below it. Whoever changes or keeps such a frame first makes the four its own.
- **`this` of sloppy code** is made an object by whoever reads it first.
- **The arguments move** into their registers during the call, and the opcodes for that are passed over.
- **A return** drops the values, takes the frame's length back by one and hands the result to the caller's register.

Cycles for one call, the empty loop taken off, median of five. Four forms were built: the call as a function or put into the loop, and with or without a new opcode that takes its values from registers:

| Loop | Today | Crude, a function | Crude, in the loop | V8 `--jitless` |
| --- | ---: | ---: | ---: | ---: |
| `one(i)`, returns its argument | 298 | 162 | 153 | 52 |
| the same in strict code | 245 | 162 | 150 | 50 |
| no argument, no result | 274 | 137 | 121 | 60 |
| three arguments | 366 | 207 | 217 | 68 |
| `o.m(i)`, reads `this.k` | 366 | 288 | 256 | 89 |
| a body of one operator, `a + b` | 185 | 170 | 159 | 69 |
| a call that makes a closure | 1,435 | 1,305 | 1,319 | 133 |

The second column is the form that the browser of section 4 was built with (with the new opcode); the third is without it. Instructions for `one(i)`: 1,014 today, 660 and 635 crude, 187 in V8.

- **The crude call takes about half of today's cycles and stays three times as dear as V8's.** What is left of its 162 cycles: 53 for the call, 44 for four opcodes and the pushing, 28 for dropping values, 23 for the return, 14 for finding the function.
- **The new opcode for values in registers wins nothing.** It takes 12 to 43 instructions off most calls and no cycles that stand out of the spread. It is not worth its place among the 256.
- **A call that makes a closure hardly gains:** its 1,300 cycles are the scope and the function object, not the call.

**Which part wins it.** The crude call was taken apart in three more forms and measured beside today's and the whole one, ten runs each in two series, load 7 to 9. The figures are a little higher than above because the machine was busier; compare only within this table.

| | Pointers of the frame | `this` of sloppy code | `one(i)`, cycles | no argument | three arguments | `o.m(i)` | `one(i)`, instructions |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| Today | counted | at the call | 324 | 300 | 400 | 418 | 1,014 |
| **The short way without these two** | counted | at the call | **185** | **160** | **236** | **306** | 773 |
| | counted | when read | 179 | 151 | 251 | 311 | 725 |
| | borrowed | at the call | 176 | 158 | 249 | 296 | 720 |
| Whole crude call | borrowed | when read | 182 | 148 | 233 | 313 | 672 |

The last four rows cannot be told apart in cycles: single runs of one form lie 40 and more apart. Borrowing and the later `this` take 100 instructions off, but no cycles that can be shown. That agrees with #2245, where borrowing alone won nothing. Borrowing is also the only part whose safety rests on what else the collector and the function object do. **It should not be built.** In the table of section 1 these two steps *can* go; it does not pay to make them go.

**What is in the short way.** The bold row is more than "stay in the loop". It also has the frame written in place, the arguments moved without their opcodes, one flag in place of the tests, the result handed straight to the caller, and a return that has nothing to drop in the frame but the counted pointers. Leaving the loop is only 42 of the 298 cycles in the table of section 1, and one of its three times stays, so most of the gain must come from the other parts. They were not built one by one (until section 7).

**The frame by itself.** One part, the frame written in place (#2476), was being built at the time and has landed since. So `dab28f42d` with only that change (fork commit `9c6f07792`) was measured beside today's and the short way: twelve rounds in two series, load 4 to 5. Cycles for one call, medians; the changes are means of the pairs with their 95 % range.

| Loop | Today | Frame in place | The short way | The frame alone | What the short way adds to it |
| --- | ---: | ---: | ---: | ---: | ---: |
| `one(i)` | 303 | 287 | 182 | −16 ± 10 | **−110 ± 8** |
| the same in strict code | 249 | 264 | 166 | +15 ± 14 | −94 ± 19 |
| no argument, no result | 282 | 260 | 143 | −23 ± 10 | −116 ± 7 |
| three arguments | 372 | 356 | 221 | −31 ± 21 | −125 ± 16 |
| `o.m(i)` | 377 | 378 | 284 | +3 ± 13 | −97 ± 10 |
| a body of one operator, `a + b` | 186 | 184 | 165 | +4 ± 13 | −26 ± 13 |
| a call that makes a closure | 1,500 | 1,485 | 1,335 | −2 ± 35 | −158 ± 30 |

The frame alone takes 35 instructions *more* (1,049 for `one(i)`) and about 11 of 33 failed store forwards away. **Its cycles are a small part of what the short way wins, so little is counted twice.** There is one build of each program, and differences of ten or twenty cycles may be the layout of the code.

**Correct as far as looked at.** All loops give V8's results. A script of 40 kinds of calls (unwinding, generators, proxies, `arguments`, `eval`, `with`, the limit of depth) prints the same with and without. The engine's tests pass but for one, which counts results by a counter that the crude way does not raise. **Not shown:** Test262, a sanitizer, and that borrowing is sound with a collection at every allocation.

## 4. On the sites

Two browsers with a recorded profile each, `dab28f42d` and the same with the whole crude call (borrowed pointers, `this` when read, the opcode for registers). Recorded visits without a network, in turns, ten rounds, the busiest script thread. The change is the mean of the pairs with its 95 % range.

| Position | Cycles today | Cycles | Seconds | Instructions | Missed indirect jumps |
| --- | ---: | ---: | ---: | ---: | ---: |
| 57 | 55.1 G | **−9.7 % ± 2.7** | −9.5 % ± 3.1 | −5.3 % ± 0.0 | −21.7 % ± 1.3 |
| 100 | 52.6 G | −2.9 % ± 3.7 | −2.6 % ± 3.9 | −2.2 % ± 0.7 | −20.5 % ± 0.7 |
| 89 | 89.4 G | −4.1 % ± 3.2 | −3.8 % ± 3.6 | **+3.1 % ± 0.1** | −18.4 % ± 2.3 |

- **What the small loop leads one to expect** is 136 cycles for each call with a frame: 19.0 million calls at 57, 12.6 at 100 and 3.3 at 89 (counted earlier) make 4.7, 3.3 and 0.5 %. At 100 that lies within the range. **At 57 and 89 more was measured than the calls explain.** Fewer missed indirect jumps, which the small loop does not show, may be a part of it: at 57 they are 0.07 G fewer, at 89 0.02 G. If one costs 15 to 20 cycles, which is an assumption, that is 2.0 to 2.7 % at 57, and with the calls it reaches the lower end of the measured range; at 89 it is 0.3 %, and most of the change there stays unexplained. With one build of each program it may also be the layout of the code. **So I count on what calls explain, not on 9 %,** and since #2476 (section 2) all the more: its twenty rounds ended at −5.0 % ± 1.7 at 57 and −3.9 % ± 1.8 at 89, more than the calls explain (section 5: 0.6 and 0.1 %), and with the next build of the same change the gain at 57 was gone (−0.03 % ± 2.4, five rounds; 89 was not measured again). **The −9.7 % at 57 is one build of each program too, and not to be counted on;** no second build of the crude call was made. Section 5 has the figures for the form that is proposed.
- **At 89 the program runs more instructions.** Loops without any call do so too: the empty small loop has 261 in place of 255 a round, spread over lines that did not change. Probably the compiler keeps fewer values in registers once the call's code is in the loop's function; this is a reading, not shown. Whoever builds it should look at this first.
- **Calls of built-ins still go the old way.** The steps of a call fall from 13.5 to 11.2 % of the samples at 57, from 7.4 to 6.6 at 100, and hardly at 89 (3.8 to 3.5; means of the ten profiles). What stays in the old handler of calls is 1.2, 2.0 and 2.3 %.
- **Limits of this measurement.** Other work ran on the machine. Each pair ran under a lock that all replays on this host take. One doubt is left: just before round 7 another card's visit was broken off, and the lock does not hold a browser that is left over, so one may have run beside that round. Without round 7 the changes are −9.6 % ± 3.0, −2.8 % ± 4.2 (100) and −3.7 % ± 3.6 (89). A pair in which a visit began or ended above load 9 was put away and repeated. A first series of ten rounds was thrown away whole, because other replays or counts had run beside 22 of its 30 pairs. Position 100 never comes to rest, and its visits are cut after 25 s, so the two programs need not have done the same work there. One build of each program: how the compiler happened to lay out the code is part of the difference.

**Where the script thread's time goes today** (one profile each with `dab28f42d`, share of the samples; so 1 to 2 points either way mean nothing):

| | 57 | 100 | 89 |
| --- | ---: | ---: | ---: |
| The steps of a call and a return outside the loop | 13.5 % | 7.9 % | 3.7 % |
| All of calls and returns, with pushing, arguments and built-ins called | 24.2 % | 15.1 % | 6.7 % |
| From one opcode to the next, and out of the loop to a handler and back | 15.8 % | 8.7 % | 20.6 % |
| Properties and elements | 15.3 % | 13.5 % | 17.5 % |
| Variables of outer functions | 10.6 % | 5.4 % | 3.6 % |
| Collector | 3.8 % | 9.8 % | 1.6 % |
| The browser itself: DOM, style, layout | 1.8 % | 13.8 % | 4.7 % |

The third row overlaps with no other: `by_kind.py` counts it under numbers, tests and jumps.

## 5. What to build

**Overtaken by section 7, which advises against it.** This is the proposal as it stood before the parts were measured.

**One step: a short way for the call and the return of a plain function, inside the loop.** For an ordinary script function that is compiled, called by script:

1. One flag, set when the function is compiled, says that it is plain. Everything else goes to today's handler after one test.
2. The frame is written into its place, **with counted pointers** and with `this` made at the call, as today.
3. The arguments move into their registers during the call, and the return hands its result straight to the caller's register.

**What it is expected to win**, from the cycles of `one(i)` in the twelve rounds of section 3 and the number of calls:

| | Cycles for one call | 57 | 100 | 89 |
| --- | ---: | ---: | ---: | ---: |
| #2476 by itself | 16 | 0.6 % | 0.4 % | 0.1 % |
| **On top of #2476, which landed:** this step | 105 | **3.6 %** | 2.5 % | 0.4 % |
| Had #2476 been closed: this step with a frame of its own | 121 | **4.2 %** | 2.9 % | 0.4 % |

- **It is worth a card at either end of #2476, but not by much.** At 57 it stays above 3 %, also with the other kinds of calls that make a frame: 94 to 125 cycles on top of #2476 are 3.2 to 4.3 %. Should the loops promise more than a well-built form can keep, it falls below.
- **At 100 a gain is not shown, and calls explain up to 3.3 %, with the whole crude call. At 89 calls explain nothing worth having.**
- **This form was measured only on the small loops;** the browser of section 4 had the whole crude call. Sites and loops need not agree: the whole crude call won more at 57 than its calls explain, and for the frame alone ten rounds there gave −5.4 % ± 5.6, where the loops lead one to expect 0.6 %. If the frame really wins more on the sites, the loops do not say how much of the rest is left for this step. Only its own replays can.

**#2476 has landed** and gives this step its frame, made with safe code only.

It is done when `one(i)` costs 200 cycles or less in the small program (`dab28f42d`: 298 to 303; with #2476: 287); loops without a call run no more instructions than before; Test262 is unchanged; and replays at 57, 89 and 100 are in the pull request, **against the tree as it is then, with or without #2476, and not against `dab28f42d`**, with each side built twice, the second time with the code in another order, and the gain in both pairs. It lands by the team's rule for speed: cycles fall beyond the spread at one of them and rise at none.

**Not proposed:** frames that borrow, `this` made when it is read, and the opcode that names registers (section 3). A short way for calls of built-ins could win at most the 2 % that is left in the handler at 89 and 100, and so stays under 3 % by itself.

**Where to look for 89 and 100 instead**, by their share of the time today, which is not what can be won:

- **89:** from one opcode to the next and out to a handler, 20.6 %, and properties, 17.5 %. The first needs care: a trial for #2453 made the chain longer and found that dispatch does not set the pace there. So **properties first**.
- **100:** the browser itself, 13.8 %, properties, 13.5 %, and the collector, 9.8 %. Its wait before the page can be used is in [first-usable.md](first-usable.md).

## 6. Built and measured: what came of it (1 January 2027)

A safe form of **part** of the step was built on the fork at `e173b4ea8`, which has #2476. **Nothing of it is landed.** The target, `one(i)` in 200 cycles or less, was not reached: without the empty loop it costs about 255 cycles today, 243 with the short way in the handler of `Call` and 240 with it between the loop and the handlers (medians of nine rounds, programs built with a profile).

It differs from the crude trial (`bare_call.rs`) in three ways:

1. **The return is today's:** the result still goes through `set_return_value` and `handle_return`, not straight into the caller's register. So half of point 3 of section 5 is missing.
2. **Bodies of one operator are refused.** The trial answers them itself (`bare_operator`); here they go on to the handler and pay for the refusal, hence the plus in their rows.
3. **The frame and the registers are written by `enter_function`,** which the handler uses too. The trial writes them with `unsafe` code after one check for room.

**#2476 first.** On the sites it gave −5.0 % ± 1.7 of the cycles at 57 in twenty rounds, and −0.03 % ± 2.4 in five rounds with the next build of the same change. Each program had its own recorded profile. So one pair of builds does not show a gain of this size, however many rounds it runs.

**The 3.1 % more instructions at 89.** The trial put the call into the loop that answers the simple opcodes. With the call there, loops *without any call* run more instructions: the empty loop 4.4 % more, an array read 3.2 %, a property 2.2 %, a loop with handlers 2.8 %. The trial's guess in section 4 fits this; the counts do not show the reason.

**Four places and forms.** Instructions for one round of a loop of a million rounds, change against `e173b4ea8`, both built with a profile that was recorded on these same loops:

| Loop | Today | In the loop of simple opcodes | Between that loop and the handlers | In the handler of `Call` | Only the arguments, copied by `function_call` |
| --- | ---: | ---: | ---: | ---: | ---: |
| call, no argument | 1,084 | −23 | −23 | −21 | +9 |
| `one(i)` | 1,156 | −39 | −46 | −25 | +18 |
| three arguments | 1,442 | −101 | −117 | −97 | −32 |
| `o.m(i)` | 1,544 | −19 | −46 | −21 | +18 |
| a body of one operator | 920 | +109 | +54 | +40 | −1 |
| a built-in | 1,261 | +81 | +53 | +27 | 0 |
| no call | 249 | +11 | +2 | 0 | 0 |

The column of the loop of simple opcodes is an **older form** (fork commit `8306c14a3`), from before the check for a plain function was inlined; the next two are `99eedf0a4`. The handler form of the older commit cost 78 instructions more for a body of one operator and 53 for a built-in, where it now costs 40 and 27. So part of that column's +109 and +81 is the form, not the place.

**Cycles** of the two forms that were timed against today's, the median of nine rounds in turns (lowest and highest round), load 5 to 6:

| Loop | Between the loop and the handlers | In the handler of `Call` |
| --- | ---: | ---: |
| call, no argument | −1.5 % (−2.9 to +2.9) | −4.3 % (−10.0 to −1.8) |
| `one(i)` | −4.2 % (−5.9 to +2.8) | −5.7 % (−7.6 to +11.1) |
| three arguments | −5.8 % (−7.3 to +14.0) | −9.6 % (−12.3 to +3.0) |
| `o.m(i)` | +1.1 % (−5.8 to +7.9) | −0.0 % (−7.5 to +3.9) |
| a body of one operator | +13.6 % (+4.8 to +18.7) | +4.0 % (−9.3 to +17.4) |
| a built-in | +9.4 % (+4.1 to +13.6) | +0.1 % (−2.8 to +5.0) |
| no call | +6.6 % (+5.8 to +16.8) | −4.8 % (−7.6 to +0.9) |

- **Between the loop and the handlers** is the form in which call and return both stay in the machine's loop. It makes loops without a call dearer in cycles.
- **In the handler of `Call`** the return goes as today. Small calls are a few percent cheaper, but not `o.m(i)`; every other call runs more instructions for being refused.
- **Only the arguments** (no second way for a call at all) was counted in instructions but **not timed**. With no gain in instructions for calls of up to one argument, no gain is claimed for it.
- **The crude trial's figures were not reproduced.** It took `one(i)` from 1,014 instructions to 660, and the form without borrowed pointers to 773. For `one(i)` the forms here take off 25 to 46. Which of the three differences above, or what else, holds the missing instructions is the question of section 7.

**Why there are no replays.** The best fall here is some tens of cycles a call, not 105. With 19.0 million calls at 57 that is about 1 % of the script thread's cycles, well inside the spread of the replays in section 4, which is 2.7 to 3.7 %. This is worked out from the loops, not measured on a site.

**Recommendation:** do not build the step **in this safe, partial form**. This says nothing about the whole step: the trial's figures are neither reached nor refuted. The three missing parts were tried in the small loops after this was written: section 7.

The code is in the fork and is not reviewed. The head of branch `topic/plain-call` (`99eedf0a4`) holds two places, between the loops and in the handler; the third, in the loop of simple opcodes, is only in `8306c14a3`. Branch `topic/moved-arguments` is the arguments alone. Test262 with `-O` gave the same counts before and after for it (43,967 passed, 8,134 failed). **The tests written for either branch have not run:** they did not compile (on `topic/moved-arguments` that is mended in `b2b056ded`, which was not run). The figures are in [`measurements/boa-speed/calls/`](../../measurements/boa-speed/calls/README.md).

## 7. The short way taken apart: which part wins it (1 January 2027)

**No single part does, and the step is not worth building.** The short way was put on the fork at `e173b4ea8` (with #2476) and measured whole, with one part left out at a time, and with all of them left out. It falls there as it did before: `one(i)` from 1,038 to 767 instructions and by 95 cycles.

Change against today's call, as a mean over the five loops whose call makes a frame and does little else (no argument, `one(i)`, the same in strict code, three arguments, `o.m(i)`). The cycles are there twice, with the empty loop of the same program taken off and without:

| Form | Instructions | Cycles, empty loop off | Each of three links | Cycles, not off | Each of three links | So the part wins |
| --- | ---: | ---: | --- | ---: | --- | ---: |
| **The whole short way** | −260 | **−103** | −111, −92, −105 | **−103** | −109, −96, −105 | |
| without frame and registers written after one check for room | −160 | −67 | −83, −54, −64 | −77 | −81, −71, −80 | **26 to 36** |
| without the result straight into the caller's register | −224 | −86 | −106, −52, −101 | −88 | −104, −57, −103 | 15 to 16 |
| without finding the function uncounted (no handle, no borrow) | −226 | −96 | −106, −94, −88 | −97 | −104, −97, −89 | 7, not shown |
| without bodies of one operator | −261 | −113 | −117, −110, −112 | −113 | −117, −110, −111 | nothing for these calls |
| **without all four** | −95 | −44 | −45, −37, −49 | −45 | −43, −39, −54 | |

**Why twice.** The empty loop runs at one of two speeds, by the link and with the same instructions: about 76 cycles a round in most programs, 61 to 63 in five of the 33 (two links of the form without the frame in place, two of `safe`, one of `tuned`). The loops with a call do not show that difference clearly. Where the empty loop is fast, taking it off makes all five loops of that link look up to 17 cycles dearer at once, and three links do not even that out. Which of the two is nearer to the truth is not shown, so both are given. For the other forms they agree within about 2 cycles.

- **The largest share, about 45 cycles, is in none of the three parts that were asked about.** It is what is left without them: call and return stay in the loop, one flag takes the place of the tests, the arguments move during the call. These were not separated further.
- **Writing the frame and the registers in place is the largest single part,** 26 to 36 cycles. The straight return is about 15, and one link of that form is far off the other two.
- **Differences of about 10 cycles mean nothing here.** Leaving the operator bodies out changes these five loops by one instruction and still moved them by 10 cycles.
- **Bodies of one operator** matter only to their own loop: 23 cycles less than today with the part, 10 more without it, with either way of counting.

**Without `unsafe`.** The same call was written twice without unsafe code of its own (`safe_call.rs`, which forbids it): `safe` in the plainest way, `tuned` with the frame made in one piece. Both answer operator bodies and return straight. Each was built in two places. In the loop, the loop's own unsafe code has to promise more than today: it holds a pointer to the code of the frame, and now the frame changes under it. Between the loop and the handlers nothing unsafe changes at all.

Two figures in a cell are with the empty loop taken off and without. The percentages are by the number of calls; the single loops are the cheapest and the dearest of the five, if all calls at 57 were like that one:

| Form | Instructions | Cycles | 57, mean of the loops | 57, single loops | 100 | 89 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| The whole short way, `unsafe` | −260 | −103 / −103 | −3.5 / −3.6 % | −3.0 to −4.0 % | −2.5 % | −0.4 % |
| `safe`, in the loop | −131 | −74 / −85 | −2.6 / −2.9 % | −1.6 to −3.4 / −2.0 to −3.8 % | −1.8 / −2.0 % | −0.3 % |
| `tuned`, in the loop | −189 | −73 / −80 | −2.5 / −2.8 % | −1.8 to −3.2 / −2.0 to −3.5 % | −1.7 / −1.9 % | −0.3 % |
| `safe`, between loop and handlers | −110 | −58 / −60 | **−2.0 / −2.1 %** | −1.3 to −2.6 / −1.4 to −2.6 % | −1.4 % | −0.2 % |
| `tuned`, between loop and handlers | −168 | −51 / −53 | **−1.8 / −1.8 %** | −1.1 to −2.5 / −1.2 to −2.5 % | −1.2 / −1.3 % | −0.2 % |

So seven to eight tenths of the gain can be had without new unsafe code, and a little more than half without touching the promise of the old. **The means are not bounds:** they weigh the five loops alike, and which mix of calls 57 has was not counted.

These columns count only calls that make a frame. **At 57 as many calls again make none:** 39.1 million calls, 19.0 million with a frame. (39.1 million is how often the opcode `Call` ran in one counted replay of 57: [`heat/figures/replay-57.txt`](../../measurements/boa-speed/heat/figures/replay-57.txt).) The others are built-ins and bodies of one operator; how many are of which kind was not counted. What the forms do to them:

| Loop, change in cycles | Whole | `safe` | `tuned` | `safe`, between | `tuned`, between |
| --- | ---: | ---: | ---: | ---: | ---: |
| a body of one operator | −23 / −23 | +9 / −2 | +14 / +7 | +8 / +6 | +6 / +4 |
| a built-in | +11 / +10 | +11 / 0 | −3 / −11 | +35 / +33 | +17 / +14 |
| no call (the empty loop itself) | −1 | −11 | −7 | −2 | −2 |

Ten cycles on each of these 20.1 million calls are 0.4 % at 57. **Between loop and handlers both kinds become dearer with either way of counting:** that takes 0.2 to 1.3 points off `safe` and 0.1 to 0.6 off `tuned`, by the mix. In the loop that is less clear: the loss of `safe` is there only with the empty loop taken off, and `tuned` loses on bodies of one operator but not on built-ins. With these calls counted, the two come to between 2.0 and 3.2 % at 57, by the mix and the way of counting. The unsafe form also gains on bodies of one operator: up to 0.8 points more at 57 if all 20.1 million were such bodies, and 0.4 less if all were built-ins. Loops without a call run 5 instructions a round more in every form in the loop and 10 more between loop and handlers; in cycles that does not show.

**Recommendation: no, do not build the step.**

- **The form that leaves all unsafe code as it is wins about 2 % at 57,** at most 2.6 % in any of the five loops, and then loses a part of it on calls without a frame. This page calls a step worth it from 3 %.
- **The safe forms in the loop come to 2.5 to 2.9 % at 57 as a mean of the loops, and only by making the loop's unsafe code promise more:** that the code it points to stays right while the frame changes under it. At 100 they are 2 % or less, at 89 0.3 %.
- **Replays could hardly show a gain of that size:** their spread was 2.7 to 3.7 %.
- **The unsafe form reaches 3.5 % at 57 and nowhere else.** What it has over the safe one is mostly the frame and the registers written field by field, about fifty lines of `unsafe` whose safety rests on every later change of the frame. That is too much for one point at one site.
- **What speaks against this "no":** if most calls at 57 are like the one with three arguments, the safe forms in the loop win 3.2 to 3.8 % there. And all percentages are worked out from small loops. The crude call won more at 57 (−9.7 % ± 2.7) than its calls explain. That was one build of each program, and the same kind of surplus was gone with the next build of #2476 (section 4). If somebody shows it with two builds of each side, the question is open again.

**How it was measured.** Small programs as in section 1, without a recorded profile. Each form was compiled once and linked three times, twice with its functions in another order (lld's `--shuffle-sections`). Twelve rounds, all programs in a new random order for each loop, medians, load 5 to 9, with the empty loop of the same program taken off and without. The instructions are the same in all three links. All forms print the same as today's on the loops and on the script of 40 kinds of calls. The engine's tests pass with `safe` and with `tuned` in the loop, but for the one that limits the size of a code block: the trial adds two fields to it. The two forms between loop and handlers did not run the tests. **Not done:** Test262, sites, builds with a profile.

**Against section 6:** without a profile the form of section 6 in the loop takes 51 instructions off `one(i)`, the form here without all four parts 110, from the same 1,038. So the parts that section 6 names as missing do not explain the whole distance to the trial. Where the other 59 lie was not looked for.

The code is the branch `spike/bare-parts-561` of the fork (`740c232f`), **not for merging**. The figures are `split.tsv` in [`measurements/boa-speed/calls/`](../../measurements/boa-speed/calls/README.md).
