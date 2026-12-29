<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Machine code for scripts, weighed again on the slow sites

- **Status:** a recommendation. Nothing of it is in the browser, and no compiler goes in before the Senior has read sections 4 and 5.
- **Date:** 27 December 2026
- **Issue:** [#2110](https://github.com/preck-dev/project-sisu/issues/2110). It continues [boa-machine-code.md](../boa-machine-code.md), called "the note" below.
- **Tools and every figure:** [`again/`](again/README.md)

**In short.**

- **Recommendation: no compiler before the switch to Boa. First the interpreter; after the switch, decide again.** The gate for the switch does not need a compiler: its two lines on speed compare with SpiderMonkey *without* its compilers, and are met ([gate.md](../boa-swap/gate.md), lines 4 and 5).
- **On these sites a compiler would be worth more than the note said: about 1.5 to 1.7 times** for a simple one on Boa as it is, against 1.2 to 1.3 on a first visit to all heavy sites, reckoned the same way. Here nearly all the time is running.
- **But the interpreter can still win as much, and needs no new process and no new permission.** V8 with every compiler off makes no machine code at run time, and needs half of Boa's time at one of these sites and a third at another.
- **Machine code of the usual libraries, made with the browser, is not worth it.** The human check has new text at every visit, and the shared library that runs most had 0.2 % of its functions' text left after four days.
- **If a compiler comes, it is the small one in a process of its own,** as the note designed it. The ban on new machine code stays on in the content process, but the compiler becomes a part of what the ban rests on.

## 1. What a simple compiler brings on these sites

### Two other engines, with their compilers off step by step

SpiderMonkey and V8 can switch their compilers off one at a time. That shows what each step is worth on the real scripts, without building anything. Seconds of processor time of the page's script thread, median (lowest to highest), the engines in turn on one shared machine (AMD Ryzen 7 5800X, 16 threads, a load of 2 to 14). Five visits each at 57, 64 and 26:

| | 57, one human check | 64, one human check | 26 | 89, its check alone |
| --- | ---: | ---: | ---: | ---: |
| **Boa,** with fork pull requests 179 and 180 | **17.2** (16.7 to 18.6) | **21.9** (19.9 to 23.4) | **14.8** (12.0 to 15.9) | **40.8** (one visit) |
| SpiderMonkey, interpreter in C++ only | 17.6 (16.1 to 18.8) | 18.2 (17.7 to 19.9) | 11.7 (10.7 to 13.1) | 30.3 (one visit) |
| ... with its generated interpreter and inline caches | 9.7 (9.6 to 10.5) | 9.3 (9.1 to 11.1) | 5.6 (4.9 to 6.8) | 17.1 (16.0 to 17.4) |
| ... **with its simple compiler** | **4.4** (4.2 to 5.2) | **4.4** (4.1 to 5.0) | **2.7** (2.6 to 2.8) | **6.7** (6.6 to 7.0) |
| ... with all compilers | 1.6 (1.5 to 1.8) | 1.5 (1.3 to 1.9) | 2.1 (1.9 to 2.2) | 1.3 (1.2 to 1.3) |
| V8, **no machine code made at run time** (`--jitless`) | **8.8** (7.8 to 9.0) | refused | **4.5** (4.0 to 5.1) | 4.7 (4.4 to 5.2) |
| ... with its simple compiler | 4.2 (3.8 to 4.8) | refused | 2.7 (2.6 to 3.6) | 2.4 (2.2 to 2.8) |
| ... with all compilers | 1.5 (1.4 to 1.8) | refused | 1.8 (1.6 to 2.1) | 0.5 (0.5 to 0.5) |

- **A simple compiler is worth about 2 times over an interpreter that is good already:** 2.1 to 2.6 in SpiderMonkey, 1.7 to 2.1 in V8.
- **The good interpreter is worth as much:** 1.8 to 2.1 times over SpiderMonkey's plain one.
- **Together they are SpiderMonkey's 4.0 to 4.5 times,** and it takes both. The optimising compilers bring another 2.7 to 5 times on three of the sites. A simple compiler does not bring that.
- **What this does not show.** These are other engines, with other objects, texts and collectors. V8's rows are another browser, which a site may give other work. The pages looked alike at 57 and 26, and the two engines with all their compilers need about the same there. **At 89 V8 needs less than half of SpiderMonkey's time even with all compilers, so its rows there may be less work** and are used for nothing below. At 64 the site refused Chromium at once.
- **Position 89** shows its check alone, or the same check over the site's page, and then there is more to run. The table has the visits with the check alone: three for each of the lower rows of SpiderMonkey, five for V8. In eight visits each with the site's page under the check, Boa took 45.5 s and SpiderMonkey's C++ interpreter 33.7 s. Its workers are left out: they search for a number by chance, and took 0 to 37 s with Boa alone.
- **Position 38** shows no check to this machine.

### The same question asked of Boa's own profile

Samples of the script threads, in the groups of the note's section 1. Positions 57 and 64 are the build above; 26 and 89 are an older one, without 179 and 180.

| Share of the time | 57 | 64 | 26 | 89 |
| --- | ---: | ---: | ---: | ---: |
| 1. The loop of the machine | 34.0 % | 32.8 % | 28.5 % | 28.9 % |
| 2. Handlers of the other opcodes | 9.4 % | 9.2 % | 8.5 % | 15.8 % |
| 3. Calls and their frames | 8.9 % | 8.1 % | 11.6 % | 1.8 % |
| 4. Inline caches, keys, kinds of values | 3.8 % | 4.4 % | 7.7 % | 5.5 % |
| 5. Properties looked up in tables | 7.6 % | 8.7 % | 8.4 % | 21.7 % |
| 6. Environments | 3.8 % | 3.4 % | 1.9 % | 1.3 % |
| The collector | 10.6 % | 11.3 % | 7.4 % | 6.3 % |
| The rest: memory, texts, built-ins, parser, the browser | 21.9 % | 22.1 % | 26.0 % | 18.7 % |
| **Times shorter, 1 to 3 as machine code: a simple compiler** | **1.62** | **1.57** | **1.55** | **1.51** |
| **1 to 4 as machine code: with inline caches** | **1.69** | **1.66** | **1.70** | **1.61** |
| 1 to 6 as machine code: a limit and no estimate | 1.97 | 1.94 | 1.95 | 2.21 |
| 1 to 6 cost nothing (not possible) | 3.1 | 3.0 | 3.0 | 4.0 |

"As machine code" means at the speed of the note's experiment, where the code took 3.5 ns for a round that took the interpreter 12.9: 1 / 3.7. That was a loop of simple opcodes. For calls and properties it is a guess, and a kind one.

**So a simple compiler on today's Boa would bring about 1.5 to 1.7 times, not SpiderMonkey's 4 and more,** because the collector, the memory, the texts and the built-ins stay as they are. The human check would still take about 10 to 14 s where SpiderMonkey needs under 2.

## 2. What the interpreter can still win

Seven small loops of our own in the shapes of these sites ([`shapes.js`](again/shapes.js)). Milliseconds, median of five rounds; every checksum agreed:

| | Boa | SpiderMonkey, C++ only | V8, `--jitless` | Boa against V8 | SpiderMonkey, simple compiler |
| --- | ---: | ---: | ---: | ---: | ---: |
| `objects`: made, read, written | 75.7 | 44.4 | 9.2 | **8.2** | 3.7 |
| `decode`: a text, letter by letter | 60.5 | 32.0 | 11.3 | **5.4** | 5.4 |
| `calls`: through a small array and a `switch` | 30.7 | 38.4 | 7.7 | **4.0** | 3.0 |
| `steps`: a `switch` over the letters of a text | 59.1 | 77.1 | 22.9 | 2.6 | 10.3 |
| `sha256`: over ordinary arrays | 23.8 | 42.9 | 12.3 | 1.9 | 5.4 |
| `mixing`: shifts and masks | 11.2 | 30.6 | 7.8 | 1.4 | 4.1 |
| `loop`: the note's experiment | 32.1 | 133.7 | 25.0 | 1.3 | 12.6 |

**In plain arithmetic Boa is near the best interpreter there is. In objects, texts and calls it is 4 to 8 times behind,** and none of that needs a compiler. Going from one opcode to the next, which only a compiler takes away, is 7 % of the check.

What the profiles of these loops name, each a topic of its own in the fork:

1. **Adding a property to an object is not cached.** The inline cache of `o.x = v` only knows properties that the object has. In `objects`, where each constructor adds two, 29 % of the time is in that opcode, most of it on the slow way with its look-ups in tables. Tried since in [#2132](https://github.com/preck-dev/project-sisu/issues/2132): `objects` takes 48 ms in place of 65 and the four sites gain nothing that shows. Merged after all with issue 2298, for another site ([boa-speed.md](../boa-speed.md), section 5).
2. **Methods of a text** (`charCodeAt`, `fromCharCode`) and **calls:** [#2099](https://github.com/preck-dev/project-sisu/issues/2099) has both.
3. **Short-lived small arrays:** making and filling them is 28 % of `calls`. Young collections are 14 % of the loop. Tried since in [#2133](https://github.com/preck-dev/project-sisu/issues/2133): `calls` takes 9 % less time, visits to positions 57 and 64 showed no gain. Repeated without a network, 57 takes 4 % less time ([boa-speed-against-v8.md](../boa-speed-against-v8.md), section 2).
4. **Writes to elements of an array,** at 89: [#2101](https://github.com/preck-dev/project-sisu/issues/2101).

How much of V8's lead Boa can reach is not known. V8's interpreter does not count references, moves young objects instead of freeing them one by one, and has most built-ins in the same generated code; Boa would keep its own ways there. Half of the way to V8 would be about 13 s at 57, in place of 17.

## 3. Two ways to have machine code

| | A compiler in a process of its own | Machine code made when the browser is built |
| --- | --- | --- |
| What it can speed up | Every script that gets hot | Only what is known at the build: the interpreter itself, and libraries whose text is exactly the same |
| On the human check (57, 64) | 1.5 to 1.7 times (section 1) | **Libraries: nothing.** Two visits had 1 of 1,033 functions in common |
| On a first visit to all heavy sites | 1.2 to 1.3 times (the note) | **Libraries: about 1.1 times at most,** and only on the day of the build (below) |
| New process, new permission | A process for each content process; memory for code that is mapped once | None |
| New risk | Section 4 | Section 4 |
| Work | 6,000 to 10,000 lines for x86-64, a third more for aarch64 (the note), and the lockdown's part | For the interpreter: the topics of section 2, and no new machinery. For libraries: the same compiler as on the left, and also a store, a look-up and a collection to keep fresh |

**The usual libraries, counted.** The scripts of 98 of the 99 heavy sites of the recording of 23 December ran in V8, which says how often each piece ran ([`shared.py`](again/shared.py)). Position 90 is left out, because its scripts do not end there. Work is characters of source times runs. One company's pages in several countries count as one site.

| A function whose exact text is on | Share of all work | Mean of the sites | Middle site |
| --- | ---: | ---: | ---: |
| 2 sites or more | 32.6 % | 39.9 % | 28.8 % |
| 3 or more | 23.4 % | 25.9 % | 7.3 % |
| 5 or more | 20.1 % | 18.6 % | 2.5 % |

- **It would be about 1.1 times at most.** A simple compiler takes about 21 % off a first visit (1.26 times in the note), one with inline caches about 25 % (1.34). If the browser knew every function that two or more sites share, 40 % of the work, that would be 1.09 and 1.11 times. With those of three or more sites it is 1.06 and 1.07.
- **And it is stale within days.** Over half of the 32.6 % is one library, reCAPTCHA, on seven sites. Of the 2,764 functions in its release of four days before, today's has 21, 0.2 % of the text: each release gets new short names. A browser is weeks old when it is used.

**The interpreter's hot parts, made at the build.** This is what V8's `--jitless` is: its handlers and built-ins are machine code inside the signed program [1][2]. Boa's are too, since Rust compiles them. The difference is in what they do (section 2), not in when they are made. Handlers written in assembler would be a next step, for each processor, in unsafe code; with 7 % between the opcodes they are not where to begin.

**A third way was read and not tried:** partial evaluation makes the code out of the interpreter itself, so nobody writes a piece for each opcode. It gave SpiderMonkey's portable interpreter 2.17 times on Octane, and Lua's 1.84 [3]. It needs the scripts at the build, and its tool writes WebAssembly. The same paper has the steps on a native machine: 2.6 times for the generated interpreter with inline caches, 2.1 more for the simple compiler, 3.9 more for the optimising one, which agrees with section 1.

## 4. What each means for the ban on new machine code

Today no content process on Boa can get new machine code: `PR_SET_MDWE` and the filter's rule on Linux, `ProhibitDynamicCode` on Windows. Whoever takes one over can only run what is in the program already, in an order of his own.

### The compiler in a process of its own, step by step

"He" is somebody who has taken over the content process, unless the row says otherwise.

| Step | What changes for the ban | What he gains |
| --- | --- | --- |
| 1. The first process maps an empty arena to read and execute, before the lockdown | One executable mapping more. No permission more: afterwards nothing can be mapped to execute, as today | Nothing yet. He cannot write to it, and it is empty |
| 2. The content process asks once for a compiler; the first process starts it | Nothing | One more process that he can have started, and its memory |
| 3. It sends the opcodes of a hot block | Nothing | He chooses the order of the pieces and four small numbers in them. The pieces do no more than the interpreter does for him already. **New: executable bytes that he has a hand in,** and can jump into the middle of. The limits and the search for forbidden instructions make this harder; they prove nothing |
| 4. The compiler checks, writes, and answers with a place | **The ban now rests on the compiler too.** It is the only one that can write what the content process runs | If a fault in its reader lets him take it over: **any machine code in this one content process, which is just what the ban refuses.** Not another content process, and no file or network: the filter and the token stay |
| 5. The content process calls the code | Addresses of code now lie in ordinary memory, one for each block | An address that he can overwrite. Tables of methods are such addresses today. On Windows, Control Flow Guard takes new executable memory for a valid target at every byte unless told otherwise [4]; whether that holds for a mapped section was not tried |
| 6. The code reads and writes Boa's objects | The ban says nothing about this | **This row needs no takeover.** A wrong check in one piece is a fault of memory safety that a plain page can reach. Today that code is Rust, with the unsafe places marked. **This is the largest new risk of the whole way** |

- **How large is row 6?** About 45 % of the security faults reported for V8 since 2019 had to do with its compilers, by Microsoft's count [5]. Most of what makes those hard, code that assumes kinds of values and takes the assumption back, is not in a simple compiler. Inline caches are the part of ours that comes nearest: they skip a look-up because of what was seen before.
- **What stays in every case:** the walls around the process. Machine code of his own lets him use a fault in the kernel or measure memory by its timing more easily; it opens no door by itself.
- **With the process split off,** pages run in the first process. A compiler would then be a way into the whole browser, so it must stay off there.
- **What [#1990](https://github.com/preck-dev/project-sisu/issues/1990) gives, and what not.** The first process can already start a compiler for a content process, give the two their channel and end it ([check 68](../process-broker/1990-compiler.md)). That one ends after a single module, and what it hands over is bytecode for an interpreter: rows 1, 5 and 6 are new. It also shares no memory. Ending after one block is not possible here at some 128 blocks a page, so this compiler lives as long as its content process and reads many messages from it. That makes row 4 weaker than #1990 is.

### Machine code made at the build, step by step

| Step | What changes for the ban | What he gains |
| --- | --- | --- |
| 1. The interpreter is changed, in Rust | Nothing | Nothing |
| 2. Handlers in assembler, if ever | Nothing: they are in the signed program | Nothing after a takeover. A wrong handler is row 6 above |
| 3. Code for known libraries in the program | Nothing | More code to pick useful pieces from, the same in every copy of the browser. The pieces are ours and not his choice |
| 4. The browser takes the stored code for a script | Nothing | If the match is by a short hash, a page could have code run that belongs to another text. The whole text has to be compared. The pieces themselves are row 6 above |

**So the second way leaves the ban whole, and the first leaves it whole in the content process but adds a process that it depends on.**

## 5. Recommendation

1. **Before the switch: no compiler.** The gate's lines on speed are met without one. The compiler would be the largest piece of unsafe code of ours, and would arrive just as every page moves to a new engine.
2. **Now, and beside the milestones: the interpreter,** in the order of section 2. Four topics in the fork, each of the size of those merged this week, each measured on 26, 57, 64 and 89 and kept only if a site gains 3 %. Whatever they do for properties and calls, a compiler would need too. **Done since:** [boa-speed-against-v8.md](../boa-speed-against-v8.md) has the four together and the three topics that come next.
3. **After the switch, decide again,** when both hold:
   - the interpreter's topics are through, or two in a row brought less than 3 % on every one of the four sites;
   - sites are still over 3 s later than on SpiderMonkey with its compilers, and the profile shows running as the cause.
4. **If it is yes then,** in these steps, each a pull request that can stop the rest:

   | Step | Size (an estimate) | Goes on if |
   | --- | --- | --- |
   | a. The arena and the long-lived compiler process, with no compiler in it | 1,000 to 1,500 lines, in the lockdown and the first process | the Senior agrees, on Linux and Windows |
   | b. Loop and simple opcodes, off by default | 2,000 to 3,000 lines | 57 and 64 gain 1.25 times |
   | c. Calls, and inline caches for properties | 4,000 to 7,000 lines | 57 and 64 gain 1.6 times in all |
   | d. aarch64 | a third of b and c | |

   Every step runs the random programs that hold two ways of running against each other. Steps b and c together are the note's 6,000 to 10,000 lines.
5. **Never: a compiler inside the content process.** It would end the ban. **And no machine code for libraries** (section 3).

**What a person will notice until then.** The human check at 57 and 64 takes 17 to 22 s of processor time on Boa, and under 2 s on SpiderMonkey. The best interpreter that was measured needs 9 s at 57; how near Boa gets is open. SpiderMonkey and V8 get to 4 s with a simple compiler on top, and under 2 s only with an optimising one, which nobody proposes here.

**What the Senior is asked:**

1. Is row 4 acceptable, a compiler that lives as long as its content process and reads many messages from it, when #1990 was built to end after one?
2. Is row 6 a price that we would pay at all, and what would have to be shown first: the random programs, a checker of finished code, both?
3. Must Control Flow Guard and the shadow stack be settled for the arena in step a, before there is any code in it?

## Sources

Read on 27 December 2026.

1. V8, "JIT-less V8": <https://v8.dev/blog/jitless>
2. V8, "Ignition: V8's Bytecode Interpreter": <https://chromium.googlesource.com/v8/v8/+/refs/heads/main/docs/interpreter/interpreter-ignition.md>
3. Chris Fallin and Maxwell Bernstein, "Partial Evaluation, Whole-Program Compilation", PLDI 2025, sections 6.3 and 6.4: <https://cfallin.org/pubs/pldi2025_weval.pdf>
4. Microsoft, "Control Flow Guard for platform security": <https://learn.microsoft.com/en-us/windows/win32/secbp/control-flow-guard>
5. Microsoft Edge, "Super Duper Secure Mode", 2021: <https://microsoftedge.github.io/edgevr/posts/Super-Duper-Secure-Mode/>
