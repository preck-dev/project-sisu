<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Hot functions through the compiler that WebAssembly already has

- **Status:** a study with a trial by hand. Nothing here changes the browser. Step 2 has been tried since: [hot-functions-translator.md](hot-functions-translator.md)
- **Date:** 1 January 2027
- **Issue:** [#561](https://github.com/preck-dev/project-sisu/issues/561). It weighs "no compiler" ([loop-and-opcodes.md](../boa-machine-code/loop-and-opcodes.md)) again, for one new way
- **Code of the trial:** branch `spike/wasm-hot-561` of the fork, on `e173b4ea`. **Not for merging**
- **Tools and figures:** [`measurements/boa-speed/hot-functions/`](../../measurements/boa-speed/hot-functions/README.md). Sites are named by their position in [the list](../../measurements/compatibility-target-sites.csv)

**In short.**

- **It can be done, and at 89 it is large.** With the two functions of its hash handed over by hand, the script thread needs **53 % fewer cycles with WebAssembly's interpreter, Pulley,** in its faster form and with the compiler's optimisations (some 45 % without them, calculated), **and 73 % fewer with machine code.** Both are upper limits.
- **Elsewhere it depends on functions that call each other.** Taken one by one, long functions that only calculate hold 58 % of the opcodes' time at 89 and little at the other 13 positions. But calls between functions that are handed over together stay in the module. Counted so, Pulley could save up to a third of the opcodes' time at 14, 15 % at 95 and 8 to 13 % at 57, **if their arrays and outer variables can live in the module; if not, nothing.** That is calculated, not tried. **For 14 step 2 has answered it since: at most 6 %, and nothing once the copying is counted** ([section 5 there](hot-functions-translator.md#5-the-second-case-the-ten-hottest-functions-at-position-14)).
- **Machine code could save more, and at every position:** by the same calculation at most 33 to 78 % of the opcodes' time, and 13 to 44 % if arrays and outer variables stay with the engine. Both take the kinds of all values as known.
- **Recommendation: step 1 now, then step 2 as a trial with an end, and no machine code.** Step 1 is another loop for Pulley, which runs WebAssembly here already: it makes the hash twice as fast as Pulley's loop of today. **It reaches builds of `dev` only, nobody who downloads:** downloads still run on SpiderMonkey, and the first release on Boa has `WebAssembly` off until content processes and their lockdown are on by default ([#2131](https://github.com/preck-dev/project-sisu/issues/2131), [download.md](download.md)). Step 2 finds out whether a program can do what was done here by hand, for the hash of 89 and for a group of functions of 14. Neither changes what a page's process may do.
- **Most of the gain at 89 needs no machine code.** Against the Pulley of steps 2 and 3, which leaves the compiler's optimisations off, machine code adds about 28 of the 73 points (73 less the calculated 45); against Pulley with them, as replayed, it adds 20. The 73 itself was measured without them; they would add about one more. That is the gain for a change in what the lockdown can promise (section 3).

## 1. Can it be done?

Yes. A function of numbers becomes a small WebAssembly module, and `preck-wasm-compiler` compiles it in its own process. Today that compiler writes bytecode for Pulley, which is data. The page's process checks that the reply belongs to what it asked for, then loads and runs it as it is. Those checks are against mix-ups, such as two replies that were crossed, and not against a compiler that was taken over ([`preck/wasm-compiler`](../../../preck/wasm-compiler/src/lib.rs)). That way needs no new right for any process.

**For machine code** the compiler would write for the processor, into the *arena* of [the note on machine code](../boa-machine-code.md#2-the-way), whose fences were tried there on Linux and Windows with a small compiler of our own. New here: Wasmtime's own code loads and runs in it. The trial ran on Linux under the ban that the lockdown uses (`PR_SET_MDWE`, and a filter that refuses `mmap` with `PROT_EXEC`):

1. The page's process maps shared memory to read and execute, then the ban goes on.
2. The compiler maps the same memory to write, and seals it against any further writer.
3. It puts the code there, and the page's process runs it where it lies.

The page's process could not write that memory, could not make other memory executable, and could not compile by itself. The hash came out right. Two things are open: the sealed memory has one writer that lives as long as the page's process, while today each module gets a compiler that ends; and Wasmtime's code in the arena was not tried on Windows.

**What has to leave the function, and what that costs:**

| | How | Cost, cycles |
| --- | --- | ---: |
| The way in and out | Numbers are copied into the module's memory and back | about 230 to 280 in machine code, 740 to 760 in Pulley, and the copying |
| A question to the engine, such as `charCodeAt` | A call out with numbers only | about 30 in machine code, 470 in Pulley |
| Objects | They stay with the engine; the module gets a number that stands for one | a question for each read or write |
| Exceptions | The module returns a code, and the engine throws | nothing until one is thrown |
| A collection | The module holds no pointers, so the collector has nothing to find in it. The engine keeps the objects alive that the module has numbers for | not measured |
| The stop for scripts | Wasmtime's epoch, as for WebAssembly today | in all figures here |
| A value of another kind than expected | The module worked on copies: throw them away and run the function in the interpreter. Right only if it has asked the engine for nothing that can be seen from outside | the lost run |

For comparison, a call from script to script costs about 300 cycles in Boa. A way into Pulley costs more than that, so there a short function gains little or nothing **by itself**; into machine code it costs about as much as the call. Between two functions that are handed over together there is no way in and out at all: the call stays in the module.

## 2. What it would win

### The hash of position 89

A block of SHA-256, written as the script of 89 has it. Cycles, medians of five runs, for three links of the same program, two series:

| | Cycles for a block | Times as fast |
| --- | ---: | ---: |
| Boa today | 149,000 to 169,000 | 1 |
| With the opcode for turned bits ([beside-calls.md](beside-calls.md)) | 126,000 to 137,000 | 1.1 to 1.3 |
| Pulley as the browser has it, without the compiler's optimisations | 121,000 to 127,000 | 1.2 to 1.4 |
| Pulley, with the compiler's optimisations | 74,000 to 77,000 | 1.9 to 2.3 |
| **Pulley with its tail loop, without optimisations** | **60,000 to 64,000** | **2.4 to 2.7** |
| **Pulley with its tail loop and optimisations** | **44,000 to 47,000** | **3.2 to 3.8** |
| Machine code that checks the kind of every value, without optimisations | 54,000 to 59,000 | 2.6 to 3.1 |
| **Machine code, kinds known, without optimisations** | **3,600 to 4,500** | **38 to 45** |
| Machine code, kinds known, with optimisations | 2,400 to 2,700 | 56 to 68 |
| V8 without compilers | 95,000 to 106,000 | 1.5 to 1.8 |
| V8 with its simple compiler only | 63,000 to 66,000 | 2.4 to 2.7 |
| V8 with all compilers | 15,000 to 16,000 | 10 to 11 |

- **Knowing the kinds is the gain, not machine code as such.** Without it machine code is about where V8's simple compiler is, and behind Pulley that has it.
- **These are upper limits.** The module was written by hand, and the trial takes for granted what a compiler would have to prove: that only the low 32 bits of each number count, that the array is dense, that nobody has changed `hash`.
- **Short texts gain less.** For texts of one or two blocks it is 4.3 to 4.7 times in machine code and 1.9 to 2.3 in Pulley with its tail loop and optimisations; the rest is the script around the hash.
- Compiling takes 3 to 6 ms, and 22 to 36 for the form with checks.

### Position 89 in the browser

Replays of one recording, today and the trial in turns, with browsers built with a recorded profile. Change of the script thread's cycles with its 95 % range, for two links of each program, five rounds each:

| | First link | Second link | Seconds of the script thread |
| --- | ---: | ---: | ---: |
| Pulley, loop of today, with optimisations | -13.9 % ± 3.2 | -32.5 % ± 7.5 | 19.7 to 17.0, 19.8 to 13.5 |
| **Pulley, tail loop, with optimisations** | **-53.0 % ± 2.7** | **-53.7 % ± 4.5** | 18.7 to 9.1, 19.2 to 9.1 |
| Machine code for the block only, without optimisations | -46.3 % ± 3.4 | -46.4 % ± 9.0 | 19.7 to 10.8, 19.8 to 10.8 |
| **Machine code for both functions, without optimisations** | **-73.3 % ± 4.0** | **-72.9 % ± 7.6** | 19.7 to 5.6, 19.8 to 5.7 |

- **Machine code was replayed without the compiler's optimisations, Pulley with them.** With them machine code would save somewhat more: by the small loops a block then costs 1,200 to 1,800 cycles less, out of some 150,000 today, so about one point of the 73.
- **Pulley's tail loop was not replayed without them.** By the small loops a block then costs some 16,000 cycles more, which would leave about 45 % in place of 53. Calculated, not tried.
- Today's thread needs 85 to 90 G cycles for it. The instructions fall by 58 % with the tail loop and by 81 % with machine code, the same in every round.
- With the loop of today the two links differ much, with the tail loop they are alike. The loop need not be the reason: the browser with the tail loop was trained for its profile with a page that hashes, the other was not, and its training has no WebAssembly. So the two rows for Pulley differ in that too. In the small loops, built without a profile, the tail loop is about twice as fast.
- Four visits asked for things that the recording does not hold: three with the second link of the tail loop's browser (1, 6 and 26 things), and the first with the second link of Pulley's loop of today (2). Their instructions are like the others'.
- The hash is the work of a human check, so a person waits for it. How much sooner the page can be used was not measured.

### The other positions, function by function

Two visits each with a browser that counts opcodes by function. Share of the opcodes' time, estimated with a fixed price for each opcode; what built-in functions, the collector and the page's own work take is not in it. "Long" means 1,000 opcodes or more for each call, so that the way in and out does not eat the gain.

| Position | Long functions without calls | Long functions with calls | Of the latter, plain opcodes |
| --- | ---: | ---: | ---: |
| **89** | **58 %** | 41 % | 17 % |
| 95 | under 1 % | 44 % | 13 % |
| 57 | under 1 % | 28 to 31 % | 10 % |
| 14 | 1 % | 11 % | 2 % |
| 100 | 3 % | 3 % | 1 % |
| 22 | 10 % | 3 % | 1 % |
| 80 | 2 % | 14 to 15 % | 5 % |
| 77 | 1 % | 18 % | 6 % |
| 63 | 1 % | 22 % | 6 % |
| 28, 56, 84, 94, 99 | 0 to 5 % | 0 to 14 % | 0 to 3 % |

A page does not always do the same work: in one of two later visits 56 had 23 % in long functions without calls.

### The other positions, with functions that call each other

The table above judges each function by itself and so leaves out short functions, which at 14 and 95 hold much of the time. Two more visits each therefore counted who calls whom. `groups.py` looks for the set of functions whose handing over saves most, with the prices of section 1: each way in from outside, each question to the engine, and nothing for a call inside the set.

**Most that could be saved, % of the opcodes' time.** The columns for Pulley take the kinds as known. First figure: arrays and outer variables live in the module, and copying them is free. Second: they stay with the engine, and each use is a question.

| Position | Pulley, each function alone | Pulley, together | Machine code, kinds checked, together | Machine code, kinds known, together |
| --- | ---: | ---: | ---: | ---: |
| 89 | 29 / 0 | 29 / 0 | 49 / 24 | 77 / 44 |
| **14** | 1 / 0 | **31 to 34 / 0** | 48 to 50 / 4 | 75 to 78 / 17 |
| 95 | 5 / 0 | 15 / 0 | 45 / 5 | 71 / 13 |
| 57 | 0 to 3 / 0 | 8 to 13 / 0 | 43 to 45 / 16 to 20 | 67 to 70 / 32 to 37 |
| 56, its two visits | 0 and 14 / 0 | 0 and 15 / 0 | 24 and 32 / 14 and 19 | 41 and 53 / 28 and 35 |
| 22, 28, 63, 77, 80, 84, 94, 99, 100 | 0 to 2 / 0 to 1 | 0 to 3 / 0 to 1 | 18 to 29 / 5 to 17 | 33 to 49 / 16 to 33 |

- **Calculated, not tried.** At 89 it can be held against the trial: 77 % for machine code, where the replays gave 73 % of the thread's cycles. For Pulley it gives 29 % where the replays gave 53: it asks for each character of a text, and the trial copied the text in at once.
- **The row for 14 is far too high.** Step 2 looked at what these functions hold: they are the inside of an interpreter that the site brings along, and its registers hold texts, objects and functions beside numbers ([section 5 there](hot-functions-translator.md#5-the-second-case-the-ten-hottest-functions-at-position-14)). What follows about 14 was written before that.
- **14 has a real group.** Some 500 functions that call each other hold 46 to 51 % of the opcodes' time behind about 100,000 ways in, with 19 to 20 million calls inside; the ten hottest hold 35 to 39 %. One of them is long and makes many of the calls; the others next to it are short, 13 to 35 opcodes for each call, and work on arrays and outer variables. So everything hangs on where those live.
- **95 has a smaller one, and not the one that equal counts suggest.** Three functions there have the number 1,078,050 in common and hold 38 % of the time. They do not call each other: the first makes that many calls of a built-in, and the other two are each called that often *by* a built-in, as with `map` or `forEach`. So two of them pay a way in each time. What does belong together is one of the two with a function of 12 opcodes and its other callers: six functions, 35 % of the time. If the loops of such built-ins were handed over too, Pulley could save 30 % at 95 in place of 15; at 14 and 57 that changes at most one point.
- **How much work that is:** by the same prices the opcodes take about 18 s at 89, 11 to 12 at 14, 8 to 9 at 57 and 3 at 95.
- **Machine code gains at all positions because its ways and questions are cheap,** and because a call inside the module costs next to nothing. The step from "checked" to "known" kinds is again a large part of it, and nothing here shows that the kinds can be known in these functions.

## 3. What it means for security

**With Pulley,** beside what WebAssembly already brings:

- **New: the translator,** from Boa's bytecode to a module. Its mistakes give wrong results, not memory faults, and no result from another page's data, as long as all of this holds:
  - **It writes WebAssembly and nothing else,** which is validated and compiled with the settings that a page's own module gets.
  - **The module works on copies in its own memory,** and each call out checks its numbers.
  - **A module's memory, and the table behind the numbers that stand for objects, belong to one realm and one call,** or are cleared before they are used again.
  - **The objects behind those numbers stay alive for the collector while the module runs,** also when a call out runs script.
  - **Values come back only through the engine's ordinary ways of making a value,** never as the engine's own bits.

  This is the difference to an ordinary compiler of scripts, where a wrong check can be a memory fault. It is lost as soon as compiled code may touch the engine's objects directly, which is what would help at 14 and 57.
- **New: the calls out,** a surface to fuzz like the bridge for WebAssembly.
- **New if it is switched on: Cranelift's optimiser.** WebAssembly in the browser is compiled without it (`OptLevel::None`), and the 53 % at 89 were measured with it. Pulley's bytecode is trusted, so a mistake of the optimiser counts like one in Pulley itself: it can be a memory fault. So step 3 leaves it off.
- **The compiler's lockdown is part of the wall.** The reply is loaded as it is, so whoever takes over the compiler reaches the page's process. That is so for WebAssembly today, and it holds with Pulley as with machine code.
- **More pages reach the compiler.** Today a page needs WebAssembly for that; then any script with a hot loop. A mistake of Cranelift or Pulley counts for more pages.
- **Switching `WebAssembly` off would no longer keep pages from the compiler,** in the first release on Boa (#2131) or by a later switch, unless hot functions are off there as well. So they have to be.
- **The turns for compiling are shared with WebAssembly:** two compilers at once in the whole browser, and two compiles for each process, running or waiting ([1990-compiler.md](../process-broker/1990-compiler.md)). One page's hot functions could make another tab's module wait.

**With machine code,** besides:

- **The ban means less.** The page's process still cannot make machine code, but new code reaches it, written by another process about scripts of the page. Whoever takes over the compiler then has machine code of their own in the page's process, not only bytecode.
- **Two rules of the earlier note do not hold for Cranelift's code.** [Its section 3](../boa-machine-code.md#3-hostile-bytecode-and-the-two-compilers) asks that no number from the script is in the code (rule 2), and that the finished code is searched for system calls and for changes of the memory keys (rule 3). Cranelift writes constants into the code, and nothing searches what it made. In their place step 4 would need a translator that puts the script's numbers into the module's memory and not into its code, and a search of Cranelift's finished code that refuses what it finds. Neither was tried. A page's own WebAssembly would stay in Pulley, since its constants are the page's choice.
- **The arena's writer stays for the whole life of the page's process,** so it can still change code that was checked and is in use. Today's compiler ends with its module. Nothing here replaces that: step 4 would have to accept it, and the arena's own audit to weigh it.
- **Experience elsewhere is mixed.** Microsoft Edge had its script compiler in a process of its own from 2017. Project Zero found several faults in that server and expected that "any other attempt to implement out-of-process JIT would encounter similar problems" [1]. Of the V8 faults with a CVE number since 2019, about 45 % were in its compilers [2]. Most of those compilers do far more than this one would.
- **Wasmtime's own faults count directly.** Its December 2026 releases mended several, among them one of high severity in Winch, a compiler that we do not use [3]. In Pulley the same kind of mistake is serious too, since its bytecode is trusted, but it does not hand out new machine code.
- **Faster and more exact loops for the page itself.** That helps measurements of time and speculative reads, in a process that may hold other sites.

**What stays:** the lockdown itself, whichever way the code came: files, network and other processes stay out of reach. It is not on by default anywhere. The process split is on by default in the window on Windows in `dev` since 1 January (#2584), not on Linux. Each module is compiled in a compiler process of its own with the split or without it. But without content processes and their lockdown the compiler's reply is loaded into the one process that holds every site, and the compiler's own lockdown does not protect that process ([download.md, section 2](download.md#2-the-points)). So steps 3 and 4 must reach nobody before both are on, and the setting itself has to see to that (step 3).

**A site can be without it.** The interpreter is always there and gives the same results, so a switch for a site, and "off" in private windows, is one question before a function is handed over. Wherever `WebAssembly` is off, the answer is no. For machine code it has to be asked before the page's process starts, because the shared memory is mapped then.

## 4. The steps, and whether it is worth it

| Step | What | Done when |
| --- | --- | --- |
| **1** | **Pulley with its tail loop, for WebAssembly itself,** and a page with WebAssembly in the training for the profile, which has none today | WebAssembly test programs take fewer cycles beyond the spread and none takes more; a loop of 100 million rounds runs on a small stack in every release build for Linux and Windows; the fuzzing of the bridge has run again for a night |
| 2 | The translator for functions of numbers, as a tool outside the browser | It translates the hash of 89 from Boa's bytecode without help, runs it at least twice as fast as Boa, and 200 processor hours of comparing results with the interpreter show no difference. It keeps the conditions of section 3, each with a test: WebAssembly only, with the settings of `config()` in `preck-wasm-compiler`; memory and object numbers of one realm and one call; objects kept alive, with a collection at every call out; values that come back checked and made in the engine's ordinary ways. Calls between translated functions stay in the module; the second case is the ten hottest functions of the group at 14, with a figure for how much of their arrays and outer variables can live in the module and what the copying costs. **If it cannot prove the kinds in the hash, it ends here.** If only the group fails, step 3 is for pages like 89 alone |
| 3 | In the browser behind a setting, off by default, with Pulley. **The setting does nothing unless content processes and their lockdown, the compiler's included, are on for the process that would run the function,** and nothing wherever `WebAssembly` is off. A release has it off under the rule of #2131, so until after the audit ([#1595](https://github.com/preck-dev/project-sisu/issues/1595)) too. Cranelift's level is `OptLevel::None`, and all other settings are those of `config()` as well | Cycles at 89 fall beyond the spread and rise nowhere; the switch for a site works. Tests with the setting on show that no function is handed over with content processes off, with content processes on but the lockdown off, and with `WebAssembly` off, while the same page with all of them on hands over the hash. A check of the packed release shows that the setting does nothing there. The Senior has read it |
| 4 | Machine code | A decision of its own, when the three conditions of [after-switch.md](../boa-machine-code/after-switch.md#5-recommendation) hold. The first, the audited lockdown as the default in the download, does not |

**What step 2 gave** ([hot-functions-translator.md](hot-functions-translator.md)): the hash of 89 is translated without help, and its kinds are proved or checked; the group of 14 fails. **Step 3 is not decided by that.** The only next step is a gate: a replay of 89 in the browser with the translator for this hash alone, off by default, two days' work at most; under 5 % fewer cycles ends it. The reason is that it helps one of our sites and can make others much slower: three random programs took 12 to 24 times as long, because large arrays were copied at every call. A rule against such losses and the rest of step 3 come only after the gate and a new decision, and then for pages like 89 alone. At most 34 to 39 % of the script thread's cycles can be saved at 89, calculated for the browser of 2 January 2027, not the 45 % of this page. How much faster the hash is, also for short texts, is in section 2 there. Pulley's tail loop gained much less there than the "twice as fast" of this page.

**Whom step 1 reaches:** every page with WebAssembly in a build of `dev`, and no download until a release on Boa has `WebAssembly` on (#2131). It can come first because it is small and the later steps are measured with it, not because anybody waits for it.

**Step 1 has one catch.** Stable Rust does not promise tail calls; Wasmtime ships this loop switched off and asks whoever turns it on to check that the compiler really makes them [4]. That is the reason for the test with the small stack. Debug builds keep the loop of today. The compiler's optimisations stay off for WebAssembly, because large modules take over a second with them ([milestone-8.md](milestone-8.md)). Steps 2 and 3 leave them off too, so that a hot function is compiled as a page's own module is. Switching them on for hot functions would be a decision of its own, with the Senior, for about 8 points at 89.

**Is it worth it? At 89 yes:** no other step found so far comes near half of the cycles there. **Against V8's and SpiderMonkey's compilers, as a general answer, no.** Their compilers win on calls, properties and objects, and at 12 slow sites SpiderMonkey with its compilers needs 8.6 s where Boa needs 54.2 ([loop-and-opcodes.md](../boa-machine-code/loop-and-opcodes.md)). Of those three this way reaches only calls, and only between functions that are handed over together. It is an answer for pages that calculate: hashes, proofs of work, perhaps pictures. Among 14 positions 89 is the one that was shown; 14 is not a second one, as step 2 found; 95 and 57 would be smaller ones and were not tried.

**Why no machine code, although it could save more:** its figures away from 89 are limits with every kind known, which nobody has shown for these functions, and its price in section 3 is certain. Step 2 gives the missing answer without that price, since the same translator would serve both.

**Another engine in Rust shows the same line from the other side.** j8 [5] has an optimising compiler for scripts; this is what its own documents say, nothing was run here.

- **What it compiles:** functions and loops that ran often enough. It starts from the kinds of value and the shapes of objects that the interpreter has seen, puts small functions into their callers, and does not make objects that nobody else sees.
- **When it goes back:** every assumption has a check. If one fails, the interpreter's frames are rebuilt and it goes on from that instruction; the next compile assumes less, and after 24 failures the function stays interpreted.
- **What it gains, against V8 without compilers:** small calls, closures and objects take about a tenth of the time, a loop of numbers a third. Arrays, sorting, texts, collections, JSON and regular expressions are 1.9 to 4.2 times *slower* than there: their time is in built-in functions, and "the JIT doesn't help them yet".
- **What that means here:** its gains on calls and objects come from code that works directly on the interpreter's frames and objects, in the same process. That is the part which the way of this page leaves out for safety. And no compiler replaces fast built-in functions.

Without its compiler j8 is no answer for the hash either: in a comparison under way (#2653) its interpreter needs 0.9 times Boa's instructions for SHA-256.

**What would change this:** more sites of the kind of 89, which `shapes.py` and `groups.py` find, would speak for steps 2 and 3 sooner. If step 3 reaches the 45 % calculated for it, step 4 could add at most about 28 points at 89. If step 2 proves the kinds in the group of 14, the case for step 4 is stronger than the one at 89.

## Sources

1. Ivan Fratric, Project Zero, [Bypassing Mitigations by Attacking JIT Server in Microsoft Edge](https://projectzero.google/2018/05/bypassing-mitigations-by-attacking-jit.html), May 2018
2. Johnathan Norman, Microsoft, [Super Duper Secure Mode](https://microsoftedge.github.io/edgevr/posts/Super-Duper-Secure-Mode/), 4 August 2021
3. Wasmtime, [security advisories](https://github.com/bytecodealliance/wasmtime/security/advisories), read on 1 January 2027; the one of high severity is GHSA-pjcp-54pf-p75p
4. Wasmtime, [Using Pulley](https://docs.wasmtime.dev/examples-pulley.html), and the head of `pulley/src/interp/tail_loop.rs` in 48.0.12
5. [j8](https://github.com/0x00-Community/j8) (BSD-3-Clause) at `50de2d9509`: `crates/j8jit/README.md`, and `jit.md` and `performance.md` of its book
