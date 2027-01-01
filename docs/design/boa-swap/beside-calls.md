<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Where the time goes beside calls: positions 89, 100 and 14

- **Status:** measured with a trial; **no step proposed**, because the trial's gain at 89 is not shown (section 6)
- **Date:** 1 January 2027
- **Issue:** [#561](https://github.com/preck-dev/project-sisu/issues/561). It goes on where [call-steps.md](call-steps.md) ends: calls explain 0.5 % at 89 and up to 3.3 % at 100.
- **Code of the trial:** branch `spike/rotate-561` of the fork, on `b28dcdbd`. **Not for merging.**
- **Tools and figures:** [`measurements/boa-speed/beside-calls/`](../../measurements/boa-speed/beside-calls/README.md). Sites are named by their position in [the list](../../measurements/compatibility-target-sites.csv).

**In short.**

- **89 is one hash.** Two functions run 96.5 % of its opcodes. The larger, 69 %, is SHA-256 written in script, and a third of its opcodes turn the bits of a number: `x >>> 7 | x << 25`.
- **The best candidate was one opcode for turned bits in place of three. It is not proposed.** In a small loop a block of SHA-256 takes 30 % fewer cycles. At 89 the script thread runs 10.4 % ± 0.1 fewer instructions, but its cycles change by **−3.3 % ± 3.7**: a gain is not shown. At 57 and 100 none was expected and none is seen.
- **100 has no such place.** Its time is spread over hundreds of functions. The largest single places beside calls are making functions (5.8 %) and the collector (10.2 %), and nothing that I can name would win 3 % there.
- **14 is calls and properties,** and the properties are already answered by caches in most cases. No step for it here.

## 1. Where the script thread's time goes

Share of the samples of the busiest script thread, means over recorded visits without a network. Boa is the fork at `dab28f42d`, built with a recorded profile: 20 visits at 89, four each at 100 and 14. Position 100 never comes to rest and is cut after 25 s. Position 14 did one of two amounts of work, about 204 or 170 G instructions, two visits each; the shares differ little between them.

| | 89 | 100 | 14 |
| --- | ---: | ---: | ---: |
| Cycles of the thread | 89.1 G | 52.9 G | 81.6 G |
| Numbers, tests, jumps, moves, with the way from one opcode to the next | **52.6 %** | 14.3 % | 18.5 % |
| Properties and elements | 17.8 % | 13.7 % | 24.1 % |
| Calls and returns | 6.6 % | 15.0 % | 21.3 % |
| The browser itself: DOM, style, layout | 5.0 % | 11.7 % | 6.2 % |
| Built-ins themselves | 4.7 % | 11.3 % | 3.8 % |
| Reading and compiling scripts | 3.5 % | 7.2 % | 5.9 % |
| Variables of outer functions | 3.4 % | 5.2 % | 8.7 % |
| Memory: taking and giving back | 2.2 % | 4.1 % | 2.2 % |
| Texts | 1.9 % | 3.2 % | 1.6 % |
| Collector | 1.6 % | 10.2 % | 4.2 % |
| Arrays, objects, functions made | 0.6 % | 4.1 % | 3.6 % |

## 2. Position 89: one hash

Counted earlier on the same recording (fork `52c01cd1`): 3,740 million opcodes in 16,359 functions.

| Function | Share of the opcodes | What it does |
| --- | ---: | --- |
| The first | 68.8 % | 498,020 blocks of SHA-256, 64 rounds each |
| The second | 27.7 % | Puts the text into words, character by character, 32 million times |
| All others | 3.5 % | |

A block of SHA-256 turns bits 576 times, which makes 287 million times in a visit. **Each takes three opcodes,** 861 million in all, 23 % of the opcodes of the whole visit. The number that is turned never leaves its register in between; the two halves are written to registers and read again.

**The other places at 89,** and why they are not the step:

| Place | Share | |
| --- | ---: | --- |
| Reads by name that no cache answers, at places that see many shapes | 7.5 % with the handler | Tried in #2404: 8.7 % fewer instructions, no cycle saved. Not tried again |
| `join` of typed arrays | 4.3 % | A small loop costs four times V8's. At V8's price it would win about 3.2 %, so a real one wins less |
| A sum beyond 2^31 made a whole number again (`f64_to_int32`) | 2.1 % | Under 3 % even if it cost nothing |
| From one opcode to the next | 15.2 % | #2453: the dispatch does not set the pace. Fewer opcodes help, a shorter way between them does not |

## 3. Position 100: no single place

Time with everything below it, by the opcode that the loop called: calls 31.2 %, most of it built-ins and the browser; making functions 5.8 %; reads by name outside the loop 4.6 %; returns 3.9 %; writes by key 2.3 %; no other above that.

- **Built-ins** take about a fifth with what they call, spread over dozens; the largest, `test` of a regular expression, is under 2 %. Short ways for them were tried in #2481 and won nothing at the sites.
- **Making functions** is the nearest to a step: 534 cycles for a closure in a small loop, 43 in V8. The 5.8 % hold the collections that it sets off. Even at half the price it would win under 3 %.
- **The collector,** 10.2 %, is mostly young collections. It has had its own work ([collector-waits.md](collector-waits.md), [collector-slices.md](collector-slices.md)), and nothing new was found here.

## 4. V8 without its compilers in the same places

**Whole visits can be compared only at 14.** At 89 the page gives Chromium other work: in two visits V8 spent next to no time in its opcodes for `|` (at most 0.06 %) and none in the one for a shift to the left by a written number, so it did not run this hash. At 100 both are cut by the clock. Cycles of the script thread at 14, V8 with `--jitless` (one visit, by chance with either amount of work, so read the ratios as rough):

| | Boa | V8 |
| --- | ---: | ---: |
| All | 81.6 G | 35.1 G |
| Calls and returns | 17.4 G | 5.9 G |
| Properties and elements | 19.7 G | 12.3 G |
| Variables of outer functions | 7.1 G | 1.1 G |
| Numbers, tests, jumps, moves | 15.1 G | 4.4 G |

So the places of 89 and 100 were set side by side in small loops: a program of the fork at `b28dcdbd` without a recorded profile, V8 of Node 20.19.2 with `--jitless`, seven runs in turns, medians, the empty loop taken off.

| Loop, cycles | Boa | With the trial | V8 |
| --- | ---: | ---: | ---: |
| **A block of SHA-256** | 85,000 | **59,700** | 73,700 |
| `x = x >>> 7 \| x << 25` | 48 | **11** | 36 |
| `y = (x = y) >>> 7 \| x << 25` | 73 | **20** | 42 |
| `a + b + c + d \| 0`, beyond 2^31 | 81 | 80 | 69 |
| `o.x`, one shape | 25 | 23 | 17 |
| `o.x`, 64 shapes at one place | 303 | 276 | 61 |
| Making a closure | 534 | 538 | 43 |
| `join` of 64 bytes | 11,300 | 11,600 | 3,000 |

V8 has no opcode for turned bits either: it takes the same three steps, and each is a little cheaper. So here V8's interpreter is not the model; with the trial Boa is ahead of it on this hash. Single runs differ by up to a fifth of a small figure and more in V8's.

## 5. Long texts made with `+` (#2489)

Since #2489 a text of 1,024 characters or more that is made with `+` goes into a buffer that can have room behind it. Its replays left a question: about 3 % more cycles at 57 with as many instructions, cause not found.

**The profiles do not show that these buffers cost anything.** Those of section 1 cannot say it, because `dab28f42d` is from before that change. So 57 was visited again, six rounds in turns, `dab28f42d` against the browser of the trial, which has the change; of the latter there are three profiles at 89 as well.

| Samples of the script thread | 57 before | 57 after | 89 after |
| --- | ---: | ---: | ---: |
| `+` outside the loop, with all that it calls | 1.2 % | 0.2 % | 0.9 % |
| The functions of the new buffers, with all that they call | none | 1 of 12,966 | 3 of 10,448 |

- The cycles at 57 fell by 4.5 % ± 2.8 between these two programs. **That says nothing about #2489:** dozens of other topics lie between them, and each was built once.
- **Not ruled out** is a cost in the shorter visit of #2489: 5 G cycles there, 53 G here. If the 3 % are real, what is left is where the code or the data lies, or the other change of that pin.
- 100 and 14 were profiled only before the change. There `+` outside the loop took 0.2 and 0.9 %.

## 6. The best candidate, and why it is not proposed

**One opcode that turns the bits of a number, `RotateRightInt`,** for `x >>> n | x << m` and `x << m | x >>> n`, where `n` and `m` are written whole numbers that add up to a multiple of 32. The compiler makes it only if `x` is the same variable on both sides and lives in a register; the first `x` may be an assignment to it, as the hash at 89 writes it. A number is turned within the loop of the machine, everything else goes the three steps as they are written.

**The trial** does this in about 120 lines. The engine's tests pass with it. 23 kinds of value (numbers at the limits, fractions, texts, objects with `valueOf`, a BigInt, a symbol) give the same value, the same error and the same number of `valueOf` calls as the three steps, for every `n` from 0 to 33, in both orders and with the assignment. In the small loop a block of SHA-256 takes 30 % fewer cycles and 27 % fewer instructions; the loops without turned bits run as many instructions as before.

**The sites.** Two browsers with a recorded profile each, `b28dcdbd` and the same with the trial, ten rounds in turns; the busiest script thread, mean change within a round and its 95 % range:

| Position | Cycles before | Cycles | Time | Instructions |
| --- | ---: | ---: | ---: | ---: |
| 89 | 83.0 G | −3.3 % ± 3.7 | −3.3 % ± 4.1 | **−10.4 % ± 0.1** |
| 57 | 53.8 G | −1.4 % ± 3.3 | −1.8 % ± 3.8 | −0.0 % ± 0.0 |
| 100 | 52.0 G | −1.6 % ± 7.0 | −2.0 % ± 7.8 | +0.4 % ± 0.6 |

- **The rule was fixed before the series:** at least 3 % fewer cycles at 89 with the whole range below zero. After the first round, when #2476's gain had not come again, it was made stricter: in two pairs of builds, the second with the code in another order. The first pair misses the rule in either form. Nine of its ten rounds at 89 fall, by 1.8 to 12.2 %, and one rises by 7.2 %; no round was taken out.
- **The second pair was not measured.** Its builds were under way when the first pair had missed the rule, and no result of theirs could have changed the answer. So this is one build of each program, and the figures say neither that there is a gain nor that there is none.
- **The small loop promised far more than the site gave.** 25,300 cycles for each of 498,020 blocks would be 12.6 G; measured are 2.7 G, and 5.8 G at the far end of the range. Of the instructions 26.5 G went away, where the loop leads one to expect 35.9 G. One difference is known: the program of the small loops has no recorded profile, the browser has. Whether that is the reason was not tested.
- **An earlier series is not counted:** four rounds against an older browser, which lacks dozens of other changes as well, gave −9.2 % ± 6.8 at 89.
- **Limits.** Other work ran on the machine. A visit began at load 6 or less, and a pair with a visit that ended above 10 was to be repeated. Position 100 is cut after 25 s, so the two programs need not have done the same work there.

**When to take it up again.** If a second pair of builds is measured for another reason, or if sites that hash by themselves become a goal of their own. Then it is done when

1. a block of SHA-256 in `hash.js` runs 200,000 instructions or fewer (266,300 today, 194,200 with the trial), and the loops without turned bits no more than before;
2. [`turned-kinds.js`](../../measurements/boa-speed/beside-calls/turned-kinds.js) prints `wrong 0`, is a test of the engine, and the mutants of the new opcode are caught (direction, number of places, the order of the two shifts, the same name on both sides, the sum of 32);
3. Test262 is unchanged;
4. replays at 89 meet the rule above in both pairs, and 57 and 100 do not rise beyond their spread.

**Who would gain.** Scripts that hash or encrypt by themselves, in libraries and in checks for robots. Of the 174 sites with scripts in the recording of 23 December 2026, **114 have such a place** with written numbers, and 26 more only with a number in a variable, which this opcode leaves alone ([`turned-bits.tsv`](../../measurements/boa-speed/beside-calls/turned-bits.tsv)). That counts what the scripts contain, not what runs: 100 and 14 have about 50 places each, and no hash stands out in their profiles.

**So none of the three positions has a step beside calls that is shown to win 3 %.** What is left at 89 is the number of opcodes itself: half of its cycles are plain opcodes and the way between them.
