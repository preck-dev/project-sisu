<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Would a switch from Boa to v8-blood be worth it?

- **Status:** a recommendation. Nothing in the browser changes.
- **Date:** 30 December 2026
- **Issue:** [#2415](https://github.com/preck-dev/project-sisu/issues/2415). It builds on the decision about machine code, [after-switch.md](boa-machine-code/after-switch.md) (#2215).
- **Tools and every figure:** [`v8-blood/`](v8-blood/README.md)
- **What was looked at:** v8-blood (`yvescomputer/v8-blood` on GitHub) at commit `4ea6687dbe`, built with Blood 0.0.22; Boa at the pin of `dev`, `ef9bd58b`; SpiderMonkey as `dev` builds it

**In short.**

- **Recommendation: no. Do not switch, and look again only when the five conditions of [section 6](#6-recommendation) hold.**
- **Its speed is real in loops that run hot.** On 37 loops of ours it is 2.4 times as fast as Boa without its compiler and about 35 times with it. We could repeat what its README says about speed, and its count of Test262 tests that pass.
- **The scripts that sites run while they load gain little:** 48.0 s in place of 52.5 s without its compiler, 50.5 s with it, added up over 98 sites. One script at position 14 weighs heavily in that: without 14 it is 42.1 in place of 51.5 s, about what a recorded profile gives Boa too. SpiderMonkey, which our tree still has, needs 35.0 s for the same.
- **With its compiler it breaks the ban on new machine code** in the processes that show pages. **Without the compiler it breaks it too, today:** it still writes a few short pieces of machine code, and under the ban it crashes at the start.
- **It cannot be put into a browser yet.** It has no interface for a host, no `Intl` and no `WebAssembly`, and it is written for Linux on x64 only.
- **It would end the goal that every part is in Rust,** for a language that was published eight days ago and says of itself that its check of ownership still lets some unsafe programs through. 40 % of the engine's functions may use raw memory.

## 1. Speed, measured by us

One machine (Google, Intel Xeon Platinum 8581C, 32 threads, shared, a load of 17 to 29), all engines in turns, five rounds, medians of the time on the clock. v8-blood ran without a network and saw no other folder of the machine.

| Name in the tables | What it is |
| --- | --- |
| Boa | `preck-js-measure`, release build, **without** a recorded profile |
| SpiderMonkey, and "C++ only" | The same program with SpiderMonkey, with its compilers and with all of them off |
| v8-blood, and `--jitless` | Its shell, the build that its README recommends (**with** a recorded profile), with its compiler and with the interpreter alone |
| V8, and `--jitless` | Google's own build of V8's shell, 16.2.97, for comparison |

### Our hot loops

| Milliseconds | Boa | SpiderMonkey, C++ only | SpiderMonkey | v8-blood `--jitless` | v8-blood | V8 `--jitless` | V8 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Calls, `fib(27)` | 64 | 70 | 3 | 16 | 2 | 18 | 3 |
| Objects made and read | 364 | 409 | 8 | 106 | 6 | 86 | 8 |
| Arrays: `map`, `filter`, `sort` | 298 | 155 | 16 | 98 | 41 | 124 | 36 |
| JSON, written and read | 514 | 151 | 150 | 65 | 62 | 68 | 73 |
| Pairs taken out of a `Map` | 1,312 | 1,294 | 36 | 216 | 6 | 195 | 13 |
| Mixing numbers, as a human check does | 18 | 124 | 1 | 17 | under 1 | 21 | under 1 |
| **All 37, geometric mean, Boa is 1** | **1** | **1.45** | **0.03** | **0.42** | **0.03** | **0.38** | **0.03** |

- **Every engine gave the same answers.**
- **The clock of these loops has steps of 1 ms,** and many compiled loops take less. So "35 times" is rough.
- **The longest stop of the collector** with two million objects alive: Boa 114 ms, v8-blood 97 (`--jitless`) and 117, V8 24 and 4. v8-blood collects in one go, on the script's own thread. It would not mend our long pauses.

### The scripts of the target sites

The recorded scripts of the 99 heavy sites ([`boa-speed/`](../measurements/boa-speed/README.md)) with the stand-in for the page. Position 90 is left out: it runs without end on V8 and on v8-blood. 5,716 of 6,491 steps ended well on every engine and count.

| Milliseconds | Boa | SpiderMonkey, C++ only | SpiderMonkey | v8-blood `--jitless` | v8-blood | V8 `--jitless` | V8 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **98 sites, sum** | **52,503** | **48,840** | **35,013** | **47,979** | **50,458** | **24,828** | **23,240** |
| Times as fast as Boa, middle site | 1 | 1.29 | 1.56 | 1.16 | 1.17 | 2.12 | 2.28 |
| 14 | 980 | 930 | 598 | 5,871 | 6,008 | 433 | 395 |
| 22 | 333 | 299 | 260 | 458 | 446 | 162 | 163 |
| 36 | 1,046 | 604 | 611 | 990 | 904 | 502 | 382 |
| 77 | 58 | 105 | 103 | 102 | 113 | 64 | 75 |
| 78 | 132 | 147 | 149 | 165 | 136 | 79 | 77 |
| 89 | 216 | 156 | 135 | 149 | 176 | 109 | 93 |
| 95 | 597 | 545 | 231 | 402 | 434 | 206 | 152 |
| 100 | 666 | 705 | 590 | 605 | 635 | 405 | 406 |

- **On these scripts v8-blood needs about twice V8's time,** although its interpreter is level with V8's in loops. Most of these scripts are read and run once, so probably reading and compiling them is what is slow. We did not take that apart.
- **Its compiler does not help here.** The sum is 5 % higher with it.
- **At 14 one script takes 5.3 s,** where V8 `--jitless` needs 0.05 and Boa 0.15. Without position 14 the sums are 51.5 s for Boa and 42.1 s for v8-blood `--jitless`.
- **The comparison is hard on Boa:** v8-blood was built with a recorded profile and Boa was not. A profile, which our release workflow uses, made Boa 1.18 to 1.22 times faster on the recorded scripts on other machines ([boa-speed.md](boa-speed.md), and pull request #2417 for the lower figure). By that calculation the Boa of a release needs 43.0 to 44.5 s against 48.0 for v8-blood `--jitless`. **That lead is the one script at 14:** without 14 it is 42.2 to 43.7 s against 42.1, so the two are **about level**. The middle site says the same (v8-blood 1.16 times as fast as Boa, the profile 1.18 to 1.22).
- **Nine scripts on nine sites fail on v8-blood and not on V8:** eight ask for `Intl`, one for `WebAssembly`.

### What could not be run

- **The long scripts of the slowest sites.** The recorded visits of 14, 26, 57, 89 and 100 were tried in the shells, with the stand-in for the page. At 26, 89 and 100 they were still running after 60 s and were stopped, on Boa, v8-blood and V8 alike. The other two end early: 57 after 0.2 s, and 14 after 1.7 s on Boa, where the replayed visit takes about 20. v8-blood needed 6.6 s of processor time at 14. So **no whole visit and no human check was measured on v8-blood.** That would need the browser on v8-blood.
- 28, 63 and 80 are not in the recording.

### What its README claims

| The claim | Ours |
| --- | --- |
| 0.93 times Node's time on 14 small programs | 0.87 and 0.83 in two runs |
| 1.5 times Node's time on 12 libraries in the first round, 1.95 once warm | 1.62 in the first round, 1.76 once warm |
| 50,429 of 50,675 Test262 tests that it runs pass | The same: 50,429 pass, 246 fail, no crash; the 3,436 tests of `Intl` are left out |
| V8 itself expects the other 246 to fail | **Not checked.** The script that compares them with V8's own list (`v8_status.py`) ended with an error here |
| Random programs give what Node gives | 200 new ones: 186 the same, on 14 Node ran out of time, none different |
| About 90 s to build | 4 min 30 s on our machine |

With both interpreters, which the README does not show, the libraries take 1.15 (first) and 1.26 (warm) times Node's time. **The claims about speed and the count of Test262 hold.**

## 2. What a page would gain

**This section is a calculation.** The measured parts are the visits to the 12 slowest comparable sites on 30 December ([loop-and-opcodes.md](boa-machine-code/loop-and-opcodes.md)) and the replays of [after-switch.md](boa-machine-code/after-switch.md).

**Until the 12 sites can be used, all added up:**

| | Seconds | How it is known |
| --- | ---: | --- |
| Boa, ordinary build | 161.0 | Measured |
| **Boa with a recorded profile, as a release has it** | **142.5** | Measured |
| **v8-blood without its compiler** | **122 to 154** | Calculated from the ordinary build of Boa. 122 if running scripts and built-ins gain as our loops do, 154 if all script work gains only as the sites' scripts do. **146** in place of 154 if the one slow script at 14 is left out of that gain (section 1) |
| SpiderMonkey with all its compilers | 94.2 | Measured. We take it as the best that v8-blood could reach with its compiler. It is too low for that: SpiderMonkey's visits of 14 end before the long script there ([loop-and-opcodes.md](boa-machine-code/loop-and-opcodes.md), section 1) |

So against the Boa of a release a switch without the compiler would bring **between 20 s less and 11 s more, or 3 s more without that script,** over 12 sites. About half of the wait is not script at all, and no engine shortens it.

**Whole visits, replayed, seconds of the script thread.** v8-blood is V8's time without compilers, times 1.11 (our loops) to 1.73 (the sites' scripts without position 14). At 14 itself the upper factor is 1.93, with its slow script:

| Position | Boa now | V8 `--jitless` | v8-blood `--jitless`, calculated |
| ---: | ---: | ---: | ---: |
| 14 | 18.0 or 22.2 | 7.1 | 8 to 14 |
| 26 | 8.9 | 3.7 | 4 to 6 |
| 57, a human check | 13.9 | 8.5 | 9 to 15 |
| 100 | 15.7 | 3.5 | 4 to 6 |

Boa's times are the latest replays, with the pins `7d0bee8d` ([shorter-step.md](../measurements/boa-speed/shorter-step.md): 26, 100, and 14 with its two amounts of work) and `52c01cd1` ([loop-and-opcodes.md](boa-machine-code/loop-and-opcodes.md): 57). V8's are from [after-switch.md](boa-machine-code/after-switch.md).

- **Here the figures do speak for v8-blood:** at 14, 26 and 100 its interpreter could save a quarter to three quarters of the script's time. This is the room that [after-switch.md](boa-machine-code/after-switch.md#3-what-the-interpreter-can-still-win) found against V8's interpreter, and Boa's interpreter is being improved to get it.
- At 100 V8 missed more files than Boa, so its time there is too low. At 89 V8 did other work, so nothing is calculated.
- **With the compiler** the human checks would gain most, as with any compiler. That is the question of after-switch.md again, and its answer does not depend on whose compiler it is: not in a process that shows a page.

## 3. What a switch would cost

| | v8-blood today | Boa today |
| --- | --- | --- |
| **An interface for a host** | **None.** Its list of V8's files marks all 8 of `src/api` as not ported (15,784 lines in V8). It is a shell that is started with files | A Rust library; our stand-in `preck-js` sits on it |
| **Page objects with their own rules** (`window`, lists, `Location`) | None: "Lookups know no interceptors" | Built in our fork |
| **Garbage shared with the page's objects** | Not there. V8's collector for a host's objects (`cppgc`) is not ported. A host can hold single values, but a ring between a page object and its wrapper would never be freed. It does help that objects never move and that the machine's stack is searched for values | Page objects are part of Boa's own heap |
| **The ban on new machine code** | **Crashes at the start, also with `--jitless`** (tried with `PR_SET_MDWE`, the call of our lockdown). By its source it writes short pieces of machine code at run time even then: two for the machine's stack, 40 bytes together, and some for memory that threads share. They could be put into the program | Runs under it, tested in CI |
| **Windows** | Not there. It calls Linux's functions, and its compiled code follows Linux's rules for calls. Blood itself calls Windows "experimental" | Works |
| **64-bit ARM** | Not there: the same pieces are x64 code. With them ported the interpreter should run on Linux; the compiler is x64 only. Blood has no download for Windows on ARM | Rust builds for it |
| **`Intl`** | None. `localeCompare` and `toLocaleString` are approximations in English | Built in |
| **`WebAssembly`** | None, and V8's own is not ported. Wasmtime would have to be joined to it by a new bridge | Joined to Wasmtime |
| **Stopping a script** | There: a request from any thread, seen at loops and calls. A worker in an endless loop ended at once. Long sums with BigInt are not interrupted | There |
| **Memory limits** | `--max-heap-size` works, but at the limit the whole process ends; V8 does so too, but gives a host a warning first. The memory of 4,000 array buffers of 1 GiB was promised without an error, where V8 throws after 15 | Not compared |
| **Debugger** | None | None |

**Compared with the switch to Boa.** From the plan (9 December) to Boa as the default of `dev` (28 December) that took 19 days. By today 274 pull requests with "Boa" in the title are merged here, and 201 in our fork. `preck-js` has 47,000 lines and the generator's back end for Boa 2,900.

- **What could be used again:** the seam, the tests, the lists of what pages need, and the engine-independent half of the generator.
- **What would be new:** the interface inside v8-blood, a third back end of the generator, the handles, the wrappers, the join of the two collectors, the proxies of windows, the bridge to Wasmtime, `Intl`, and Windows. And all of it would cross from Rust into another language by C functions, where neither compiler checks anything.
- **We expect it to cost more than the switch to Boa did,** because Boa had an interface, `Intl` and Windows from the start. We have no figure for how much more.

## 4. What it would mean for the project

- **The goal that every part is in Rust would be given up.** The browser would swap one engine that is not Rust (SpiderMonkey) for another.
- **The language is new.** The first release on Blood's GitHub page is of 22 December, and today's is the tenth. It calls itself "early pre-alpha" with "no backward compatibility before 1.0". **Today's Blood, 0.0.28, already refuses v8-blood's source** (7 definitions; the error that it shows is about ownership); 0.0.22 is six days old. The notes of 0.0.23 say that 0.0.22 compiled some loops wrongly.
- **Our build would need two more compilers:** Blood, whose own compiler is written in Blood and comes as a finished program, and LLVM 23.
- **Nobody is known to maintain v8-blood.** One author, 435 commits between 24 and 25 December, none since. Its README says that a coding agent wrote it in about a day and a half, and calls it "an experiment, not something to run in production". We would have to own 157,000 lines in a language that nobody here knows.
- **V8's security corrections would not reach it by themselves.** V8 had about 1,600 commits in the month before v8-blood was made. A correction would have to be found among them, understood, and written again in Blood by us, while the public correction tells everybody where the fault is. For SpiderMonkey and Wasmtime we take finished corrections.
- **Licences are no obstacle.** v8-blood is under BSD-3-Clause, with parts under Boost and other permissive licences, and Blood under MIT. All can go into a program under MPL 2.0 if their notices go with it.

## 5. Safety

**The language.** Blood checks at compile time who owns a value, as Rust does. Raw memory needs a permission, `std.Unsafe`, that a function has to name. Its security policy says two things that matter here: the check "is early pre-alpha and still accepts some unsafe programs", and safety "also depends on the compiler, the runtime, `std`, LLVM and any native code".

**The engine uses little of that protection where it counts.** Functions that may use raw memory, by their own declaration ([`count_unsafe.py`](v8-blood/count_unsafe.py), tests left out):

| Part | Functions | May use raw memory |
| --- | ---: | ---: |
| Objects | 2,041 | 1,814 (89 %) |
| Built-ins | 1,151 | 1,106 (96 %) |
| Functions of the runtime, execution | 616 | 602 (98 %) |
| Inline caches, collector | 326 | 294 (90 %) |
| Compiler to machine code | 686 | 277 (40 %) |
| Interpreter | 692 | 140 (20 %) |
| Reading scripts, regular expressions, assembler | 4,438 | 108 (2 %) |
| **All** | **11,830** | **4,788 (40 %)** |

- **A value is a plain number with an address in it.** Nothing in the language says whether the object is still there. A rule in the project's documents does: no value may be kept in a `Vec`, `Map` or `Box` while something is allocated. A mistake there is a use after free that a page can reach.
- **The parts that read text are the good side:** they work on checked slices, almost without raw memory.
- **The fast build takes checks out.** `release.py` empties the test for null before each raw read and write.
- **V8's second line of defence is missing:** the V8 sandbox, which keeps a fault in the heap from reaching the rest of the process, is not ported.
- **The compiler adds the largest risk of any engine:** a wrong check in compiled code.
- **What speaks for it:** no crash in Test262, in 200 random programs or in the scripts of 98 sites. That shows that ordinary scripts run. It says nothing about scripts that are written to break it, and it has had no security review.

In Boa a value is a counted handle, and `unsafe` is the exception.

## 6. Recommendation

**Do not switch.** The reasons, in the order of their weight:

1. **It gains little where people wait,** unless its compiler runs in the process that shows the page, and that is what our lockdown forbids.
2. **It is no part for a browser yet,** and we would have to build and then keep the missing half.
3. **It moves us away from what the project is for:** Rust, and memory safety.

**If speed alone were the goal, SpiderMonkey would be the better answer:** it is faster than v8-blood on the sites' scripts, complete, maintained, and still one switch of the build away.

**Look again when all five hold:**

1. **It can be embedded:** an interface for a host, a collector that follows the host's objects, objects with rules of their own, `Intl` and `WebAssembly`.
2. **It runs under the ban on new machine code,** on Linux and Windows, on x64 and on 64-bit ARM.
3. **Blood has a stable release** that promises to keep building older source, and no known hole in its check of ownership.
4. **Somebody maintains it** and has brought V8's security corrections over within days, for at least six months. And it has had a security review.
5. **It is at least 1.5 times as fast as the Boa of that day,** without its compiler, on the scripts of the sites and on the replays of 14, 26, 57 and 100.

And the owner would have to decide first that the engine may be in another language than Rust. No work and no date follows from this list.

## 7. Ideas for Boa

Ideas only: no code of v8-blood or V8 goes into Boa. All of them are V8's, whose licence is BSD-3-Clause, and v8-blood shows that they work in an interpreter that is one loop, as Boa's is.

| | Idea | Where it comes from | What it can bring | Size |
| --- | --- | --- | --- | --- |
| **1** | **An opcode for array patterns.** `const [k, v] = pair` reads the elements of an ordinary array at once and makes no iterator, as long as no script has changed how arrays are walked. Everything else goes the way of today | V8's bytecode `ArrayDestructure` | Pairs out of a `Map` take Boa six times as long as either interpreter of V8's kind. **On the sites next to nothing:** 0.02 s of 161 at the 12 sites, counted [below](#counted-afterwards-ideas-1-and-2) | **Not built** |
| 2 | **One shared table behind the inline caches.** A place that has seen too many shapes gives its cache up in Boa, and every later read is a full search. V8 then asks one table for the whole engine, by shape and name | V8's stub cache (`src/ic/stub-cache.cc`) | **Much at position 89, little at 14, 57 and 95,** counted [below](#counted-afterwards-ideas-1-and-2) | Small: Boa has such a table for reads by key already. A change that lets reads and writes by name ask it is being measured in #2404 |
| 3 | **A call's frame written in place on the value stack** | V8's frames for its interpreter | The frame is about 250 of the 1,100 instructions of a call ([after-switch.md](boa-machine-code/after-switch.md#5-recommendation)), and calls and returns took 4.2 s of the whole visit at 14, 2.4 at 26 and 3.0 at 57 on 28 December. So **at most 1.0, 0.5 and 0.7 s** there, calculated | One large change, no small first step. So it stands last |

### Counted afterwards: ideas 1 and 2

Issue [#2426](https://github.com/preck-dev/project-sisu/issues/2426) asked for the count before anything is built. The figures are in [`heat/figures/`](../measurements/boa-speed/heat/README.md), `array-patterns.txt` and `caches-given-up.txt`.

**Idea 1 is not built: the sites hardly use array patterns.** Boa has opcodes of its own for them, so they can be told from loops. In the 36 quiet visits to the 12 sites (Boa `7d0bee8d`, 161.0 s until usable, summed over the sites):

| | Seconds, 12 sites |
| --- | ---: |
| The two opcodes that only array patterns use | **0.02** (about 10 samples in 36 visits) |
| With every opcode that patterns share with loops and spreading, as if all of it were patterns | 0.29 |
| `IteratorNext`, which patterns do not use | 1.82 |
| - of it surely `for`-`in` loops | 1.40 |
| - of it iterators of arrays | 0.08 |
| - of it not told apart | 0.34 |

- In whole replays, patterns ask for 18,590 elements at position 14, 6,881 at 57 and 43,064 at 89. At the price of an `IteratorNext` (570 to 750 ns) that is 0.01 s of 18.6 at 14 and 0.03 s of 22.7 at 89.
- The loop over the pairs of a `Map` stays six times as slow as in V8. That is true of the loop, but the patterns in it are not what these sites wait for.
- **What makes `IteratorNext` dear is `for`-`in`:** for each loop Boa copies the names of the object and of all its prototypes into a list, and puts each name into a table of those it has seen, also when the prototypes have nothing to list. A short way for ordinary objects could win a part of the 1.4 s. That is a new idea with an issue of its own to come, not part of this one.

**Idea 2 depends on the site.** Reads by name at places that had given their cache up, in replays with counters (Boa `ef9bd58b`):

| Position | Of all reads by name | Of the reads that no cache answered | Of the cycles of those |
| --- | ---: | ---: | ---: |
| 14 | 0.5 % | 16 % | 8 % |
| 57 | 0.1 % | 8 % | 3 % |
| **89** | **32 %** (6.4 of 20.4 million) | **96 %** | **89 %** |
| 95 | 1.0 % | 33 % | 9 % |

- **What they cost, calculated:** reads that no cache answers take 1.71 s of the whole replay at 89, so about 1.5 s there. At 14 it is about 0.03 s until the page can be used, at 95 about 0.01 s.
- **89 is not one of the 12 sites.** There, reads that no cache answers take 3.7 s, and 1.6 of them at position 28 alone. No count was made at 28, so the sum for the 12 sites is **not known**.
- The counting replays of 14 and 89 saw only about a quarter of the reads by name of the earlier count. The cycles hold a part of the counters' own work. So these are shares to choose by, not exact costs.

**Tried, and no gain seen: the way to the next opcode, copied into every opcode.** v8-blood reports 7 % from this together with naming every opcode in the loop. Boa names every opcode since fork pull request 210. The copying needs no change of the source, only two switches of LLVM, so we built Boa with them. The 37 loops took 4 % longer (11 rounds), and the scripts of 99 sites 1 % longer (7 rounds, whose sums lie up to 26 % apart). **It is not a full test:** the program has only 106 more indirect jumps than before, for more than 200 opcodes, so LLVM copied the way into some of them at most.

**Not proposed:** searching the machine's stack for values, taking out tests for null, and a compiler in the page's process.

## 8. What was not done

- v8-blood in a browser, on Windows or on ARM: there is nothing to run.
- An attack on it, a review of its code line by line, or a sanitizer. Section 5 is by reading and counting.
- Its own 1,094 unit tests and V8's `mjsunit`.
- Boa with a recorded profile on this machine.
- A quiet machine. Other builds ran beside the measurements. The engines ran in turns, and the five sums of one engine lie up to 18 % apart, with all engines slow or fast in the same rounds. The scripts of the sites ran four processes at a time.

## Sources

Read on 30 December 2026.

1. v8-blood at `4ea6687dbe`: `README.md`, `docs/STATUS.md`, `docs/DEPARTURES.md`, `docs/ARCHITECTURE.md`, `docs/BLOOD_NOTES.md`, `docs/LEDGER.tsv`, `tools/build/`, and parts of `src/`
2. Blood: <https://blood-lang.org/>, its security policy at `v0.0.22` (`.github/SECURITY.md` in `anomalyco/blood`), and the notes of the releases 0.0.22 to 0.0.28
3. V8 at `9fc977801e`, the commit that v8-blood was made from: `src/interpreter/bytecodes.h`
