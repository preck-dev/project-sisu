<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Machine code for scripts, made outside the page's process

- **Status:** proposed. No compiler is built, and none is to be written before the Senior has read this.
- **Date:** 24 December 2026
- **Issue:** [#1212](https://github.com/preck-dev/project-sisu/issues/1212), a part of [#561](https://github.com/preck-dev/project-sisu/issues/561): step 8 and invention F of [boa-speed.md](boa-speed.md)
- **Builds on:** [process-lockdown-linux.md](process-lockdown-linux.md), [process-lockdown-windows.md](process-lockdown-windows.md), [boa-swap.md, 4.8](boa-swap.md#48-no-new-machine-code)
- **The experiment:** [`boa-machine-code/probe`](boa-machine-code/probe); the count: [`boa-machine-code/count`](boa-machine-code/count/README.md)
- **Weighed again on 27 December 2026** with the sites that are far slower on Boa ([#2110](https://github.com/preck-dev/project-sisu/issues/2110)): [weighed-again.md](boa-machine-code/weighed-again.md). There a simple compiler is worth 1.5 to 1.7 times, and the answer is still "not before the switch": the interpreter can win as much first. It also goes through what each way means for the ban, step by step.
- **Decided after the switch, 28 December 2026** ([#2215](https://github.com/preck-dev/project-sisu/issues/2215)): [after-switch.md](boa-machine-code/after-switch.md). Still no compiler: on the ten slowest sites most of the distance is the interpreter's. It names the first step, and three conditions for deciding again.

**In short.**

- **On pages a compiler is not worth it now: 1.2 to 1.3 times on a first visit.** That is under the 1.3 of the issue for a simple compiler (1.22 to 1.26), and about there for one with inline caches (1.29 to 1.34). Hot code is not what is missing: 93% of what a page runs is in functions and loops that run over a hundred times. But only a quarter of a visit's instructions are work that a simple compiler takes away (section 1).
- **On the six hot loops it is 1.5 to 1.7 times for their sum:** 6 times on `fib`, 1.6 to 2.3 on `sieve`, `objects` and `arrays`, and next to nothing on `strings` and `json`, which are built-in functions. The 56 times that SpiderMonkey is ahead there need an optimising compiler, not a simple one.
- **The way is open, and cheap.** A content process can run code that another process writes, without ever being able to make or change code itself. The ban on new machine code stays on, on Linux and on Windows, and no new permission is needed after the start. There and back, with the compiling, takes 17 to 19 µs on Linux and 37 µs on Windows for a small loop, and 28 to 66 µs for a block of the usual size (section 4).
- **If it is built, then with a small compiler of our own** and not with Cranelift, which needs 70 to 95 times as long for the same block (section 3).
- **Recommendation: not now.** First the work on properties, which is worth more on pages than the compiler and needs no new process; then count again (section 5).

## 1. The most that it can bring

### Which code is hot

The counter, the rules of the groups below, their full output and how to count again are in [`boa-machine-code/count`](boa-machine-code/count/README.md). The build is Boa's `preck-0.22` of that morning (`8a98813e`) with the topics `late-parse-switch` (`9fae1d76`), `lean-calls` (`e5443e7e`) and `plain-get` (`ea2cacfc`) merged into it. That merge was local and is not in the public fork; the four commits are, and merging them again gives the same files.

The build has a counter in each block of code: its calls and its jumps back so far. An opcode counts as hot when its block was over the limit at that moment, so when a compiler that starts at the limit would have had the code ready. All 99 heavy sites of the second recording, first visit, the steps that count, 24 December 2026:

| Over so many calls and rounds | Share of all opcodes | On the middle site | Blocks of code, all sites | Opcodes in them |
| ---: | ---: | ---: | ---: | ---: |
| 0 (all) | 100% | 100% | 256,011 | 30,955,746 |
| 10 | 96.9% | 92.9% | 38,274 | 9,493,668 |
| **100** | **92.8%** | **82.9%** | **12,639** | **2,017,813** |
| 1,000 | 82.0% | 52.5% | 3,169 | 815,889 |
| 10,000 | 59.1% | 17.5% | 847 | 179,033 |

- 1,069 million opcodes run. Four sites have a third of them (positions 175, 135, 76 and 174), and there nearly everything is hot; on the middle site it is less.
- At a limit of 100 there is little to compile: 128 blocks for each site, with 160 opcodes each.
- In the six hot loops 100% runs over the limit of 100, and 98.5% over 10,000.

So the share of hot code does not limit a compiler. What limits it is what the code does.

### What a compiler takes away

The profile of the same 99 sites, first visit (Callgrind, 364,096 million instructions; the build is that of the counter without the counter). Running is 54.8% of it, 187 instructions for each opcode. By the functions in which the instructions are (which function is in which group: `GROUPS` in [`bound.py`](boa-machine-code/count/bound.py)):

| | Share of the visit | Together | For each opcode |
| --- | ---: | ---: | ---: |
| 1. The loop of the machine, with the simple opcodes in it | 12.0% | 12.0% | 41 |
| 2. The handlers of the other opcodes | 8.7% | 20.7% | 30 |
| 3. Calls and their frames | 4.3% | 25.0% | 15 |
| 4. Inline caches, kinds of values, keys | 5.4% | 30.4% | 18 |
| 5. Properties looked up in tables | 10.3% | 40.7% | 35 |
| 6. Environments | 1.2% | 41.9% | 4 |
| The rest of running: built-in functions, the collector, memory, texts | 12.9% | 54.8% | 45 |

A compiler that writes one fixed piece of code for each opcode takes away 1 to 3. One that also has inline caches in its code takes away most of 4 and a part of 5. The rest is called from the code as it is called from the interpreter. The code itself costs about 11 instructions for each opcode (counted in section 4).

**A first visit, times fewer instructions:**

| Taken away in hot code | 93% is hot (limit 100) | 82% is hot (limit 1,000) |
| --- | ---: | ---: |
| 1 to 3: a simple compiler | **1.26** | **1.22** |
| 1 to 4: with inline caches | **1.34** | **1.29** |
| 1 to 6: every property and every variable is found by the code itself | 1.57 | 1.47 |
| All of running costs nothing (not possible: built-in functions and the collector stay) | 2.04 | 1.82 |

The first three rows count 10 instructions for each opcode of the code, the last none.

**So on pages it is 1.2 to 1.3 times, and that is under the 1.3 of the issue for a simple compiler and about there for one with inline caches.** Row three is a limit and no estimate.

- **These are instructions and not time.** Code that jumps less also waits less for the processor's guesses, so the time can gain more than the count. The figures of others say that it does not change the picture:
  - Boa's list on SpiderMonkey: 42,280 ms without its compilers and 32,226 ms with all three, so **1.31 times** on a first visit ([boa-speed.md, section 2](boa-speed.md#the-second-recording-23-december-2026)).
  - V8's simple compiler, Sparkplug: "improvements on the order of around 5–15%" of V8's time on recorded pages [1].
- **A later visit** runs the same scripts, and Boa keeps nothing between two visits. So the figures are the same. Once compiled bytecode is kept (step 7 of the plan), running is a larger share and the gain grows with it; the limit is then that of running alone.
- **What waits:** the code comes from another process, and the interpreter goes on until it is there. This is not in the figures and makes them a little smaller.

### Hot loops

The same count for the six loops, each in a run of its own. The instructions are those of today's `dev` (Boa at `dd43ee7f`), the opcodes those of the counter's build. The numbers of the groups are those of the table above, and the last three columns count the code itself at 10 instructions for each opcode, as above. Everything counts as hot: over the limit of 100 it is 99.5% or more in each of them.

| | Instructions, millions | Opcodes, millions | 1 to 3 | 4 | 5 and 6 | The rest | Without 1 to 3 | Without 1 to 4 | Without 1 to 6 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `fib` | 838 | 11.8 | 97.3% | 1.3% | 0.0% | 1.4% | **5.97** | **6.47** | 6.47 |
| `sieve` | 9,984 | 87.6 | 51.5% | 13.1% | 5.8% | 29.6% | **1.75** | **2.26** | 2.60 |
| `objects` | 10,010 | 37.8 | 39.7% | 10.1% | 41.0% | 9.3% | **1.56** | **1.85** | 7.67 |
| `arrays` | 5,183 | 31.1 | 52.7% | 4.2% | 17.4% | 25.7% | **1.88** | **2.04** | 3.15 |
| `strings` | 1,670 | 2.6 | 12.2% | 7.6% | 36.6% | 43.7% | **1.12** | **1.22** | 2.21 |
| `json` | 6,326 | 0.7 | 1.2% | 2.6% | 15.9% | 80.3% | **1.01** | **1.04** | 1.24 |
| **All six** | 34,010 | 171.6 | 38.0% | 8.3% | 21.2% | 32.5% | **1.49** | **1.70** | 2.67 |

- **A simple compiler brings 1.5 times on the sum, one with inline caches 1.7.** That is more than on pages, and far from the 56 times by which SpiderMonkey is ahead: its code is made for the kinds of values that it has seen, keeps them in the processor's registers, and leaves out checks and calls. That is a second level, not this one.
- `objects` shows where the room is: finding its properties without the tables is worth more there than everything else together.
- As for the pages, these are instructions. The simple loop of section 4 runs 3.1 to 3.8 times faster by the clock.

## 2. The way

### Who does what

Three processes. The first process and the content process are there today; the compiler is new, **one for each content process**, started at the first block that gets hot.

1. **At the start of a content process** the first process makes the *arena*: a piece of shared memory for code, of a fixed size of addresses (16 MiB in the experiment; only what is written takes memory). The content process gets it mapped **to read and execute**, before it is locked down. It never holds a way to map it otherwise.
2. **The compiler** gets the same memory mapped **to read and write**. It never runs what it writes, so it is under the ban on new machine code itself.
3. **The content process sends** the opcodes of one block, how many registers and constants it has, and nothing else: no address, no name, no text of the script.
4. **The compiler checks** the opcodes, writes the code into the arena, and answers with its place and length, or with "no".
5. **The content process calls** the code at that place. Whatever the code cannot do, it leaves to the interpreter, at the opcode where it stopped.

**How the compiler starts, and how the two find each other.** Only the first process starts processes, as today.

- **The content process asks for a compiler once,** at its first hot block, on the channel that it has to the first process. The request has nothing in it: no size, no name, no number. A second one is refused, and so is one where compiled code is switched off.
- **The first process starts the compiler** under its lockdown and makes the channel between the two. It gives one end to the compiler with its first data, and the other to the content process as the answer. From then on the two talk to each other, and the first process does not see their messages.
- **Until the compiler has the arena, the first process alone holds the way to write to it:** the descriptor on Linux, the section's handle on Windows. It gives the content process its end of the channel only when the compiler has the arena mapped and the first process has closed its own way, on Linux after it has seen the seals on the descriptor.
- **Until the answer comes, and when none comes, the interpreter goes on.** If the compiler ends, it is not started again for that content process: the code that is there stays good, and no more is added. On Linux a second one could not map the arena to write anyway, because of the seal.

After the start of the compiler no code is ever mapped again, and in the content process nothing is mapped after its own start. This is the difference from the obvious way, in which each piece of code comes as a piece of shared memory that the content process maps: that needs a permission to map executable memory for good.

### Linux

The arena is a file in memory (`memfd_create`).

In this order:

1. **The first process makes the file** and seals its size at once (`F_SEAL_GROW`, `F_SEAL_SHRINK`). It keeps the descriptor that can write.
2. **The content process gets a second descriptor that is open to read only,** maps it with `PROT_READ | PROT_EXEC` before `Lockdown::enter` applies the filter, and closes the descriptor.
3. **At the first hot block the compiler gets the descriptor that can write,** maps it to write, and then seals it with `F_SEAL_FUTURE_WRITE` (Linux 5.1) and `F_SEAL_SEAL`: the mapping that is there goes on working, and no other mapping to write and no `write` succeeds any more [2].
4. **The first process reads the seals** (`F_GET_SEALS`), closes its descriptor, and only then gives the content process its channel.

**Between steps 2 and 3 the file has no seal against writing.** What holds then is that the content process has no way to write: its mapping comes from a descriptor to read, so the kernel does not let it become writable, the descriptor is closed, and the lockdown does not let it open the file again. The seal is a second fence, and the one that also holds for the compiler and the first process.

The probe seals before the page's process maps, so it does not show this order. [`seal_later.py`](boa-machine-code/seal_later.py) does, with the ban on and without the rest of the lockdown (24 December 2026, Linux 7.0, every line passed): the content process could not write before the seal or after it, the seal was taken while the arena was mapped there, code written after the seal ran there, and a second mapping to write was refused.

- **`PR_SET_MDWE` stays on.** It refuses memory that is writable and executable, and making a mapping executable that was not. The arena is neither.
- **The allow list needs no new entry.** Its rule for an engine that makes no machine code refuses `mmap` with `PROT_EXEC` always, and that stays. The experiment shows why it has to: under `PR_SET_MDWE` alone, a process can write a file in memory of its own and map that file to execute. So the obvious way above would need a rule that a hostile process could use for its own code, because the filter cannot tell one descriptor from another.
- **What changes in `preck-process`:** one step in the child between the connection and `enter`, or in `enter` before the filter; and a kind of child for the compiler, with the content process's list without `openat`.
- **On aarch64** the processor does not see new code by itself. The compiler has to clean the caches for what it wrote, and each thread of the content process needs a barrier before it runs new code; `membarrier`, which is on the list, has one for that. This was not tried.

### Windows

The proposed lockdown ([process-lockdown-windows.md, section 6](process-lockdown-windows.md#6-the-design)) makes the content process with `ProhibitDynamicCode`. Which process is under that policy decides, not into which one is mapped: "if process B has the dynamic code policy set, but process A doesn't, the call is going to succeed as long as A has a handle to B with appropriate permissions" [3].

- **The arena is a section** without a file and without a name.
- **The first process maps it into the content process** with `MapViewOfFile2` and `PAGE_EXECUTE_READ`, while that process is still suspended. The first process has made it and has its handle anyway; this is one more step of `adopt`.
- **The content process gets no handle of the section,** so the list of its handles stays as it is.
- **The compiler gets the section mapped to write** by the first process, in the same way while it is still suspended, and no handle of the section or of the content process. Then the first process closes the section's handle, and nobody can map it again. The compiler is under `ProhibitDynamicCode` and the `lockdown` token too.
- **`ProhibitDynamicCode` stays as it is,** without the setting that lets a thread or another process take it off.

### What was learned from Edge

Microsoft's Edge had this from 2017 on: "we moved the JIT functionality of Chakra into a separate process that runs in its own isolated sandbox" [4]. Google's Project Zero took it apart in 2018 [3]. What they found, and what this design does about it:

| What was wrong there | Here |
| --- | --- |
| The compiler needed a handle of the content process with the right to change its memory, and the content process held one of the compiler with which it could take it over | Neither has a handle of the other. The first process maps the arena once |
| The compiler made memory in the content process executable at each request. A content process could put its own memory at the address that came next, and have that made executable | Nothing is mapped or changed after the start. If the content process unmaps the arena, it has lost its code and gained nothing |
| One compiler for all content processes: "having access to native code in all Content Processes" for whoever takes it over | One for each content process |
| Calls from the code went to addresses that the content process had named | The compiler is told no address. The code calls helpers through a table in the content process's memory, by number |
| A wide interface: "a large number of methods and a large amount of data flowing in and out", with writes out of bounds in what read it | One message in, one out. The reader is safe Rust |

Their last finding stays true: "ACG alone can't be sufficient to stop advanced attackers", because code that is already there can be called in another order. The ban is one of several fences, today and with this design.

## 3. Hostile bytecode, and the two compilers

### Why it cannot write code that leaves the page's limits

**What is assumed:** the content process has been taken over. It sends whatever it likes, and it can write to its own registers, objects and tables.

**What is claimed:** it gets no code but the pieces that the compiler has for each opcode, put together in an order that it chose. It could run any of them in any order before too, through the interpreter, on the same memory. So it gains no power that the takeover had not already given it.

**What is not claimed:** that the code of a hostile block is harmless to the content process. It is that process's own memory. The limits that count are those around the process, and machine code cannot pass them more than any other code there: every system call goes through the same filter and the same token.

What the compiler has to hold, so that the claim is true:

1. **Everything is checked before anything is written:** each opcode is one that it knows, each register and constant is below the number given (with a limit for that number), each jump goes to the beginning of an opcode, and the last opcode cannot run on into what follows.
2. **No number from the script is in the code.** A constant is loaded from a list in the content process's memory. Otherwise a script could write bytes of its choice into executable memory, and jump into the middle of an instruction.
3. **Four numbers in the code are still the sender's choice:** the place of a register, the place of a constant in its list, the distance of a jump, and the number of the opcode that an exit gives back. Each is small and has a limit (in the experiment 1,024 registers, 1,024 constants and 4,096 opcodes). The finished code is searched at every byte, also across instructions, for a system call and for a change of the memory keys; code that has one is not given out. **The experiment searches for `wrpkru` only. `xrstor` can change the keys too, and a real compiler has to search for it as well.** Other useful pieces of two or three bytes can still be in it. This is a hardening and no proof.
4. **No address of the content process comes from the compiler,** and none goes to it.
5. **The compiler has nothing to steal or to reach:** no file, no network, no other process, one content process's opcodes. Whoever takes it over can write code for that one content process. This is what the ban is there to refuse, so the compiler is a part of the ban's wall, and has to be small enough to be read.

**The word of the compiler is taken for what is at a place.** The content process checks that the place is in the arena. A fault in the compiler, a wrong check in a piece of code, is a fault of memory safety in the content process, as in any browser with a compiler. That is the real cost of this design, and no process boundary takes it away.

### A small compiler of our own, or an existing one

| | A small one of our own | Cranelift |
| --- | --- | --- |
| What it is | One fixed piece of code for each opcode, no plan for registers, one pass | A whole back end: its own language between, choice of instructions, registers |
| Licence | MPL-2.0, ours. An assembler can be had: `dynasmrt` 5.1.0 (MPL-2.0) or `iced-x86` 1.22.0 (MIT) | Apache-2.0 with the LLVM exception; in the tree already |
| In the tree | Nothing | 0.135.12, through Wasmtime 48, which uses it to make Pulley's bytecode. The part for the processor that the browser is built for is built too (Wasmtime asks for `host-arch`), and nothing in the browser uses it |
| Time for a block of 159 opcodes | 10 and 25 µs on two Linux machines, 20 µs on Windows, with the check before and the search after | On the same three, in that order: 0.95, 1.8 and 1.8 ms without its optimiser, 2.1, 3.8 and 3.9 ms with it |
| Code for it | 11,723 bytes | 29,992 bytes without its optimiser, 10,928 with it |
| Size in the program | The test program is 0.34 MB with it alone (Linux, stripped) | The same program is 5.12 MB with Cranelift beside it, so 4.8 MB more there. For the browser this was not measured; it should be much less, because Cranelift with its part for the processor is in the build already |
| To write (an estimate) | 6,000 to 10,000 lines for x86-64 with inline caches and tests; about a third more for aarch64 | 4,000 to 7,000 lines from Boa's opcodes to Cranelift's language, and none more for aarch64 |
| Who maintains it | We do, all of it, for each processor. Each new opcode of Boa needs a piece or leaves to the interpreter | The Bytecode Alliance, with fuzzing on x86-64. We follow its security releases, as for Wasmtime today |
| Faults that matter | Ours to find. Small enough to read in full; a random-program test against the interpreter is there already | Critical ones are found in it: three advisories in 2026 for wrong code that leaves the sandbox [5][6][7], two of them only on aarch64 |
| Better code later | No | Yes, with its optimiser, which needs types that Boa does not collect |

Cranelift's strength is the plan for registers. A simple compiler for JavaScript cannot use it much: each value has to be in Boa's registers in memory whenever the code may leave to the interpreter, which is at nearly every opcode. So it pays Cranelift's time and gets little for it (section 4 has both).

**The roadmap's phase 3 names Cranelift.** If the compiler is built, this note proposes the small one, and Cranelift only for a later second level, for loops that run for seconds.

Not looked at more closely: Winch, Wasmtime's own simple compiler, because it reads WebAssembly only; LLVM, because of its size and time.

## 4. The experiment

[`boa-machine-code/probe`](boa-machine-code/probe) is a program of its own that nothing in the browser uses. It has the three processes of section 2, a compiler for nine opcodes, and Boa (`preck-0.22` at `cf047c85`), which calls the code as a function of the script. The loop:

```js
var s = 0; for (var i = 0; i < n; i++) { s = (s + i) & 65535; } return s;
```

The compiler gets the ten opcodes that Boa runs for a round of this loop, in the probe's own form and not in Boa's, and the code works on values in Boa's form, with every check that they need (is it a whole number, is there a pointer that has to be let go of, did the sum overflow, may the loop go on).

```sh
cd docs/design/boa-machine-code/probe
cargo run --release --bin way
cargo run --release --no-default-features --features cranelift --bin compile-time
```

Run on GitHub's machines on 24 December 2026, three times on each system, both x86-64. The two are different machines, so a row is not a comparison of the systems.

**The fences, on Windows** (every line passed in all three runs):

- The process under `ProhibitDynamicCode` got the arena from the first process, and Boa called the code in it. The results were those of the interpreter for 0, 1, 2, 1,000 and 65,537 rounds.
- That process could not make memory to write and execute, nor make memory executable that it had written, nor map a section of its own to execute (error 1655, `ERROR_DYNAMIC_CODE_BLOCKED`).
- It could not make the arena writable (error 87), nor writable and executable (error 1655).
- A program that names a register that is not there got no code.

**The fences, on Linux** (every line passed in all three runs):

- The process under `PR_SET_MDWE` and the filter's rule had the arena mapped before both, and Boa called the code in it, with the same results as the interpreter for the same numbers of rounds.
- That process could not map a file in memory of its own to execute, nor get memory to write and execute, nor make memory executable that it had written, nor make a file executable that was mapped to read.
- It could not make the arena writable, nor map the arena's file to write, nor write to it or map it to write when it was opened again.
- A program that names a register that is not there got no code.
- **Without the filter's rule the first of these fails:** under `PR_SET_MDWE` alone, a file in memory that the process wrote itself could be mapped to execute. So the rule has to stay.
- **The experiment's filter is stricter than the real list in one place:** it refuses `mprotect` to executable as well, and the real list leaves that to the ban. So the two lines about making memory or a file executable passed with both fences on. The review of this note tried the ban alone (Linux 7.0), and it refused all three cases that it tried.

**The code:**

| | Windows | Linux |
| --- | ---: | ---: |
| One round of the loop, interpreter | 25.1 to 26.3 ns | 12.9 to 13.9 ns |
| One round of the loop, machine code | 7.0 to 8.1 ns | 3.5 to 3.8 ns |

The code runs 107 machine instructions for the ten opcodes of a round, so about 11 for each: every value is loaded, checked and stored again for each opcode.

**There and back,** from the page's process to the compiler and its answer (the range of the medians of three runs, 5,000 requests each):

| | Windows | Linux |
| --- | ---: | ---: |
| The way alone, nothing compiled, 14 opcodes | 32.9 to 33.4 µs | 15.9 to 17.8 µs |
| The loop, 14 opcodes, compiled into the arena | 36.7 to 37.0 µs | 17.0 to 18.6 µs |
| The same, and the first call of the code | 36.1 to 36.7 µs | 17.3 to 19.4 µs |
| 159 opcodes | 60.1 to 65.5 µs | 27.7 to 29.4 µs |
| 1,009 opcodes | 216 to 219 µs | 131 to 135 µs |

Two other ways, on Linux only:

| | 14 opcodes | 159 opcodes |
| --- | ---: | ---: |
| A file for each piece of code, sent, mapped and called (needs the permission that section 2 refuses) | 32.7 to 33.2 µs | 48.6 to 49.4 µs |
| All in one process, without the ban | 7.6 to 9.7 µs | 21.3 to 24.5 µs |

So the arena is not only the safer of the two ways between processes, it is also the quicker one. The second process costs about 3 to 11 µs for each block against a compiler in the page's own process; at 128 blocks for each site that is about a millisecond.

Most of the way for a small block is the change from one process to the other and back, and not the compiling (3.4 µs of the 37 µs on Windows, 1.1 to 1.3 µs of the 17 to 19 µs on Linux). The interpreter can go on in that time; the experiment waits.

**What the experiment does not show:** code that calls back into the engine, inline caches, the collector finding values while such code runs, and the real lockdown around the processes. It applies the ban and, on Linux, the list's rule for executable memory, and not the whole of either lockdown.

## 5. Recommendation

**Not now, and not for the pages.** The order that the figures give:

1. **Properties first, in the interpreter.** Looking up properties in tables is 10.3% of a visit and the caches and keys beside it 5.4%. Together that is more than the loop of the machine, and more kinds of inline caches reach a good part of it without a compiler, a process or a new fault of memory safety. A compiler would need the same caches: nothing of that work is lost.
2. **Then the rest that is not running:** the check, the parser and the compiler to bytecode are 45% of a first visit. Machine code does not touch them.
3. **Then count again,** with [the same counter and groups](boa-machine-code/count/README.md). When running is two thirds of a visit, or when kept bytecode has made a later visit nearly all running, a compiler with inline caches is worth 1.4 times or more there. That is the moment for it.
4. **If hot loops are wanted for their own sake** (games, editors, a benchmark that people look at), the compiler is the next step after the properties, and this design is how. It brings 1.5 to 1.7 times on our six; much more only comes with an optimising level on top, which needs the same way between the processes. The first level would be the small one, off by default, x86-64 first, in this order: the arena and the second process with no compiler, reviewed as a change of the lockdown; the simple opcodes; calls; inline caches.

**What the Senior is asked:** whether section 2 keeps what the ban is for; whether point 5 of section 3, a compiler as a part of the wall, is a price we would pay at all; and whether one compiler for each content process is worth its memory (in the experiment 1.5 MB on Windows and 1.0 MB on Linux, beside the code that it has written; a real one with the lockdown around it will need more).

**What the owners of the lockdowns are asked:** Linux, whether the arena may be mapped in the child before `enter`; Windows, whether `adopt` may map it, and whether the view stays as it is under the `lockdown` token and at untrusted integrity, which the experiment did not try.

## Sources

Read on 24 December 2026.

1. V8, "Sparkplug, a non-optimizing JavaScript compiler": <https://v8.dev/blog/sparkplug>
2. Linux 5.1, "Add a future write seal (F_SEAL_FUTURE_WRITE) to memfd(2)": <https://kernelnewbies.org/Linux_5.1>
3. Ivan Fratric, Google Project Zero, "Bypassing Mitigations by Attacking JIT Server in Microsoft Edge", 2018: <https://googleprojectzero.blogspot.com/2018/05/bypassing-mitigations-by-attacking-jit.html>, with the paper: <https://raw.githubusercontent.com/google/p0tools/master/JITServer/JIT-Server-whitepaper.pdf>
4. Microsoft, "Mitigating arbitrary native code execution in Microsoft Edge", 2017: <https://blogs.windows.com/msedgedev/2017/02/23/mitigating-arbitrary-native-code-execution/>
5. Wasmtime advisory GHSA-jhxm-h53p-jm7w, 9 April 2026 (aarch64): <https://github.com/bytecodealliance/wasmtime/security/advisories/GHSA-jhxm-h53p-jm7w>
6. Wasmtime advisory GHSA-897f-g5gm-fmxm, 19 October 2026 (every processor; versions before 43): <https://github.com/bytecodealliance/wasmtime/security/advisories/GHSA-897f-g5gm-fmxm>
7. Wasmtime advisory GHSA-mghf-wjfp-p5xm, 19 October 2026 (aarch64): <https://github.com/bytecodealliance/wasmtime/security/advisories/GHSA-mghf-wjfp-p5xm>
