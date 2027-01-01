<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Hot functions through the compiler that WebAssembly already has

- **Status:** a study with a trial by hand. Nothing here changes the browser
- **Date:** 1 January 2027
- **Issue:** [#561](https://github.com/preck-dev/project-sisu/issues/561). It weighs "no compiler" ([loop-and-opcodes.md](../boa-machine-code/loop-and-opcodes.md)) again, for one new way
- **Code of the trial:** branch `spike/wasm-hot-561` of the fork, on `e173b4ea`. **Not for merging**
- **Tools and figures:** [`measurements/boa-speed/hot-functions/`](../../measurements/boa-speed/hot-functions/README.md). Sites are named by their position in [the list](../../measurements/compatibility-target-sites.csv)

**In short.**

- **It can be done, and at 89 it is large.** With the two functions of its hash handed over by hand, the script thread needs **53 % fewer cycles with WebAssembly's interpreter, Pulley,** in its faster form, **and 73 % fewer with machine code.** Both are upper limits.
- **But 89 stands alone.** Long functions that only calculate hold 58 % of the opcodes' time there, and at most 10 % at the other 13 positions looked at, at most of them under 4 %.
- **Recommendation: step 1 now, then step 2 as a trial with an end, and no machine code.** Step 1 is another loop for Pulley, which runs WebAssembly here already: it makes the hash twice as fast as Pulley's loop of today, and every page with WebAssembly has it. Step 2 finds out whether a program can do what was done here by hand. Neither changes what a page's process may do.
- **Most of the gain at 89 needs no machine code.** What machine code adds there is 20 of the 73 points, for a change in what the lockdown can promise (section 3).

## 1. Can it be done?

Yes. A function of numbers becomes a small WebAssembly module, and `preck-wasm-compiler` compiles it in its own process. Today that compiler writes bytecode for Pulley, which is data. The page's process checks the reply and runs it. That way needs no new right for any process.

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
| A collection | The module holds no pointers, so the collector has nothing to find in it | nothing |
| The stop for scripts | Wasmtime's epoch, as for WebAssembly today | in all figures here |
| A value of another kind than expected | The module worked on copies: throw them away and run the function in the interpreter. Right only if it has asked the engine for nothing that can be seen from outside | the lost run |

For comparison, a call from script to script costs about 300 cycles in Boa. So short functions gain nothing, and a function that calls others gains only between its calls.

## 2. What it would win

### The hash of position 89

A block of SHA-256, written as the script of 89 has it. Cycles, medians of five runs, for three links of the same program, two series:

| | Cycles for a block | Times as fast |
| --- | ---: | ---: |
| Boa today | 149,000 to 169,000 | 1 |
| With the opcode for turned bits ([beside-calls.md](beside-calls.md)) | 126,000 to 137,000 | 1.1 to 1.3 |
| Pulley as the browser has it | 121,000 to 127,000 | 1.2 to 1.4 |
| Pulley, the compiler with its optimisations | 74,000 to 77,000 | 1.9 to 2.3 |
| **Pulley with its tail loop** | **60,000 to 64,000** | **2.4 to 2.7** |
| **Pulley with both** | **44,000 to 47,000** | **3.2 to 3.8** |
| Machine code that checks the kind of every value | 54,000 to 59,000 | 2.6 to 3.1 |
| **Machine code, kinds known** | **3,600 to 4,500** | **38 to 45** |
| V8 without compilers | 95,000 to 106,000 | 1.5 to 1.8 |
| V8 with its simple compiler only | 63,000 to 66,000 | 2.4 to 2.7 |
| V8 with all compilers | 15,000 to 16,000 | 10 to 11 |

- **Knowing the kinds is the gain, not machine code as such.** Without it machine code is about where V8's simple compiler is, and behind Pulley that has it.
- **These are upper limits.** The module was written by hand, and the trial takes for granted what a compiler would have to prove: that only the low 32 bits of each number count, that the array is dense, that nobody has changed `hash`.
- **Short texts gain less.** For texts of one or two blocks it is 4.3 to 4.7 times in machine code and 1.9 to 2.3 in Pulley with both; the rest is the script around the hash.
- Compiling takes 3 to 6 ms, and 22 to 36 for the form with checks.

### Position 89 in the browser

Replays of one recording, today and the trial in turns, with browsers built with a recorded profile. Change of the script thread's cycles with its 95 % range, for two links of each program, five rounds each:

| | First link | Second link | Seconds of the script thread |
| --- | ---: | ---: | ---: |
| Pulley, loop of today, compiler with its optimisations | -13.9 % ± 3.2 | -32.5 % ± 7.5 | 19.7 to 17.0, 19.8 to 13.5 |
| **Pulley, tail loop, compiler with its optimisations** | **-53.0 % ± 2.7** | **-53.7 % ± 4.5** | 18.7 to 9.1, 19.2 to 9.1 |
| Machine code for the block only | -46.3 % ± 3.4 | -46.4 % ± 9.0 | 19.7 to 10.8, 19.8 to 10.8 |
| **Machine code for both functions** | **-73.3 % ± 4.0** | **-72.9 % ± 7.6** | 19.7 to 5.6, 19.8 to 5.7 |

- Today's thread needs 85 to 90 G cycles for it. The instructions fall by 58 % with the tail loop and by 81 % with machine code, the same in every round.
- The loop of today depends much on how the program was linked; with the tail loop the two links are alike.
- The browser with the tail loop was trained for its profile with a page that hashes; the other was not, and its training has no WebAssembly. So the two rows for Pulley differ in that too.
- Three of the visits with the second link of the tail loop's browser asked for 1, 6 and 26 things that the recording does not hold. Their instructions are like the others'.
- The hash is the work of a human check, so a person waits for it. How much sooner the page can be used was not measured.

### The other positions

Two visits each with a browser that counts opcodes by function. Share of the opcodes' time, estimated with a fixed price for each opcode. "Long" means 1,000 opcodes or more for each call, so that the way in and out does not eat the gain.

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

- These shares are the most that could be taken: the kinds of the values are not counted, and `a[i]` may be a name in an object.
- At 95 and 57, the best cases after 89, a compiler that made all plain opcodes in long functions free would save 13 and 10 % of the opcodes' time. The rest there is calls and properties, which would still go to the engine.

## 3. What it means for security

**With Pulley,** beside what WebAssembly already brings:

- **New: the translator,** from Boa's bytecode to a module. Its mistakes give wrong results, not memory faults, as long as the module works on copies in its own memory and each call out checks its numbers. This is the difference to an ordinary compiler of scripts, where a wrong check can be a memory fault. It is lost as soon as compiled code may touch the engine's objects directly, which is what would help at 14 and 57.
- **New: the calls out,** a surface to fuzz like the bridge for WebAssembly.
- **More pages reach the compiler.** Today a page needs WebAssembly for that; then any script with a hot loop. A mistake of Cranelift or Pulley counts for more pages, and the limits on compilers would be shared by both uses.

**With machine code,** besides:

- **The ban means less.** The page's process still cannot make machine code, but new code reaches it, written by another process about scripts of the page. Who takes over the compiler runs code in the page's process.
- **Experience elsewhere is mixed.** Microsoft Edge had its script compiler in a process of its own from 2017. Project Zero found several faults in that server and expected that "any other attempt to implement out-of-process JIT would encounter similar problems" [1]. Of the V8 faults with a CVE number since 2019, about 45 % were in its compilers [2]. Most of those compilers do far more than this one would.
- **Wasmtime's own faults count directly.** Its December 2026 releases mended several, among them one of high severity in Winch, a compiler that we do not use [3]. In Pulley the same kind of mistake is serious too, since its bytecode is trusted, but it does not hand out new machine code.

**What stays:** the lockdown itself, whichever way the code came: files, network and other processes stay out of reach. It is not yet on by default in the download, and with the process split off there is no separate compiler process either. So steps 3 and 4 should reach nobody before both are on.

**A site can be without it.** The interpreter is always there and gives the same results, so a switch for a site, and "off" in private windows, is one question before a function is handed over. For machine code it has to be asked before the page's process starts, because the shared memory is mapped then.

## 4. The steps, and whether it is worth it

| Step | What | Done when |
| --- | --- | --- |
| **1** | **Pulley with its tail loop, for WebAssembly itself,** and a page with WebAssembly in the training for the profile, which has none today | WebAssembly test programs take fewer cycles beyond the spread and none takes more; a loop of 100 million rounds runs on a small stack in every release build for Linux and Windows; the fuzzing of the bridge has run again for a night |
| 2 | The translator for functions of numbers, as a tool outside the browser | It translates the hash of 89 from Boa's bytecode without help, runs it at least twice as fast as Boa, and 200 processor hours of comparing results with the interpreter show no difference. **If it cannot prove the kinds in the hash, it ends here** |
| 3 | In the browser behind a setting, off by default, with Pulley | Cycles at 89 fall beyond the spread and rise nowhere; the switch for a site works; the Senior has read it |
| 4 | Machine code | A decision of its own, when the three conditions of [after-switch.md](../boa-machine-code/after-switch.md#5-recommendation) hold. The first, the audited lockdown as the default in the download, does not |

**Step 1 has one catch.** Stable Rust does not promise tail calls; Wasmtime ships this loop switched off and asks whoever turns it on to check that the compiler really makes them [4]. That is the reason for the test with the small stack. Debug builds keep the loop of today. The compiler's optimisations stay off for WebAssembly, because large modules take over a second with them ([milestone-8.md](milestone-8.md)); for a single hot function they would be on.

**Is it worth it? At 89 yes:** no other step found so far comes near half of the cycles there. **Against V8's and SpiderMonkey's compilers, as a general answer, no.** Their compilers win on calls, properties and objects, and at 12 slow sites SpiderMonkey with its compilers needs 8.6 s where Boa needs 54.2 ([loop-and-opcodes.md](../boa-machine-code/loop-and-opcodes.md)). This way reaches none of those three. It is an answer for pages that calculate: hashes, proofs of work, perhaps pictures. Among 14 positions that is one.

**Another engine in Rust shows the same line from the other side.** j8 [5] has an optimising compiler for scripts; this is what its own documents say, nothing was run here.

- **What it compiles:** functions and loops that ran often enough. It starts from the kinds of value and the shapes of objects that the interpreter has seen, puts small functions into their callers, and does not make objects that nobody else sees.
- **When it goes back:** every assumption has a check. If one fails, the interpreter's frames are rebuilt and it goes on from that instruction; the next compile assumes less, and after 24 failures the function stays interpreted.
- **What it gains, against V8 without compilers:** small calls, closures and objects take about a tenth of the time, a loop of numbers a third. Arrays, sorting, texts, collections, JSON and regular expressions are 1.9 to 4.2 times *slower* than there: their time is in built-in functions, and "the JIT doesn't help them yet".
- **What that means here:** its gains on calls and objects come from code that works directly on the interpreter's frames and objects, in the same process. That is the part which the way of this page leaves out for safety. And no compiler replaces fast built-in functions.

Without its compiler j8 is no answer for the hash either: in a comparison under way (#2653) its interpreter needs 0.9 times Boa's instructions for SHA-256.

**What would change this:** more sites of the kind of 89, which `shapes.py` finds, would speak for steps 2 and 3 sooner. If step 3 reaches what the trial shows, little is left at 89 for step 4.

## Sources

1. Ivan Fratric, Project Zero, [Bypassing Mitigations by Attacking JIT Server in Microsoft Edge](https://projectzero.google/2018/05/bypassing-mitigations-by-attacking-jit.html), May 2018
2. Johnathan Norman, Microsoft, [Super Duper Secure Mode](https://microsoftedge.github.io/edgevr/posts/Super-Duper-Secure-Mode/), 4 August 2021
3. Wasmtime, [security advisories](https://github.com/bytecodealliance/wasmtime/security/advisories), read on 1 January 2027; the one of high severity is GHSA-pjcp-54pf-p75p
4. Wasmtime, [Using Pulley](https://docs.wasmtime.dev/examples-pulley.html), and the head of `pulley/src/interp/tail_loop.rs` in 48.0.12
5. [j8](https://github.com/0x00-Community/j8) (BSD-3-Clause) at `50de2d9509`: `crates/j8jit/README.md`, and `jit.md` and `performance.md` of its book
