<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Where Boa's distance to V8's interpreter comes from on two slow sites

- **Status:** measured; a recommendation of what to build next. At that date nothing of it was built; since 28 December the browser has all of it ("With the pin", before section 5).
- **Date:** 27 December 2026
- **Issue:** [#2161](https://github.com/preck-dev/project-sisu/issues/2161). It continues [weighed-again.md](boa-machine-code/weighed-again.md), section 2.
- **Tools and every figure:** [`replay/`](../measurements/boa-speed/replay/README.md)

**In short.**

- **Next: three forms of code that these sites are full of, and that Boa runs in a needlessly long way.** By calculation they take 16 to 17 % off the script time of position 57 and about 12 % off that of position 26:
  1. **A text in backticks without a value in it, and a property whose name is a constant text** (`` o[`x`] ``, `o["x"]`): 5 to 6 % at 57. The smallest change of the three.
  2. **Calls of functions that only apply one operator to their values:** 43 % of all calls at 57 and 66 % at 26. About 4 and 12 %.
  3. **Small arrays that are taken apart at once and never leave their function:** about 7 % at 57.
- **They are a third of the distance at 57 and a sixth at 26, not all of it.** What stays is spread out: the price of every call, the collector and the memory, and longer steps. That is the interpreter's design. Decide about it when the three are in.
- **Of the changes that are written already, one is worth merging: the first change for small arrays** (`topic/small-arrays`, [#2133](https://github.com/preck-dev/project-sisu/issues/2133)). It takes 2.9 % off the instructions of 57 and 4 % off its time. All topics together bring no more than it does alone, and nothing at 26. **It is merged since** (fork pull request 186), and the browser has it since the pin to `554f5a71`.
- **A visit can now be repeated without a network.** The instructions of 57 then differ by 0.2 % at most from run to run, where visits differed by 5 % and more. So a gain of 1 % can be seen there.

## 1. How a visit is repeated

`replay_proxy.py` stands between the browser and the network. It writes down every answer of one visit, and later gives the same answers again without a network. `counted_visit.py` starts the browser with it and reads the processor's own counters for each thread. All engines get the same recording.

The human check at 57 runs to its end this way. Ten runs with one build took 169.69 to 170.01 billion instructions. Position 26 has two kinds of run, about 3 % apart (and once one 14 % shorter), because its page works by the clock; so compare medians there, and nothing under 1 %.

The recordings are other people's scripts and stay private. Position 64 showed no check when it was recorded, and 89 was not tried.

**The machine:** AMD Ryzen 7 5800X, 16 threads, Linux, shared, a load of 3 to 8. **The programs:** servoshell, release build of `dev` at `ecde96b8ad` with the fork at `b66d35d5` ("Boa"); servoshell with SpiderMonkey without its compilers; Chromium 156 with `--jitless` ("V8"). The busiest script thread of each visit, medians:

| | 57: time | instructions | 26: time | instructions |
| --- | ---: | ---: | ---: | ---: |
| Boa (ten runs) | 18.4 s | 169.9 billion | 15.1 s | 176.0 billion |
| SpiderMonkey, interpreter in C++ only (five) | 17.0 s | 121.6 | 11.9 s | 137.6 |
| V8, no machine code made at run time (five) | 8.5 s | 75.6 | 3.7 s | 47.1 |
| **Boa / V8** | **2.2** | **2.2** | **4.1** | **3.7** |

**Do the engines do the same work?** The calls of each function were counted in both.

- **At 57, yes:** V8 makes 36.6 million calls and Boa 32.5 million, and nearly all of Boa's are of functions that V8 calls at least as often. V8 does about an eighth more, so the true factor is nearer 2.4.
- **At 26, about:** 47.7 and 47.4 million calls, of which 86 % are in both, matched by the length of the functions' text only. V8 calls the most frequent one more often, Boa several others twice as often. V8 also asks for fewer files (184 of 251). Read 26 as "about 4".

## 2. The changes that are written, all together

The four issues have five topics in the fork: `added-properties` ([#2132](https://github.com/preck-dev/project-sisu/issues/2132)), `cached-further-up` ([#2130](https://github.com/preck-dev/project-sisu/issues/2130)), `small-arrays` with `small-storage` ([#2133](https://github.com/preck-dev/project-sisu/issues/2133)), `string-methods` and `outer-variables` ([#2099](https://github.com/preck-dev/project-sisu/issues/2099)). All were merged on `b66d35d5`; the engine's 1,588 unit tests pass. Test262 was not run on the merge.

Medians, change against the build without it:

| | Runs of each | Instructions | Processor cycles | Time |
| --- | ---: | ---: | ---: | ---: |
| **57, all together** | 10 | **-3.6 %** | -2.8 % | **-2.9 %** |
| 57, `small-arrays` alone | 8 | **-2.9 %** | -3.8 % | **-4.0 %** |
| 57, `small-arrays` and `small-storage` | 8 and 3 | -3.6 % | -4.9 % | -5.4 % |
| 57, `string-methods` and `outer-variables` | 3 | -0.2 % | +2.1 % | +1.7 % |
| **26, all together** | 10 | -0.8 % | +2.1 % | +2.2 % |
| 26, `small-arrays` alone | 5 | +0.1 % | +0.4 % | +0.9 % |

- **Each pair has its own base:** the topics that were measured alone are the builds of their own issues, on slightly older commits.
- **Instructions are the safe column.** At 57 the time of single runs of one build lies up to 20 % apart, with other work on the machine. The two rows for the arrays differ by 0.7 points in instructions, and their times are not far enough apart to rank them.
- **The gain at 57 is that of the small arrays.** With `small-storage` they take off 3.6 %, and so does everything together. The two caches add nothing that can be seen.
- **`string-methods` and `outer-variables` make jumps harder to guess:** 19 % more wrong guesses at 57, in each of three runs. That eats their 0.2 %.
- **At 26 there is no gain.** The 0.8 % is less than the distance between the kinds of run.

**So: `small-arrays` goes in, the others stay out.** The rule in the issue was that all go in together for 3 %. They reach it in instructions at 57 and just miss it in time, but only one of them earns it. That topic has had its tests: Test262 with the same result, the address sanitizer, and its mutants. `small-storage` takes another 0.7 % off the instructions but makes an object with five properties 6 % slower, and has had no mutants; it can be looked at again.

## 3. Where the time goes

Samples of the busiest script thread, one visit for V8 and the mean of two for Boa, which agree within 1.2 points. Seconds:

| Kind of work | 57: Boa | V8 | More | 26: Boa | V8 | More |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Numbers, tests, jumps, moves: the loop itself | 5.3 | 3.6 | 1.7 | 3.8 | 1.4 | 2.4 |
| Calls and returns | **3.6** | 1.2 | **2.4** | **3.1** | 0.9 | **2.2** |
| Properties and elements | 2.3 | 1.8 | 0.5 | 1.9 | 0.6 | 1.3 |
| Variables of outer functions | 1.1 | 1.2 | -0.1 | 0.7 | 0.1 | 0.6 |
| Arrays, objects and functions made | 1.2 | 0.3 | 0.9 | 0.3 | 0.0 | 0.3 |
| Memory: taking and giving back | 1.3 | in the row above | 1.3 | 0.7 | in the row above | 0.7 |
| Collector | 1.4 | 0.1 | 1.3 | 1.7 | 0.1 | 1.6 |
| Texts | 1.3 | 0.0 | 1.3 | 1.0 | 0.1 | 0.9 |
| Built-ins | 0.6 | 0.1 | 0.5 | 0.3 | 0.0 | 0.3 |
| Parsing and compiling | 0.3 | 0.2 | 0.1 | 1.0 | 0.6 | 0.4 |
| The browser: DOM, style, layout | 0.2 | 0.2 | 0.0 | 1.0 | 0.3 | 0.7 |
| **All** | **18.56** | **8.63** | **9.9** | **15.34** | **4.11** | **11.2** |

The profiled visits are up to 0.4 s slower than the medians above. In Boa a built-in's time is under the kind of the built-in; in V8 the shares of C++ code go to the handler that called it, which is a guess for the smaller rows.

**The steps of the bytecode:**

| | 57 | 26 |
| --- | ---: | ---: |
| Boa: opcodes run | 1,371 million | 1,550 million |
| Boa: instructions for each, with everything they call | **124** | **114** |
| Boa: time for each | 13.5 ns | 9.9 ns |
| V8: indirect jumps, about one for each step | 2,171 million | 1,568 million |
| V8: instructions for each | **35** | **30** |

- **Boa runs fewer steps, and each does far more.** The simplest ones are not the reason: a loop that only adds and masks costs Boa 41 instructions a step. It is the mean that is high, through calls, arrays and texts.
- **V8's figure is not a count of its bytecode.** Chromium cannot count it. Every handler ends in an indirect jump, some built-ins and calls add one, and some pairs of steps save one. In a loop whose 14 steps a round were read from V8's listing there were 14.0 such jumps a round.
- **Choosing the next opcode and going to a handler takes Boa 14 % at both.** Only a compiler takes that away.

## 4. The three largest differences that can be named

Each price is that of a small loop of our own in the same form (`loops.py`), times how often the form was counted on the site. Instructions and cycles for one use, with the plain steps around it taken off:

| | Boa: instructions | cycles | V8: instructions | cycles |
| --- | ---: | ---: | ---: | ---: |
| A text in backticks in place of one in quotes | 1,198 | 323 | 1 | 2 |
| A property's name in backticks in place of after a dot | 1,422 | 417 | 0 | 0 |
| A property's name in quotes in place of after a dot | 325 | 87 | 0 | 0 |
| A call of a function of one operator | 1,258 | 362 | 210 | 66 |
| A call of a function that picks its operator by a `switch` | 1,776 | 452 | 424 | 143 |
| An array of two in place of two variables | 2,211 | 673 | 616 | 161 |

### 1. Texts in backticks and constant names

The obfuscator of the human check writes its texts and names in backticks. Boa treats each as a template: it copies the one piece into a new text at every use, with three lists on the heap for one register. Used as a name, the new text is then a computed key: it is hashed and looked up in a table, without an inline cache. V8 sees a constant.

- **Counted at 57:** 12.8 million times. By the text of the functions, none that runs often has a value in it. `GetPropertyByName`, the opcode with the cache, runs only 44,000 times there, and the opcode for computed keys 117 million times. At 26 it does not occur; names in quotes were not counted there.
- **Calculated:** 9 % of the instructions and 5 % of the time if all are plain texts, 11 and 6 % if all are names. In the profile the opcode alone has 5.0 and 5.6 %.
- **What to build:** the compiler stores a template without a value as the constant it is, and a constant text as a key becomes a read or write by name (not a text that is a number, like `"0"`). It is a rule of the compiler, with no new opcode and nothing new at run time. For what stays a template, the lists on the heap can go too.

**Measured** (28 December, [#2167](https://github.com/preck-dev/project-sisu/issues/2167)): built as above, without the lists. servoshell of `dev` at `bdfceccb08` with the fork at `b66d35d5`, without and with the change, in turns, medians of the busiest script thread:

| | runs | time | instructions |
| --- | ---: | ---: | ---: |
| 57, before | 7 | 18.14 s | 169.8 billion |
| 57, after | 7 | 16.93 s (-6.7 %) | 154.8 billion (-8.8 %) |
| 26, before | 17 | 14.70 s | 175.9 billion |
| 26, after | 17 | 15.51 s | 176.1 billion |

57 meets the rule of section 5, so the change is kept. **26 is not faster, and its medians look slower.** Its runs are of two kinds (section 1), and more runs after the change were of the longer kind (13 of 17, before 9 of 17). Within one kind the two builds differ by at most 0.1 % in instructions; in time by nothing in the shorter kind and by 0.4 s in the longer one. At 26 the template opcode did not run, and names in quotes were not counted in a run; a text search of its scripts finds about 450 constant names and 90 plain templates (at 57: 11,400 templates). Builds without the change had the longer kind in 7 of 10 earlier runs, so we take this for chance, but it was not proved. Test262 with `-O` gave the same results before and after (45,174 passed, no panic), and again on the merged head with the fork's pull requests 186 and 188 in.

### 2. Calls of functions that are one operator

Obfuscators replace `a + b` by a call. At 57 these are small functions kept in variables and objects; at 26 one function gets the operator's number as its first value and picks it by a `switch` of eleven cases.

- **Counted:** 14.0 of 32.5 million calls at 57, and 31.4 of 47.4 million at 26, of which 30.9 are of one single function. With their steps they are 10 % of Boa's instructions at 57 and **32 % at 26**.
- **Calculated:** about 60 % of such a call is the frame and the steps inside the function. Without them, 57 loses 6 % of its instructions and 4 % of its time, 26 loses 19 % and 12 %. The rest is the caller's own steps, taken at the price of plain ones, and an assumed 100 to 130 instructions for the short way.
- **What to build:** the compiler marks a function whose body only returns one operator on its parameters, also behind a `switch` with constant cases. The call then computes the value without a frame, if both values are numbers; anything else goes the old way. So a script sees no difference, except that such a call still works where the stack is just full.
- **A second step, for 26 only:** where the number is a constant at the call and the function is never replaced, the compiler could put the operator in place of the call. That would be up to 20 % of the time of 26, but needs a proof about the variable, as `known-constants` has.

### 3. Small arrays that never leave their function

The check puts values into an array and reads them back by constants: `k = [b, a], k[1] - k[0]`, with the constants hidden.

- **Counted at 57:** 12.3 million arrays, of two values on average. By the text of the functions about 77 % are made once, only read by constants, and dropped, some 9.5 million. At 26 there are 47,000 in all.
- **Calculated:** 12 % of the instructions and 7 % of the time, with the collector's part. `small-arrays` has 3 to 4 % of that already.
- **What to build:** the compiler keeps such an array in registers. The rule: a variable of the function that no inner function sees; one array literal that runs before every read of it, without holes or spreads; every other use reads an index that is a constant inside the literal, and not as the object of a call (`k[0](x)` would hand the array on as `this`). No direct `eval` or `with`.

### Together

| | 57 | 26 |
| --- | ---: | ---: |
| Time now | 18.4 s | 15.1 s |
| 1. Texts and names | -0.9 to -1.1 s | not counted |
| 2. Calls of one operator | -0.7 s | -1.9 s |
| 3. Arrays in registers | -1.4 s | 0 |
| **After all three, by calculation** | **15.3 s** | **13.2 s** |
| V8 | 8.5 s | 3.7 s |

These are prices from small loops, where the memory is always near; the kinds of work overlap little, but that was not tried. Earlier estimates for this interpreter were too high more often than too low ([boa-speed.md](boa-speed.md), section 5). So each has a gate.

## With the pin (28 December)

The browser's pin moved from `b66d35d5` to `554f5a71` of the fork: small arrays made by one opcode (pull request 186), constant texts (187), calls of one operator (188), kept function bodies (189), small arrays in registers (190) and the higher limit for memory outside the heap (191). Both builds are servoshell of `dev` at `e8ab92a380`; they differ in the pin only. Replayed in turns on the machine of section 1, medians of the busiest script thread:

| | runs, before and after | instructions | time |
| --- | ---: | ---: | ---: |
| 57 | 5, 5 | 169.8 to 122.5 billion (**-27.9 %**) | 18.22 to 13.65 s (**-25.1 %**) |
| 26, longest kind of run | 9, 7 | 176.8 to 149.8 billion (**-15.3 %**) | 16.77 to 14.56 s (-13.1 %) |
| 26, middle kind | 5, 2 | 172.3 to 145.4 billion (-15.6 %) | 14.76 to 12.71 s (-13.9 %) |
| 26, a third kind, only after | 0, 5 | 124.1 billion | 10.61 s |

- **At 26 compare runs of one kind.** The page works by the clock. Which kind after stands against which before is taken from the distance between the kinds, which is about the same on both sides (4.5 billion). The runs that are another 25 billion shorter came with pull request 188 and are not counted as a gain. Over all 14 runs of each the medians are 176.6 to 147.5 billion and 15.24 to 13.07 s.
- **The check at 57 refuses a recording that is more than about 12 hours old** (Turnstile error 200100, and the page stops at 11 billion instructions). For these runs the clock of both browsers was set back to the time of the recording, with libfaketime.
- **Test262** with `-O`, `b66d35d5` against `554f5a71`: 45,173 passed before and 45,172 after, no panic. The one difference, `Atomics/notify/bigint/notify-all-on-loc.js`, has several threads wait for each other; run by itself it passed 10 of 10 times with each.
- **Not measured:** memory, other sites, Windows, and `dev` after `e8ab92a380`.

## 5. Recommendation

1. **Merge `small-arrays` now,** after a new run of Test262 on the newest `preck-0.22`.
2. **Then the three, in the order above,** each a topic of its own. **Each is measured by replay at 57 and 26 and kept if one of them loses 3 % of its instructions and no more time than before.** The first should show 9 %; if it shows less than 5, the prices here are wrong, and the other two are reckoned again first.
3. **Leave `added-properties`, `cached-further-up`, `string-methods`, `outer-variables` and `small-storage` on their branches.**
4. **Is the design the limit? Not yet, but it is what comes after.** With the three in, Boa would still need 1.8 times V8's time at 57 and about 3.6 times at 26. Most of that is in three places: every call costs three to four times V8's (109 and 33 ns at 57, 65 and 18 at 26, over all calls), memory is taken and given back block by block and collected without moving, and each step counts references and checks. These are ways of the whole engine, not single faults. **So the question of [weighed-again.md](boa-machine-code/weighed-again.md), section 5, a compiler or not, comes when the three are through.**

**What was not done:** position 64 and 89; Test262 on the merge of all topics; the three changes themselves. The recordings hold one visit each: the check has a new text at every visit, and its obfuscator may change its forms.
