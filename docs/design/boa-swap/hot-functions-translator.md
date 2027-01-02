<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A translator for functions that only calculate

- **Status:** a trial outside the browser. Nothing here changes the browser. It runs on Pulley; a switch for machine code is there for one figure in section 2 only
- **Date:** 2 January 2027
- **Issue:** [#2678](https://github.com/preck-dev/project-sisu/issues/2678), step 2 of [hot-functions.md](hot-functions.md), part of [#561](https://github.com/preck-dev/project-sisu/issues/561)
- **Code:** branch `spike/translator-2678` of the fork, `core/engine/src/translate/`, on `0a32bfe36`. **Not for merging**
- **Tools and figures:** [`measurements/boa-speed/hot-functions/translator/`](../../measurements/boa-speed/hot-functions/translator/README.md). Sites are named by their position in [the list](../../measurements/compatibility-target-sites.csv)

**In short.**

- **The hash of position 89 can be translated by a program.** Its kinds are proved, or checked before each run, and nothing in the translator was written for it.
- **How much faster:** long texts 2.1 to 2.5 times as fast as Boa, the hash function alone 2.0 to 2.4, **short texts only 1.6 to 1.7, so "at least twice as fast" does not hold for them.** That is with Pulley's tail loop ([#2677](https://github.com/preck-dev/project-sisu/issues/2677)), which the browser's optimised builds have since 2 January 2027, and without the compiler's optimisations.
- **No difference from the interpreter** in 205 processor hours of random programs. Of 13 mistakes that were built in, the tests found all 13.
- **The second case fails.** The ten hottest functions at position 14 cannot live in a module of numbers; at most 6 % of the opcodes' time could be saved there, not 31 to 34 %.
- **A page can lose a lot.** Three random programs took 12 to 24 times as long with the translator, because it copied large arrays at every call.
- **Step 3 is not decided by this page.** The only next step is a gate: a replay of 89 in the browser with the translator for this hash alone, off by default, two days' work at most. Under 5 % fewer cycles ends it. At most 34 to 39 % can be expected there (section 6).

## 1. What it does

It looks at a function when it is called, with the values of that call at hand, and writes a WebAssembly module from Boa's bytecode. Wasmtime checks it and compiles it for Pulley with the settings that the browser has for a page's own module, so **without the compiler's optimisations**.

1. **It follows the kinds of all values** through the bytecode, loops and called functions included, until nothing changes: whole numbers with their bounds and their step, doubles, truth values, one certain object. `n < 64` in a loop with `n += 4` gives 0, 4 to 60.
2. **What the bytecode cannot prove is checked before each run:** that an argument, a property, an outer variable or the elements of an array are still of the kind they had, that an array has no holes, that `hash` is still the same function.
3. **It asks how much of each number is read later.** Where only the low 32 bits count and the true sum is exact, it adds in 32 bits. In the hash that is every sum.
   It also writes what the compiler only finds with its optimisations: `x >>> n | x << 32 - n` is one instruction, and elements near each other share one address.
4. **The module works on copies.** If anything is not as it was taken to be, the copies are thrown away and the interpreter runs the call from its start. A kind that was too narrow is learned, and the function is translated again, twelve times at most.
5. **An index is checked against the array's length,** unless its bounds show that it is inside. For that a function gets a second body, which is used when the arrays are long enough at the start.

It refuses what it does not know: most opcodes that make or call something, texts other than `charCodeAt` and `length`, typed arrays, arrays with holes, functions that call themselves.

## 2. The hash of position 89

**It is translated without help, and its kinds are proved or checked.** The input is the script's own form of SHA-256. The kinds of `h0` to `h7`, of the block, the table and the text are checked before a run; everything in between is proved. Nothing was written for this hash, and no name in it is known to the translator.

Cycles in user mode, medians of five runs in turns, start of the program taken off. Each program was built twice, the second time with the code moved, and three fresh copies of each build were run, because the same file can be fast or slow by the copy ([#2834](https://github.com/preck-dev/project-sisu/issues/2834)). The ranges are over these six copies; the load of the machine was 3.7 to 4.6. Times as fast as Boa in the same program:

| | Long texts | The hash function alone | Short texts, one or two blocks |
| --- | ---: | ---: | ---: |
| **Pulley with its tail loop, as the browser would compile it** | **2.13 to 2.48** | **1.99 to 2.42** | **1.58 to 1.73** |
| Pulley with its other loop, which the browser had before | 2.02 to 2.18 | 1.88 to 2.12 | 1.42 to 1.56 |
| Tail loop and the compiler's optimisations, which the browser leaves off | 2.50 to 2.86 | 2.18 to 2.69 | 1.79 to 2.01 |
| Machine code without optimisations, for comparison only | 10.4 to 11.7 | 8.6 to 10.2 | 3.4 to 3.8 |

- **So the limit of the issue, twice as fast, is reached for long texts in all six copies,** for the hash function alone in five of six (1.99 in the other), and for short texts in none.

- **That is about what the study reached by hand.** There a block of a long text took 60,000 to 64,000 cycles with the tail loop and without the compiler's optimisations, and Boa 149,000 to 169,000. Here it is 58,000 to 62,000, and Boa 129,000 to 145,000. With the optimisations the hand-written module was faster: 44,000 to 47,000, here 50,000 to 53,000.
- **The tail loop gains less here than in the study.** The module needs 10 to 13 % fewer cycles with it for long texts, though 30 % fewer instructions. In the study it was twice as fast as the other loop (a block 60,000 to 64,000 cycles against 121,000 to 127,000, without the optimisations); here the other loop needs 65,000 to 69,000. Why was not looked into. The study did not know that copies of one file can differ, and its module was another one.
- **Short texts gain less.** Each call copies the state in and out and checks it, about 1,270 cycles for the hash.
- **Looking takes about 3 ms, compiling 9 to 10** for the two functions: first the hash alone, then both together. In the first run after the program was copied they took 5 and 35.
- **It was not measured in the browser.** The study's replays at 89 (53 % fewer cycles of the script thread) are of the hand-written module.

## 3. The conditions of the study

[Section 3 of the study](hot-functions.md#3-what-it-means-for-security) says what has to hold so that a mistake of the translator gives a wrong result and nothing worse. Each has a test in `core/engine/tests/translate.rs` of the branch:

| Condition | How it is kept | The test |
| --- | --- | --- |
| WebAssembly only, compiled as a page's own module | `settings.rs` is a copy of `config()` from `preck-wasm-compiler`; a job compares the two texts. Two switches for comparing, `optimised` and `native`, depart from it. They are off unless the measuring program is asked for them, and neither the tests nor the random programs use them | A module that is wrong, and bytes that are none, are refused |
| Memory and numbers of one realm and one call | The list of objects is made anew for each call. The memory is cleared after each call, and another realm gets a module of its own | The whole memory is looked at before each run. With the clearing taken out the test fails |
| Objects stay alive | The call holds each one by an ordinary handle until its results are written. The only call out is the remainder of two doubles, which runs no script | A full collection at each way in, at each way out and at each call out |
| Values are checked and made the ordinary way | Lengths, the order of new properties, and the numbers of objects and texts are checked before anything outside is changed. Every number becomes a value by `JsValue::new` | Random words are written over the module's memory after each run: 503,536 runs, 19,879 refused as nonsense, no panic. With the check taken out, 12 of 300 programs panic |

**What this does not show:** the collections find little to do, because nothing outside can let go of an object while a module runs. Step 3 has to test this again if it adds calls out that run script.

## 4. Does it give the same results?

A program makes random scripts that calculate: loops, `switch`, calls, arrays that grow, properties that are not there yet, frozen objects, getters, changed built-ins, numbers at the edges of 32 and 53 bits. Each runs with and without the translator, and everything it can show is compared after each call: results, all variables, arrays and objects with the order of their properties, `-0`, errors.

**205.4 processor hours, 12,742,634 programs, no difference.** That is the time of the comparing itself, in three rounds and without building. Modules ran 989 million times. 4,865 of the programs were not compared, because the interpreter alone needed more than two seconds for them.

**The hours ran on Pulley's other loop,** not on the tail loop that the browser has now. The modules are the same; only what runs them differs.

**Five programs took over 20 seconds,** though with the right results. Each was run again three times, alone and with the translator, on a shared machine:

| Program | Boa alone | With the translator | As in the hours, with the test's own checks | Copied in and out |
| --- | ---: | ---: | ---: | ---: |
| 203090031672 | 1.0 to 1.5 s | **16.7 to 18.9 s** | the same | 15.8 GB in 34,162 runs |
| 301100006121 | 0.4 to 0.5 s | **8.7 to 9.3 s** | the same | 10.2 GB in 35,601 runs |
| 302070030657 | 1.1 to 1.3 s | **16.0 to 17.0 s** | the same | 18.0 GB in 71,299 runs |
| 203070033248 | 1.0 to 1.2 s | 1.6 to 1.9 s | 24.9 to 30.0 s | 14 MB in 856,815 runs |
| 303070032448 | 0.4 to 0.5 s | 0.8 s | 14.2 to 15.2 s | 11 MB in 691,236 runs |

- **The first three are a real loss, 12 to 24 times as long.** Every call copies whole arrays, 250 to 460 KB each time, however little the function does with them.
- **The last two are mostly the test's doing.** In one program of 32 it looks at the whole memory before each run. Without that they still take 1.5 to 2 times as long, with very many short runs.

**Does the comparison find mistakes?** Thirteen were built in, one at a time:

| | The mistake | Found within |
| ---: | --- | --- |
| 1 | `>>` forgets the sign | 121 programs |
| 2 | Only the low 32 bits are kept where the whole number counts | 18 |
| 3 | A product is never `-0` | 4,728 |
| 4 | An array that is one too short passes | 296 |
| 5 | After `a < b` the bound of `a` is one too small | 10 programs (a loop without an end) |
| 6 | An index counts as checked after its variable has changed | 155 |
| 7 | New properties come in the wrong order | 205 |
| 8 | The limit for calls in calls is not looked at | 31,138 |
| 9 | The step of a sum is twice too large | 759 |
| 10 | The memory is not cleared | 35 |
| 11 | What the module gives back is not checked | by the random words of section 3 |
| 12 | A rotation turns one bit too far | 26 |
| 13 | An address that two elements share is one element off | 33 |

**Number 5 showed a fault of the comparison itself.** It makes loops without an end: 44 of 300 programs did not end with it, and all 44 end without it. A module does not hear the signal that stops the interpreter, so each such program held its thread for good and the search said "nothing found" after a few dozen programs. In the long runs the same would have ended the portion with an error, so nothing was hidden there. The comparison now names such a program itself. With that, 200 programs, each in a process of its own: 24 do not end and 2 give a wrong value; without the mistake none of either. Round 1 of the hours ran before this change, and before its programs asked for the last value in front of a bound; the translator is the same in all rounds.

Number 8 needed 31,138 programs: the comparison is weak near that limit.

**What it found while the translator was written:** one real difference, in the first 33,816 programs. Near the limit for calls in calls the interpreter throws, while the module went on, because it needs no frames. Now a module runs only if all its calls would fit under the limit. There were also programs for which the analysis found no end or the module could not be written; both are refusals, not wrong results, and both are mended.

**What it does not cover:** scripts of sites, the limit for loops that the interpreter can be given, and the stop for scripts that run too long (the trial's module has Wasmtime's check for it, but nobody presses the button).

## 5. The second case: the ten hottest functions at position 14

**They cannot be translated this way, and the limit in the study (31 to 34 % of the opcodes' time) is far too high.** The ten functions hold 35 to 39 %. They are the inside of an interpreter that the site brings along: a loop over its program, two functions that read two or three bytes of it, two that read and write a register, and five of its steps.

| What they use | Can it live in the module? | What the copying costs |
| --- | --- | ---: |
| The program: 115,566 bytes, never changed | Yes, as numbers | 57,000 cycles each time |
| A list of 1,687 names, through which every property is reached, never changed | Only if the module may take it as fixed. Boa cannot say whether an array was written, so each way in would have to look at all of them | not tried; 1,687 doubles cost 53,000 cycles to check and copy, as many small whole numbers 1,000 |
| The registers, about 11 to 17 for each run | **Not as numbers.** Of the values written, 61 % are numbers, truth values or empty, 25 % texts, 14 % objects and functions | 290 for 16 whole numbers |
| The list of its functions and the other outer variables | Yes, as fixed ones, with a check each | small |

- **Copies do not fit this group.** A run has 20 to 30 steps. 13 % of the steps call a function of the page, 19 % read from an object. After a call that others can see, nobody can throw the copies away and start again. Only 23 % of the steps come before the first such call, 6 to 7 for each run.
- **So at most 6 % of the opcodes' time at 14 could be saved,** if nothing had to be copied. If the program is copied at each way in, it is a loss or nothing.
- **A small interpreter of our own shows the same** (`steps.js`). In the form of 14 the translator refuses every function at the list of names. With the names written out and registers for whole numbers only, the whole group runs in one module, 2.4 times as fast as Boa. In between it took over one short function by itself, and the script took 2.4 times as *long*: a million ways in and out.

**What would help there is another design:** one that stops in the middle of a function, writes back and goes on, keeps objects and texts as numbers that stand for them, and knows when an array has changed. That is most of what an ordinary compiler for scripts needs.

## 6. Yes or no for step 3?

**Not decided yet. Only its first gate comes next,** a replay of 89 in the browser. The trial helps one of our sites and can make others 12 to 24 times slower, so what it gains in the browser has to be known before anything else is built. If step 3 comes at all, it is for pages like 89 alone: the study set that rule before the trial, for the case that only the group of 14 fails.

**For it:**

- The kinds in the hash can be proved or checked, which was the condition for going on.
- **The gain at 89 can be large, at most 34 to 39 % of the script thread's cycles.** In the browser of 2 January 2027 the hash function alone is 43 % of them, and 65 % with the function that reads the text. At 2.13 to 2.48 times as fast, both together save 34 to 39 %; the hash function alone, at 1.99 to 2.42 times, 21 to 25 %. This is calculated: the calls counted in one replay, times the cycles for a block in the same program, against the cycles of a whole visit (three replays, load 8 to 12). Five workers of the page do the same hash and are not in these shares.
- The study had more: 53 % fewer cycles in its replays, with the compiler's optimisations and the hand-written module, and some 45 % calculated without them. The bound above takes the place of the 45 %. Why the two differ was not looked into; Boa itself needs fewer cycles for a block now than in the study.
- A mistake of the translator gives a wrong result and not a memory fault, as long as the conditions of section 3 hold. Each of them now has a test.

**Against it:**

- **It is one position of the 14 that were measured.** 95 and 57 were the smaller hopes, and both hang on the same question as 14: whether arrays and outer variables can live in the module. They were not tried; after 14 nobody should count on them.
- **Short texts gain 1.6 to 1.7 times, not twice.** A page that hashes many short texts gets less than 89 does.
- **A page can lose.** A short function that is called a million times by the interpreter made the script take 2.4 times as long (section 5), and three random programs that copy large arrays at each call took 12 to 24 times as long (section 4). Step 3 would need a rule that gives such a function back. It would have to weigh what is copied against what the function does, not only count the calls.
- It is some 6,000 lines that have to be kept in step with Boa's bytecode, and each new opcode needs a decision.

**So the only next step is the gate:** a replay of 89 in the browser with the translator for this hash alone, off by default, two days' work at most. **If the page's script thread needs less than 5 % fewer cycles, it ends there.**

Everything else waits for the gate and for a new decision after it: the rule against functions that lose (short ones, and those that copy much), and the conditions that the study names for step 3, which are off by default, only with content processes and their lockdown, and read by the Senior.

Step 1 is done: the browser's optimised builds have the tail loop since 2 January 2027. In the study's replays of 89 it made the difference between 14 and 33 % fewer cycles with the other loop and 53 and 54 % with the tail loop, all with the compiler's optimisations. In the small loops here long texts are 2.0 to 2.2 times as fast with the other loop too, short ones 1.4 to 1.6.

**No case for machine code (step 4) comes out of this.** The study said that proved kinds in the group of 14 would speak for it; they could not be proved.
