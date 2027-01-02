<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: script-heavy pages 100 times as fast

- **Issue:** [#561](https://github.com/Preckster/project-sisu/issues/561). The owner's goal, 22 December 2026: script-heavy pages load 100 times as fast on Boa as they did that day.
- **Builds on:** [`measurements/boa-vs-spidermonkey.md`](../measurements/boa-vs-spidermonkey.md), section 13 above all.
- **Tools:** [`measurements/boa-speed/`](../measurements/boa-speed/).

**In short.**

- **The benchmark is frozen:** the scripts of the 99 heaviest of the 190 sites that were recorded on 23 December 2026. One command runs it (section 1). A first visit to all of them takes 306.4 s of processor time, so the goal is 3.1 s. (Steps 1 and 2 were measured on a first recording, which is lost; section 2.)
- **Now: 5.2 times on a first visit, 5.1 on a later one and 2.7 on hot loops, all measured on 24 December 2026.** So 19, 20 and 38 times are missing. That is the fork with everything that was finished that day, built with the settings of the release. **The browser has all of it since that evening:** its pinned Boa parses functions at their first call and has `lean-calls` (pull request 1228), `plain-get` and `plain-add` (pull request 1299). Each of the last two saves about 1% of the instructions of nine of the 99 sites. The browser itself was not measured. **The figures are with the allocator jemalloc, which the published browser does not have.** On Linux, for a download add about 12% to the processor times of this benchmark (older measurement, no recorded profile) and 3 to 4% to a time of Boa from a replay. For Windows there is no correction: the only hint at the size is that the system's heap costs a small program with Boa about a quarter of its time, and that is not a correction for a page (section 1, "The allocator").
- **Step 3, a function is checked and parsed only when it is called, brought 1.85 times** on top of the first two (section 8). The check of all scripts of the recording takes a tenth of the time that the parser needs for them.
- **Parsing a script, with its check, is 27% of a first visit in that build**, and was 56% in the baseline of the same run. The rest is compiling and running, with what is parsed at a first call in it. So the next steps were the build settings and the interpreter (steps 4 and 5 of the plan). Both are begun: section 5 has what the build settings, the collector and cheaper calls gave, and a newer profile in which running is a little over half.
- **The graphics card does not help** (section 9): about 4% of the work of the scripts, by our count, could be made to suit it, and the way there and back takes about as long as such a loop does as compiled code on the processor.
- **No known way reaches 100 times on a first visit, nor do all of them together** (section 4). Even with parsing and compiling at zero, the running part alone (29% of what was left after step 1, about 50 s on the first recording) is 15 times too slow for the goal. Section 7 holds what goes round these limits, with the experiments that proved or killed each.

## 1. The benchmark

### What is measured

**The frozen list today is that of the second recording, 23 December 2026:** 99 heavy sites with 6,557 steps, of which 5,778 count (section 2). The rules below made both lists. The numbers of sites and steps in the rest of this section are those of the **first recording**, on which steps 1 and 2 were measured.

The scripts of the 200 target sites were recorded once more on 22 December 2026 with `record_sites.py`; 193 sites gave scripts. The recording is 816.7 MB. It stays outside the repository, because the scripts are other people's work; [`frozen-20261222.tsv`](../measurements/boa-speed/frozen-20261222.tsv) holds the size and the SHA-256 sum of each one, and the benchmark refuses any other text. This recording is lost; the one of 23 December (section 2) has taken its place.

**The first frozen list was the 108 sites that took over a second on Boa when the list was frozen.** That was before the change of the allocator (below). With the browser's allocator seven of them take less in the baseline (positions 57, 77, 78, 82, 106, 110 and 186, the lightest 770 ms); they stayed. The 108 had 7,374 steps (scripts, and one step per site for the timers and listeners that the scripts left). 6,555 of them counted: those that ran to their end on Boa and on SpiderMonkey with and without its compilers. The others run too, because later scripts can need them, and are not added up. The second list was made in the same way.

Three measures, each reported apart:

| Measure | What it is |
| --- | --- |
| First visit | the scripts of a site, once, in a new process |
| Later visit | the same scripts again in another new process. Boa keeps nothing between two processes today, so today this is a second first visit |
| Hot loops | the six kernels of [`kernels.js`](boa-swap/probe/bench/kernels.js) |

One command gives all of them for Boa and for SpiderMonkey with and without its compilers:

```sh
export PJM_BOA=/tmp/pjm-boa PJM_SPIDERMONKEY=/tmp/pjm-spidermonkey   # the two builds of preck-js-measure
python3 docs/measurements/boa-speed/bench.py run OUT docs/measurements/compatibility-target-sites.csv --label NAME
python3 docs/measurements/boa-speed/bench.py report results/NAME.tsv results/baseline.tsv
```

`--builds before=PATH,after=PATH` compares two builds of Boa instead: each site runs on both, one after the other, before the next site starts. That is how a step is measured, because the build machine is shared.

### Which figure to read

- **Processor time** (all threads of the process) is the figure for comparing. Other programs on the machine make the clock run on, and this much less.
- **Time on the clock** is what a user waits for. It is printed too; work on several cores will show there and not in the processor time.
- **Instructions executed** do not depend on the load at all. The machine is a virtual one without the processor's own counters, so Callgrind counts them, in the counted steps only. It is 50 to 60 times slower than a plain run. An instruction is not a fixed time: a change that waits less for memory shows in the time and not here.

### What the list leaves out, and what weighs double

- **Thirteen sites were not in the first list because Boa does not finish them** (positions 26, 40, 44, 50, 56, 84, 116, 145, 146, 163, 166, 177 and 190). SpiderMonkey finishes all thirteen. In the second it is twelve (section 2). The benchmark therefore leaves out Boa's worst sites. Section 3 says where they stop.
- **Twelve entries of the list are one site**: Google's country domains (positions 1, 66 to 70, 73, 74 and 112 to 115) serve nearly the same scripts. They stay, because the list of sites was not made for this benchmark and is not changed for it; a gain on those scripts counts twelve times.
- The page is a stand-in, as in the older measurement: it calls fewer functions than a real page does.
- 18 steps end at a limit on all three engines (a loop that waits for a real page). They never count. They get a twentieth of the limit so that a run does not wait half a minute for each.
- Up to four timed processes run at once.

These rules were settled before the first baseline was taken.

### The allocator: not the one of the published browser

**The newest figures are at the end of this part, under "A download's allocator".**

**`preck-js-measure` allocates with jemalloc, and the published browser does not.** Of our programs only `servoshell` and `preck-js-measure` switch jemalloc on. `preck-shell`, the program that people get, has the system's allocator ([`licences-native.md`](../licences-native.md), section 2.2), and it is published for Windows, where jemalloc is not built, and since release 0.8.3 also for Linux. The next paragraph, from 22 December, took `servoshell` for the browser.

What that means for the figures: two builds are compared fairly, because both have the same allocator. The times are not those of `preck-shell`, and a change that allocates less may bring more there than here. Measured on 24 December 2026 on Linux, the same program with jemalloc and with the C library's allocator in turns, first visit, all 99 sites, three runs, on a machine that did other work:

| | jemalloc | The C library's |
| --- | ---: | ---: |
| Processor time in milliseconds, median (smallest to largest) | 60,082 (56,699 to 64,125) | 67,153 (62,488 to 70,011) |
| Sum of the sites' peaks of memory (median of each site) | 9,786 MiB | 9,054 MiB |

So the C library's takes **1.12 times** the processor time (1.09 to 1.12 in the single runs) and 7% less memory. In instructions, on nine heavy sites, it is only 1.7% more. The files are `allocator-times.tsv`, `allocator-peaks.tsv` and `allocator-counted.tsv`.

**On Windows the system's heap costs Boa about a quarter of its time.** Measured on 24 December 2026 on one of GitHub's machines with Windows, with a small program that has Boa (the fork at `5676058b`) and nothing of the browser: eleven public packages (React, lodash, d3, Babel, TypeScript and others) are parsed and run, then a loop makes 300,000 small objects. Nine runs in turns; the sum of a run in milliseconds on the clock (not processor time, as in the table above), median (smallest to largest):

| Allocator | All | How many times faster than the system's |
| --- | ---: | ---: |
| The system's heap | 3,703 (3,618 to 4,039) | 1 |
| The system's newer heap (segment heap) | 3,858 (3,681 to 4,083) | 0.96 |
| Free lists for each thread, 60 lines of Rust in front of the system's heap | 2,884 (2,742 to 2,955) | **1.28** |
| mimalloc (C, only to compare) | 2,692 (2,589 to 2,755) | 1.38 |

Without the loop both free lists and mimalloc are 1.26 times faster (sum of the medians of the packages). 9.6 million blocks are allocated, 99.8% of them under 1 KiB. The lists are a probe and not a design: they give nothing back to the system. The times are in `allocator-windows.tsv`. The number and the sizes of the blocks come from one more run of the same program, whose output is not in the repository. The program itself is not there either, so this table cannot be repeated from the repository alone.

**Who asks for the blocks.** Counted on 24 December 2026 in the profiles of a first visit to all 99 sites (the fork with `plain-define`): 210 million blocks, a `realloc` counted as one. The profiles and the list made from them are not in the repository.

| Asked for by | Of all blocks | Mean of the sites |
| --- | ---: | ---: |
| The list of the arguments of a call to a built-in function | 19.8% | 12.8% |
| The collector, for objects and all else that it owns | 11.5% | 10.0% |
| Texts | 4.1% | 4.3% |
| All else: lists of properties and elements, the syntax tree, the compiler, scopes | 64.6% | 72.9% |

- **Free lists only for the collector and the texts reach 16% of the blocks**, and they keep little of the gain (next table).
- **The first row needs no allocator at all.** A built-in function can get up to four arguments without a block. This is the fork's topic `few-arguments`, which is merged there together with `fewer-blocks` (less copying in the parser and the compiler). Counted on the 99 sites, first visit, against `borrowed-keys`: 0.06% fewer instructions in the mean of the sites for the first alone, 0.61% for both (0.52% of the sum). The file is `step5-fewer-blocks-counted.tsv`.

**Lists only for the collector and the texts are not enough.** Measured in a second run on 24 December 2026 on another of GitHub's machines with Windows, with the same program and a newer state of the fork (`05b291ee`), nine runs in turns, milliseconds on the clock, median (smallest to largest):

| Free lists for | Eleven packages | The loop | All | How many times faster than without lists | Peak of memory after the packages | Peak after the loop |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| nothing (the system's heap) | 1,744 (1,708 to 1,995) | 1,979 (1,952 to 2,203) | 3,715 (3,661 to 4,198) | 1 | 341 MiB | 341 MiB |
| the collector and the texts | 1,711 (1,694 to 1,762) | 1,717 (1,711 to 1,806) | 3,436 (3,404 to 3,559) | 1.08 | 340 MiB | 340 MiB |
| the whole program | 1,438 (1,408 to 1,498) | 1,615 (1,596 to 1,672) | 3,048 (3,004 to 3,170) | **1.22** | 331 MiB | 389 MiB |

- On the packages, which are closer to a page than the loop is, the collector's own lists bring 1.02 times and lists for the whole program 1.21 times.
- Lists for the whole program take 3% less memory after the packages and 14% more after the loop. The probe gives nothing back, so a long visit can take more than this shows.
- The first run gave 1.28 times for the whole program and this one 1.22. It was another machine and another state of the fork, so the difference says nothing about the lists.

The times and peaks are in `allocator-windows-lists.tsv`.

**The proposal for Windows, in this order.** The first two were done by 25 December 2026, the third was tried and dropped (next section).

1. **Ask for fewer blocks**, beginning with `few-arguments`. No unsafe code, nothing changes for the collector or the heap, and it should help on every system.
2. **Then measure again**, on Windows, what the system's heap still costs.
3. **Only if free lists would still save 5% or more of the time of the same program: free lists for the whole program**, with a second review for memory safety first. They weaken a protection: the system's heap makes it hard to foresee which freed block is given out next, and simple lists give the last one back at once. That makes a fault of the kind "used after it was freed" easier to exploit, in all code of the process and not only in Boa. At the least the links of the lists must not lie in the freed blocks, and the lists need an upper limit of memory.

**From 22 December, on the older figures.** The browser (`servoshell`) allocates with jemalloc on Linux (`servo-allocator`). `preck-js-measure` did not: the figures of `boa-vs-spidermonkey.md` are with the C library's allocator, which is slower for Boa. The program now has the browser's allocator. On the ten sites of section 3 that takes 1.35 times less processor time (115,346 ms before, 85,546 ms after, median of three runs), and on the hot loops 1.31 times *more* (8,163 ms and 10,693 ms). **This is not a step towards the goal.** `servoshell` had that speed all along, so it went into the program before the baseline was taken.

### Free lists for the whole program on Windows: tried and dropped

**Lists that are safe enough for the browser save no time, so they are not built.** The system's heap stays, and with it its protection. The simple lists would still save about a sixth of the time of this program, but they may not go into the browser.

**Fewer blocks did not make the lists needless.** Measured in a third run on 25 December 2026 on one of GitHub's machines with Windows: the same program, nine runs in turns, milliseconds on the clock, median (smallest to largest). "Before" is the fork with `borrowed-keys`, the lists are the simple ones of the first two runs:

| | Eleven packages | The loop | All | How many times faster than the first row | Peak of memory after the packages | Peak after the loop |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Before | 1,481 (1,440 to 1,647) | 1,602 (1,574 to 1,668) | 3,097 (3,030 to 3,221) | 1 | 340 MiB | 340 MiB |
| Before, with lists | 1,199 (1,177 to 1,224) | 1,178 (1,150 to 1,256) | 2,377 (2,345 to 2,453) | 1.30 | 331 MiB | 390 MiB |
| `few-arguments` | 1,453 (1,440 to 1,499) | 1,577 (1,565 to 1,601) | 3,033 (3,005 to 3,100) | 1.02 | 340 MiB | 340 MiB |
| `few-arguments`, with lists | 1,192 (1,180 to 1,234) | 1,181 (1,172 to 1,254) | 2,379 (2,353 to 2,445) | 1.30 | 331 MiB | 390 MiB |

With `few-arguments` the lists still make the program 1.27 times faster, far more than the 5% that the proposal set as its limit. The file is `allocator-windows-few.tsv`.

**So bounded lists were tried,** a probe that gives up what makes the simple ones dangerous:

- Every block is one of the system's heap, and nothing is cut out of larger pieces. `HeapSize` and `HeapValidate`, which the memory report calls for each block (`usable_size` in `components/allocator`), stay right, and a block can go back to the system at any time.
- Nothing is written into a freed block. The addresses are in a table beside the blocks. Simple lists put the link to the next block into the freed one, where a write after the free can change it and so choose the next address that is given out.
- One of the kept blocks of a size is given out by chance. Simple lists give back the block that was freed a moment ago, which is what an attack on a use after free needs.
- A thread keeps at most 256 or 4,096 blocks of each size (steps of 16 bytes up to 1 KiB). When a size is full, half of it goes back to the system.

It was still weaker than a design for the browser would have to be: it gives out a block also when it is the only one kept, its chance starts from an address, and a thread that ends gives nothing back.

A fourth run on 25 December 2026, on another of these machines, in the same way. All rows but the first have `few-arguments` and `fewer-blocks`:

| | Eleven packages | The loop | All | How many times faster than `fewer-blocks` | Peak of memory after the packages | Peak after the loop |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `few-arguments` | 2,015 (2,000 to 2,103) | 2,163 (2,151 to 2,180) | 4,181 (4,164 to 4,268) | 0.99 | 340 MiB | 340 MiB |
| `fewer-blocks` | 1,979 (1,965 to 1,992) | 2,143 (2,126 to 2,235) | 4,121 (4,091 to 4,220) | 1 | 340 MiB | 340 MiB |
| with simple lists | 1,676 (1,659 to 1,699) | 1,793 (1,777 to 1,814) | 3,469 (3,436 to 3,503) | **1.19** | 330 MiB | 389 MiB |
| with bounded lists, 256 of a size | 1,930 (1,902 to 1,941) | 2,232 (2,220 to 2,278) | 4,156 (4,128 to 4,219) | **0.99** | 353 MiB | 353 MiB |
| with bounded lists, 4,096 of a size | 1,936 (1,916 to 1,952) | 2,222 (2,191 to 2,360) | 4,159 (4,127 to 4,296) | **0.99** | 354 MiB | 354 MiB |

- **On the packages the bounded lists save 2%, on the loop they lose 4%,** and they take 13 MiB more. The limit was 5% of the whole.
- **More room does not help:** 4,096 blocks of a size are no better than 256.
- **Not measured: which of the rules costs the gain.** The simple lists differ in all four, and they also get new blocks without asking the system each time. A likely reason is that this, and giving back the block that is still in the processor's cache, is most of what they save. Both are what the browser cannot have.

The file is `allocator-windows-bounded.tsv`. The program is not in the repository.

**What is left for Windows:** asking for fewer blocks where a profile shows many of them. That needs no unsafe code, but the two topics so far brought only 1 to 2% each on the packages and the loop together.

### A download's allocator: add 3 to 4% to the replayed times on Linux (issue 2561, 1 January 2027)

The downloads use the system's allocator: glibc's on Linux, the process heap on Windows. Boa allocates each object by itself, so figures taken with jemalloc could flatter it.

**On Linux: a replayed figure of Boa taken with jemalloc is to be raised by 3 to 4% for a download,** in cycles and in time of the script thread. SpiderMonkey's rose by 2%, within the spread, so a comparison of the two engines hardly moves. The figures of `preck-js-measure` (the benchmark of section 1) are another matter: there the older measurement above found 12% more processor time with the C library's allocator, without a recorded profile and on other scripts.

Replays of the recorded visits to positions 57 and 89, `servoshell` built with a recorded profile, once with jemalloc and once without (a stand-in for the download, which is the window and not `servoshell`), ten rounds, the order alternating. The source is `0737b8c9d2`; an AMD Ryzen 7 5800X that did other work (no visit began at a load above 10). Each side is one build, so the 95% ranges hold the spread of the visits, not that between two builds. glibc beside jemalloc, the mean of the differences within a round and its 95% range:

| Engine, position | Script thread: cycles | time | instructions | All threads: cycles | time |
| --- | ---: | ---: | ---: | ---: | ---: |
| Boa, 57 | +4.0% ± 2.4 | +3.4% ± 2.6 | +1.9% ± 0.0 | +4.2% ± 3.4 | +3.9% ± 3.4 |
| Boa, 89 | +3.3% ± 2.7 | +3.4% ± 2.8 | +1.1% ± 0.1 | +4.7% ± 2.8 | +6.4% ± 3.5 |
| SpiderMonkey, 89 | +2.0% ± 3.4 | +2.1% ± 3.1 | +0.7% ± 0.9 | -0.6% ± 5.5 | -3.8% ± 10.9 |

With jemalloc the script thread took 53.9 G cycles and 11.6 s at 57 and 85.7 G and 18.7 s at 89 on Boa, and 12.1 G and 3.0 s at 89 on SpiderMonkey. Every visit is in [`allocator-download.tsv`](../measurements/boa-speed/allocator-download.tsv); [`allocator_sums.py`](../measurements/boa-speed/allocator_sums.py) makes the table's figures from it. The recordings are not in the repository. The source is from before glibc was told to give freed memory back after a load (pull request 2558), so what that costs is not in here.

**On Windows there is no correction to give:** jemalloc is not built there, so no pair with and without it is possible. The only hint at the size is the finding above that the system's heap costs Boa about a quarter of its time: in a small program, free lists for the whole program made it 1.19 to 1.30 times as fast, and mimalloc 1.38. That is not a correction for a page. What was measured is our own test page on the process heap: 60,000 small records with texts, arrays and closures are built, then 90,000 of them replaced at random, in each of six tabs. One of GitHub's machines, the release profile without a recorded profile, the media stack left out, ten runs in turns, seconds, median (smallest to largest):

| | Boa | SpiderMonkey |
| --- | ---: | ---: |
| Build the objects | 1.44 (1.43 to 1.58) | 0.24 (0.24 to 0.28) |
| Replace them | 2.49 (2.47 to 2.64) | 0.36 (0.35 to 0.41) |
| Both | 3.93 (3.91 to 4.18) | 0.61 (0.60 to 0.69) |

Boa takes 6.4 times as long on this page. **The run does not say how much of that is the heap:** the collector, the making of the objects and the rest of the engine are all in it. The runs are in [`allocator-download-windows.tsv`](../measurements/boa-speed/allocator-download-windows.tsv), the program is [`windows_times.py`](../measurements/boa-speed/windows_times.py).

**A heap of its own for collected objects, in Rust, in the fork: the figures speak for leaving it.**

- On Linux, jemalloc in place of glibc's, for every block of the whole program, is worth 3 to 4% of Boa's script thread. We expect less from a heap for collected objects alone, as they are only a part of the blocks.
- On Windows, free lists for the collector and the texts alone made a small program 1.08 times as fast, with lists too simple to be safe. Such simple lists for the whole program did make it 1.19 to 1.30 times as fast, and were dropped because they are not safe enough for the browser. Bounded lists for the whole program brought nothing (all above).
- Not measured: a heap that also made the collector's marking and freeing cheaper, and the heap's share of the time on the test page above. A profile of that page on Windows would be the reason to look again.

## 2. The baseline

**The goal is counted from the second recording** (the last table of this section): 3,064 ms for a first visit. The tables before it are those of the first recording. Steps 1 and 2 were measured on it, step 3 and all that follows on the second.

### The first recording, 22 December 2026

Boa at the fork's commit `a15823b0`, the release profile that the browser is built with, the browser's allocator. 22 December 2026, five runs, all 108 sites. Milliseconds of processor time; in brackets the smallest and the largest run.

| Measure | Boa | SpiderMonkey, no compilers | SpiderMonkey | Boa is slower by | **100 times as fast is** |
| --- | ---: | ---: | ---: | ---: | ---: |
| First visit | **324,852** (315,008 to 338,465) | 46,886 (43,675 to 48,802) | 33,908 (32,827 to 36,056) | 6.9 and 9.6 | **3,249** |
| Later visit | **323,282** (315,681 to 344,066) | 46,847 (43,525 to 49,170) | 33,983 (33,027 to 36,280) | 6.9 and 9.5 | **3,233** |
| Hot loops | **10,341** (10,127 to 12,350) | 1,262 (1,255 to 1,268) | 186 (163 to 191) | 8.2 and 56 | **103** |

- On pages the runs of Boa differ by up to 6.4% from the median and those of SpiderMonkey by up to 7.1%; on the hot loops those of Boa by 19%. A step under 7% needs the instructions to be seen.
- 54% of Boa's time on a first visit is `Script::parse` (lexer, parser, early errors, scope analysis, optimiser).
- The middle site takes 2.3 s on Boa, the heaviest (position 135) 11.5 s. Google's twelve entries are 6% of the sum.
- The older document has 442 s for its 8,161 steps on 188 sites, with the C library's allocator. The two are not comparable. The goal was counted from this table until the second recording took its place.

Instructions executed, in millions, all 108 sites, one counted run:

| Measure | Boa | SpiderMonkey, no compilers | SpiderMonkey | Boa executes more by | 100 times fewer is |
| --- | ---: | ---: | ---: | ---: | ---: |
| First visit | **2,021,121** | 354,016 | 190,975 | 5.7 and 10.6 | 20,211 |
| Hot loops | **86,129** | 12,817 | 2,691 | 6.7 and 32 | 861 |

A later visit was not counted: Boa keeps nothing between two processes, so it executes what a first visit does. Callgrind collects only inside the function that runs a step, so what SpiderMonkey compiles on other threads is probably missing from its last column; that was not checked.

The hot loops one by one, milliseconds (median of five):

| Kernel | Boa | SpiderMonkey, no compilers | SpiderMonkey |
| --- | ---: | ---: | ---: |
| `fib(27)` | 120 | 69 | 3 |
| `sieve(2e6)` | 1,139 | 474 | 15 |
| `objects(3e5)` | 1,216 | 358 | 8 |
| `arrays(2e5)` | 558 | 147 | 14 |
| `strings(4e4)` | 5,063 | 71 | 16 |
| `json(2e4 x5)` | 2,118 | 143 | 126 |

Two of the six are 70% of the sum, and neither is slow because of the interpreter: section 5, step 2.

### The second recording, 23 December 2026

The first recording was lost on 23 December, except for three sites (positions 21, 53 and 135), so the sites were recorded again. **That is another benchmark:** `frozen.tsv` and `baseline.tsv` are those of the new recording, and the files of the first day are called `...-20261222`. **No figure of one recording may be held against a figure of the other.** Steps 1 and 2 were measured on the first, step 3 and all that follows on the second.

190 sites gave scripts. By the same rule as before, 99 of them are heavy (6,557 steps, 558.3 MB, 5,778 steps count). 12 sites do not finish on Boa (positions 26, 40, 44, 50, 56, 84, 145, 146, 163, 166, 169 and 177); SpiderMonkey finishes all of them. Of the 108 sites of the first list, 46, 99, 131, 167 and 170 gave no scripts on the second day.

Boa is `a15823b0` again, five runs, milliseconds of processor time:

| Measure | Boa | SpiderMonkey, no compilers | SpiderMonkey | Boa is slower by | **100 times as fast is** |
| --- | ---: | ---: | ---: | ---: | ---: |
| First visit | **306,353** (303,145 to 330,196) | 42,280 (41,931 to 46,918) | 32,226 (31,743 to 34,821) | 7.2 and 9.5 | **3,064** |
| Later visit | **304,105** (301,206 to 336,023) | 42,465 (41,426 to 45,830) | 32,308 (32,019 to 34,887) | 7.2 and 9.4 | **3,041** |
| Hot loops | **10,522** (10,290 to 11,069) | 1,291 (1,273 to 1,327) | 197 (193 to 206) | 8.2 and 53 | **105** |

- 55% of Boa's time on a first visit is `Script::parse`, as on the first day (54%). The middle site takes 2.2 s, the heaviest (position 135) 12.8 s.
- The runs differ by up to 11% from the median.
- The instructions of all sites were not counted again.

## 3. Where the time goes

Callgrind's profile of ten sites (positions 53, 119, 129, 131, 135, 167, 171, 173, 175 and 184), first visit, 524,560 million instructions. It was made with the C library's allocator.

**"The ten heaviest" are these ten, here and in the rest of this document.** They were the ten heaviest in one run with the C library's allocator, before the baseline. They were kept so that the steps can be compared with each other. In the baseline position 125 is in the ten and 53 is the eleventh.

| Phase | Share |
| --- | ---: |
| Lexer, parser, early errors | 19.0% |
| Scope analysis | 21.1% |
| Optimiser (folding of constants) | 0.8% |
| Compile to bytecode | 34.9% |
| Everything else: running, start-up of built-ins, promise jobs | 24.3% |
| Garbage collection, in any phase | 5.0% |

| Kind of work | Share |
| --- | ---: |
| **Finding a name in a scope**: the search (22.8%), reading the strings that it compares (14.5%), comparing them (11.8%) | **about 49%** |
| Lexer | 8.0% |
| The parser's own code | 4.2% |
| Allocation: `malloc`, `free` and what they call | about 11% |
| Interpreter, built-ins, objects and properties | 13.4% |
| Garbage collection's own code | 4.2% |
| Interning | 1.0% |
| Walks over the tree for early errors | 1.0% |

Both tables are from `profile.py`, and so are the two after step 1 below. Callgrind's files are not in the repository.

"About": the C library on the machine has no names for its inner functions. The one that compares memory was told by its callers (the scope search calls it), and the ones that allocate by theirs.

**Half of the time is one linear search.** A scope kept its names in a list, and every use of a name compared strings through that list, then through the list of the scope outside it, and so on. The outer function of a bundle has thousands of names, and most uses of a name in the bundle pass through it. The scope analysis does this once for each use and the compiler once more. The older document put the cost at "scope analysis, 18.7%"; the compiler's half of it was hidden in "compile, 30.3%". It is not a cost that an interpreter has to have.

**The tree is copied.** `var_scoped_declarations` returned copies of the declarations, and a copy of `var a = function () { ... }` is a copy of the whole function. Each function was so copied once for every function around it, in the scope analysis and again in the compiler. An expression in parentheses was copied too, so `(function () { ... })()` copied the whole bundle once. On one site 12% of the instructions were copies of expressions, and freeing them comes on top.

### The same ten sites after step 1

22 December 2026, with the four topics of section 5 and the browser's allocator: 214,231 million instructions. The total is not to be held against the 524,560 above, because the allocator is another one; the comparison is in section 5.

| Phase | Before | After | Share after |
| --- | ---: | ---: | ---: |
| Lexer, parser, early errors | 99,597 | 61,990 | 28.9% |
| Scope analysis | 110,455 | 6,356 | 3.0% |
| Optimiser | 3,948 | 3,985 | 1.9% |
| Compile to bytecode | 182,989 | 23,753 | 11.1% |
| Everything else: running, start-up of built-ins, promise jobs | 127,571 | 118,147 | **55.1%** |
| Garbage collection, in any phase | 26,296 | 23,144 | 10.8% |

| Kind of work, after | Share |
| --- | ---: |
| Interpreter, built-ins, objects and properties | 32.9% |
| Lexer | 14.3% |
| Garbage collection's own code | 10.5% |
| Allocation | 8.3% |
| The parser's own code | 6.3% |
| Dropping values and strings | 5.2% |
| Compiler to bytecode | 3.8% |
| Scope analysis | 3.5% |
| Walks over the tree for early errors | 2.4% |
| Interning | 2.2% |

**More than half is now running, and it sits on a few sites.** Positions 135 and 175 are 44% of these instructions, and only 20% and 22% of theirs is parse and compile. On positions 53, 119 and 129 it is 89% to 96%. So there are two kinds of heavy site, and no single step helps both: functions that are not parsed help the second kind, and a cheaper call helps the first.

- **What the first kind spends:** position 175 makes five million function environments, each with a second object for its place in the chain, and collects garbage 170 times. Pushing the environment of a function, with the collections that it sets off, is 34% of that site and 16% of position 135.
- **The collector starts too often.** It runs when 1 MiB is in use, and sets the next limit at 1.4 times what was left. Each run looks at everything that is alive.

### All 108 sites after step 1

`lazy-probe` (section 13.2 of the older document) on the same Boa, one run, processor time. It counts what the profile cannot: what the functions cost that nobody calls. Its raw output is not in the repository.

| | Milliseconds | Share |
| --- | ---: | ---: |
| Parse, with scope analysis and optimiser | 113,012 | **51.1%** |
| - of it scope analysis | 15,703 | 7.1% |
| - of it optimiser | 10,245 | 4.6% |
| Compile to bytecode | 41,868 | 18.9% |
| Run | 64,620 | 29.2% |
| **All** | **220,945** | |
| Parse of the functions that are never called, without scope analysis and optimiser | 58,078 | 26.3% |
| Compile of the same functions | 26,421 | 12.0% |

**So on the whole list half is now the parser**, and not running as on the ten heaviest. 2,254,012 of the 2,487,232 functions (90.6%) are never called, and they hold 69% of the text. If their share of the scope analysis and of the optimiser is their share of the text (an assumption), they cost 102,400 ms: **46% of all the time that is left, for work that nobody uses.**

### The sites that Boa does not finish

| Positions | Where they stop |
| --- | --- |
| 84, 116, 145, 146 | over 7 GB of memory in the same 44 kB loader script. From reading it, it seems to loop on the stand-in page and allocate; that is not shown |
| 40, 44, 56, 190 | in one script that runs, over 100 s: interpreter, property lookup and garbage collection |
| 26, 50, 163, 177 | the script after the last one that ended runs in well under a second when it is alone. So what hangs depends on the scripts before it. Not explained yet |
| 166 | in the step after the scripts. Not profiled |

## 4. How far each way can go

A limit is what is left when a part costs nothing at all. The shares are those of section 13.3 of the older document (whole list: parse 52.6%, compile 30.3%, running 16.8%) and of the profile above (ten heaviest: 40.8%, 34.9%, 24.3%). They were taken before any step, and each step moves them. **This section was worked out before the second recording and still holds on it:** parsing has the same share there (55% and 54%), and Boa is slower than SpiderMonkey by nearly the same factors (7.2 and 9.5, against 6.9 and 9.6).

| Way | Measure | Most it can bring alone | Why |
| --- | --- | ---: | --- |
| A parser and compiler that cost nothing | first visit | **4 to 6 times** | running is 17% to 24% and stays |
| Keeping compiled code between visits | later visit | **4 to 6 times** | the same: it saves parse and compile, and the code still runs |
| A compiler to machine code that makes running free | first visit | 1.2 to 1.3 times | it touches the 17% to 24% only |
| SpiderMonkey with all its compilers, as it is | first visit | 9.6 times | measured |
| The same | hot loops | 56 times | measured |
| Parse and compile on all cores | first visit, on the clock only | the 4 to 6 times above | and never more than the cores there are; the processor time grows a little |

**So, plainly: on a first visit none of the known ways reaches 100 times, and all of them together do not either.** 100 times is 3.1 s for 558 MB of script on the 99 sites of the second recording, 31 ms a site (3.2 s for 532 MB on the 108 sites of the first). SpiderMonkey, with thirty years of work and three compilers, takes 32 s (34 s). With parse and compile at zero, running would still have to be 17 to 24 times as fast as today, on code that mostly runs once and so gains little from a compiler.

- **Later visit:** kept code alone ends at 4 to 6 times. What goes further is not running the start-up at all (section 7, A).
- **Hot loops:** 100 times is 1.8 times faster than SpiderMonkey's compiled code. Two of the kernels are slow for reasons of their own and have more room than that; `fib`, `sieve` and `objects` need compiled code, and better code than SpiderMonkey's for the sum to get there.

A limit is not an end point (the owner, 22 December 2026). Section 7 is about ways round these.

## 5. Steps

The gain of each step is measured on its own, before and after in turns. The distance is measured on the whole list with everything merged so far; it is never the product of the gains. The files that `bench.py` wrote for the tables are in [`measurements/boa-speed/`](../measurements/boa-speed/), and `bench.py report FILE` prints them:

- Steps 1 and 2, on the first recording (its baseline is `baseline-20261222.tsv`): `step1-ten-sites.tsv` (instructions in `step1-ten-sites-counted.tsv`), `steps-108-sites.tsv` and `step2-loops.tsv`.
- Step 3, on the second recording (its baseline is `baseline.tsv`): `step3-all-sites.tsv` (instructions in `step3-counted.tsv`).
- Step 5, the collector, on the second recording: `step5-rules.tsv` (the seven rules), `step5-all-sites.tsv` (before and after) and `step5-kernels.tsv` (hot loops).
- The collector that looks at new objects first: `collector-visits.tsv` (visits to real pages) and `collector-scripts.tsv` (14 scripts). `bench.py` did not write these two.
- Step 5, calls and variables, on the second recording: `step5-ten-sites.tsv` (instructions in `step5-counted.tsv`), and with step 3 the files `step5-late-*`, `step5-text-*`, `step5-topics-counted.tsv`, `step5-release-counted.tsv`, `step5-reading-counted.tsv` and `step5-reads-counted.tsv`.

### Step 1: the scope search and the parser, four topics of the fork

Ten heaviest sites, first visit, five runs in turns, 22 December 2026. Processor time in milliseconds, median (smallest to largest). Instructions in millions, on three of the ten (positions 53, 119 and 167).

| Boa | Processor time | Times less | Instructions | Times fewer |
| --- | ---: | ---: | ---: | ---: |
| Before (`a15823b0`) | 76,667 (74,152 to 77,695) | | 117,311 | |
| `scope-lookup` alone: a name is found by its hash | 45,494 (43,032 to 46,053) | 1.69 | 60,508 | 1.94 |
| `no-tree-copies` alone: functions are not copied | 77,283 (74,603 to 77,796) | 0.99 | 111,164 | 1.06 |
| `lexer-ascii` alone: cheaper steps in the lexer | 73,405 (72,304 to 74,745) | 1.04 | 111,862 | 1.05 |
| `binary-loop` alone: one loop for the operators from `\|` to `*` | 72,008 (70,698 to 74,353) | 1.06 | 114,625 | 1.02 |
| `object-literal-walk` alone (not merged, see below) | 73,905 (72,924 to 75,945) | 1.04 | 116,931 | 1.00 |
| **All five** | **35,170** (33,496 to 36,670) | **2.18** | **44,717** | **2.62** |

- **The gain is 2.18 times on these ten sites.** The distance is counted on all 108 when the browser has the new Boa. Sites with smaller bundles gain less, because their scopes are smaller.
- **Read the small ones by their instructions.** `object-literal-walk` executes the same number of instructions and still shows 4% less time, so 4% of time is not a gain by itself here.
- By site the five together bring 1.4 times (position 175) to 3.7 times (position 173).
- **Hot loops: no gain.** The sum went from 10,215 to 9,702 ms. Four of the single topics show about 7,800 ms, and that is not their work: the kernel `strings(4e4)` takes either 5.0 s or 2.65 s, always the same for one build, and nothing in these topics touches it. It does two things whose cost grows with the square of the length of the text (step 2). Why a build falls on one side or the other is not known. So a change of up to 2.4 s in the hot loops says nothing until both are gone.

**On all 108 sites**, five runs in turns, 22 December 2026, first visit. `object-literal-walk` is not in it. Every script that counts ended as before.

| Boa | Processor time, ms | Times less |
| --- | ---: | ---: |
| Before (`a15823b0`) | 361,400 (335,907 to 387,994) | |
| Step 1, the four topics that were merged | 189,731 (176,698 to 205,560) | **1.90** |
| Steps 1 and 2 | 189,671 (176,570 to 205,803) | **1.91** |

The machine was busier than when the baseline was taken (324,852 ms for the same Boa), so the gain is read from the runs in turns and never against section 2. These runs have the first visit only. The reviewer measured the four topics apart, on the ten heaviest sites: 1.99 times on a first visit and 2.00 on a later one (his figures; the raw output is not in the repository).

### Step 2: three causes in the hot loops

Three topics of the fork, on top of step 1. Five runs in turns, processor time; one counted run.

| Boa | All six loops, ms | Times less | Instructions, millions | `strings(4e4)`, ms | `json(2e4 x5)`, ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Before (`a15823b0`) | 11,063 (10,308 to 12,710) | | 86,148 | 5,961 | 2,441 |
| Step 1 | 10,275 (10,208 to 11,839) | 1.08 | 83,630 | 5,985 | 1,673 |
| and `json-parse-direct`: `JSON.parse` makes the value in one pass | 9,686 (8,672 to 10,590) | 1.14 | 75,792 | 5,958 | **653** |
| and `regexp-copies`: a pattern is compiled once, a long text is copied once | 8,010 (7,304 to 9,313) | 1.38 | 82,806 | **2,622** | 1,661 |
| and `index-of-start`: a search in a text starts at its position | 5,003 (4,939 to 6,449) | 2.21 | 49,536 | **272** | 1,682 |
| **All three** | **3,957** (3,789 to 5,956) | **2.80** | **41,143** | **201** | **665** |

- The runs of the 108 sites (`steps-108-sites.tsv`) measured the loops again, in turns too: 10,341 ms before (10,308 to 16,552) and 4,205 ms after (3,878 to 7,438), 2.46 times. That this "before" has the same median as section 2 is chance; it is another run. The loops vary by up to 60% between runs on this machine, so take **2.1 to 2.8 times**: the instructions are 2.09 times fewer, and the two measurements in turns gave 2.46 and 2.80. Where one figure is needed it is the 2.5 of the run that also gave the first visit.
- The other four loops did not move. They need a cheaper interpreter (step 5 of the plan).
- Pages did not move either. They are measured with it because nothing may get slower there.
- Test262 with both steps: 44,588 pass, 44,585 before. Nothing broke.

### Step 3: a function is checked, and parsed when it is called

One topic of the fork in three pull requests, on top of steps 1 and 2: the check of the syntax, the late compile, and the switch that turns it on. Section 8 says how it works. All 99 heavy sites of the second recording, five runs in turns, 23 December 2026. Processor time in milliseconds, median (smallest to largest).

| | Before (`a15823b0`) | Steps 1 and 2 | With step 3 | Step 3 alone | All three |
| --- | ---: | ---: | ---: | ---: | ---: |
| First visit | 372,323 (313,876 to 376,209) | 202,433 (168,079 to 218,065) | **109,340** (88,482 to 115,575) | **1.85** | **3.41** |
| - of it `Script::parse` | 204,662 | 109,407 | 28,247 | 3.87 | 7.25 |
| Later visit | 367,087 (313,287 to 374,467) | 206,828 (166,982 to 221,107) | **110,131** (87,768 to 117,730) | **1.88** | **3.33** |
| Hot loops | 10,908 (10,719 to 19,271) | 4,721 (4,130 to 7,215) | 4,704 (3,903 to 7,018) | 1.00 | 2.32 |

- **The machine was busy:** the runs differ by up to 20% on pages, and "before" took a fifth longer than in the baseline of the same day (306,353 ms). So the gains are read from the runs in turns, and never against section 2. An earlier measurement of the same day, with an older state of the check, gave 1.88 for step 3 and 3.52 for all three.
- Every script that counts ended as before.
- Three sites with the instructions counted (positions 53, 135 and 175): step 3 executes 1.19 times fewer on a first visit, all three steps 2.05 times fewer. The hot loops execute the same number (41,356 and 41,437 million). The three are among the sites where running weighs most, so step 3 gives less there than on the list.
- The time that a function takes when it is parsed at its call is in the rows of the visits, but not in the row of `Script::parse`.
- Measured with the fork's commit `fe7332aa`. The check changed once more in the review (`98669406`): it refuses fewer right scripts. Test262, the tests and the random programs ran again on that state, the times did not.

### Step 4: the build settings

Issue [#751](https://github.com/preck-dev/project-sisu/issues/751). `preck-js-measure` with Boa from the fork's `preck-0.22` (`0534f7d3`, late functions off) and Rust 1.99.1, all 99 heavy sites of the second recording, five runs in turns, 23 December 2026, Linux, 32 processors. "base" is Cargo's own release build: no link-time optimisation across crates, 16 codegen units. Processor time, times less than base, from the medians ([`step4-all-sites.tsv`](../measurements/boa-speed/step4-all-sites.tsv)):

| Settings | First visit | Later visit | Hot loops | Size of the program, MB |
| --- | ---: | ---: | ---: | ---: |
| base | 1.00 | 1.00 | 1.00 | 33.7 |
| thin | 1.03 | 1.03 | 1.19 | 33.5 |
| fat | 1.08 | 1.06 | 1.24 | 30.9 |
| one codegen unit | 1.03 | 1.00 | 1.07 | 27.5 |
| thin, one unit | 1.04 | 1.03 | 1.17 | 27.5 |
| **fat, one unit (in `[profile.release]` now)** | **1.04** | **1.02** | **1.34** | 27.2 |
| thin, one unit, with a profile | 1.24 | 1.22 | 1.12 | 27.6 |
| fat, one unit, with a profile | 1.24 | 1.26 | 1.20 | 26.8 |
| fat, one unit, with a profile from public code only | 1.26 | 1.26 | 1.60 | 26.7 |

- **Without step 3 the settings alone give little on pages**, less than the 1.10 that was measured before step 1. Within each of the five runs fat with one unit was 1.04 to 1.05 times on a first visit, and fat with 16 units 1.06 to 1.08. The hot loops vary far more (fat with one unit 1.14 to 1.38).
- **Why fat with one unit, and not fat alone:** fat alone was about 3% ahead on pages, but it needs 12 minutes more to build the window on Windows and commits 16.7 GB of memory there, more than the 16 GB that the runner has.
- **Today's engine does not get slower and does not get faster.** SpiderMonkey with the same six settings, in turns: every figure on pages is 0.99 to 1.01 times base, on the hot loops 0.96 to 1.04 ([`step4-spidermonkey.tsv`](../measurements/boa-speed/step4-spidermonkey.tsv)). Its engine is C++, which these settings of Cargo do not build. People get a smaller program today, and the speed when Boa is the engine.
- **`checked-release`**, which the automated tests use, keeps Cargo's own two settings. No check of a pull request builds with `release`, so none gets slower.

What it costs to build the window (`preck-shell`, SpiderMonkey) on Windows, on a runner like that of the release build (4 processors, 16 GB), one build each:

| Settings | Seconds | Peak committed memory, GB | `preck-shell.exe`, MB |
| --- | ---: | ---: | ---: |
| base | 1,901 | 14.9 | 173.2 |
| thin | 2,152 | 14.8 | 176.1 |
| fat | 3,037 | 16.7 | 170.8 |
| one codegen unit | 1,617 | 14.9 | 160.5 |
| thin, one unit | 2,410 | 14.9 | 168.4 |
| fat, one unit | 2,301 | 14.8 | 162.4 |

The same on Linux, on a 32-processor machine that other jobs shared (load 16 to 73), one build each, in one build directory. The three builds with one codegen unit reused the build tools of the build before them (692 crates compiled instead of 813), so their seconds are a little low. Sizes are of `preck-shell` with its symbols taken off.

| Settings | Seconds | Peak memory of processes (anonymous), GB | `preck-shell`, MB |
| --- | ---: | ---: | ---: |
| base | 693 | 7.7 | 175.7 |
| thin | 679 | 7.2 | 179.1 |
| fat | 1,762 | 11.6 | 159.5 |
| one codegen unit | 817 | 8.6 | 158.3 |
| thin, one unit | 855 | 8.1 | 165.1 |
| fat, one unit | 1,552 | 9.1 | 153.5 |

**With step 3 switched on they give more.** The same benchmark with Boa at `f90c4ea6` of `preck-0.22` and late functions on, five runs in turns, on the same day and kind of machine (load 9 to 45). "base" is again Cargo's own release build, with late functions on too. The profile is from the recorded sites outside the benchmark; one from public libraries was not measured with step 3. Times less processor time than base, from the medians ([`step4-late-functions.tsv`](../measurements/boa-speed/step4-late-functions.tsv)):

| Settings | First visit | Later visit | Hot loops | Size of the program, MB |
| --- | ---: | ---: | ---: | ---: |
| base | 1.00 | 1.00 | 1.00 | 34.1 |
| thin, one unit | 1.12 | 1.09 | 1.20 | 28.1 |
| **fat, one unit** | **1.13** | **1.13** | **1.24** | 27.9 |
| thin, one unit, with a profile | 1.31 | 1.29 | 1.13 | 27.8 |
| fat, one unit, with a profile | 1.33 | 1.30 | 1.29 | 27.0 |

Within each of the five runs fat with one unit was 1.09 to 1.15 times on a first visit and 1.12 to 1.15 on a later one, and with a profile 1.31 to 1.34 and 1.29 to 1.37. The hot loops vary too much to rank the settings (fat with one unit 1.05 to 1.39; with a profile one run was slower than base, 0.68).

#### The build with a recorded profile

25 December 2026, Boa at the fork's `6ae16017`, Rust 1.99.1. The tool is [`etc/pgo/build.py`](../../etc/pgo/build.py). It builds the program twice: the first program counts how often each piece of it runs while it opens the training pages, and the compiler gets these counts for the second.

**The gain is 1.22 times on pages, not 1.3.** The 1.33 of the table above is against Cargo's own release build. The release has had fat link-time optimisation and one codegen unit since then, which are 1.13 of it, so 1.18 was left for the profile. Measured again on all 99 sites and the hot loops, Linux, five runs in turns, against the settings of the release ([`step4-profile-own.tsv`](../measurements/boa-speed/step4-profile-own.tsv)). "Ours" is the profile of our own training, which holds none of the 99 sites; "sites" is one from recorded sites outside the 99:

| Measure | Without, processor ms | Ours | Sites | Ours, times less | In each run | Sites, times less | In each run |
| --- | ---: | ---: | ---: | ---: | --- | ---: | --- |
| First visit | 55,902 | 45,765 | 47,495 | **1.22** | 1.20 to 1.23 | 1.18 | 1.17 to 1.18 |
| Later visit | 55,757 | 45,435 | 47,152 | **1.23** | 1.22 to 1.24 | 1.18 | 1.16 to 1.18 |
| Hot loops | 2,220 | 1,822 | 1,979 | 1.22 | 1.04 to 1.41, so not a result | 1.12 | 1.03 to 1.24, so not a result |

With ours, half of the sites gain 1.20 times or more on a first visit; the ends are 1.08 and 1.41. So our own pages and nine public files train Boa at least as well as other people's sites do, and nothing of a site is needed. The profile from the sites is for comparison only: it comes from other people's scripts, so it is not in the repository and enters no release.

**The size of the gain depends on the machine.** On another machine the profile from the sites gave 1.15 on a first visit and 1.14 on a later one, 1.14 to 1.16 in each of five runs ([`step4-profile-sites.tsv`](../measurements/boa-speed/step4-profile-sites.tsv)). Ours was not measured there.

**Boa alone gains 1.13 times on Windows, on public packages.** Measured with `preck-js-measure` on one of GitHub's machines with Windows, with Boa at the fork's `be74f4bb` and the system's heap: 14 packages that the training does not have (TypeScript, Babel, ECharts and others), eleven runs in turns ([`step4-profile-windows-boa.tsv`](../measurements/boa-speed/step4-profile-windows-boa.tsv)). This is the time on the clock to parse and run each script, as the sum of the medians: 2.30 s without and 2.04 s with our profile, 1.12 to 1.14 times less in each run. TypeScript is 60% of the sum; single packages gain 1.07 to 1.18. The processor time of the whole program, with its start, is 1.06 to 1.11 times less in each run. The 99 sites were not measured on Windows.

**The window that people have today gains 1.06 to 1.10 times on pages, on Windows, with SpiderMonkey.** It was measured twice, with two trainings on two machines. The first time: six pages of Rust's documentation, which the training does not have, and an empty one, each opened until it is drawn; processor time of the whole program, seven runs in turns on a runner like the release build's ([`step4-profile-window.tsv`](../measurements/boa-speed/step4-profile-window.tsv)). The sum is 1.10 times less, 1.08 to 1.14 in each of the seven runs:

| Page | Without, processor s | With, processor s | Times less |
| --- | ---: | ---: | ---: |
| book/print.html | 19.44 | 17.22 | 1.13 |
| reference/print.html | 18.19 | 16.50 | 1.10 |
| std/simd/struct.Simd.html | 6.03 | 5.50 | 1.10 |
| std/primitive.slice.html | 3.86 | 3.61 | 1.07 |
| nomicon/print.html | 3.39 | 3.22 | 1.05 |
| std/iter/trait.Iterator.html | 2.95 | 2.89 | 1.02 |
| empty | 0.47 | 0.41 | not a result: one step of the clock is 0.016 s and the runs overlap |

The program is smaller, too: 157.1 MB in place of 179.9 MB. The rule set before the measurement was: the release build gets the profile if the sum is at least 1.05 times less and is less in every run. On that measurement it does ([Releases](../checks/releases.md#releases)). Only Rust code gains: SpiderMonkey is C++ and is not counted. **Not measured:** a window drawn by a real graphics card, pages over HTTPS, and the whole browser on Boa on Windows (a later [trial](#the-whole-browser-on-boa-with-the-profile-30-december-2026) there gave sizes and memory, no speed of scripts). For the whole browser on Boa the first figures came from a spoiled profile and do not count, and the run that was to replace them on Linux was ended by its machine during the build; Linux was [measured later](#the-whole-browser-on-boa-with-the-profile-30-december-2026). In the training behind this table the window left the animated pages early: `changes.html` had drawn 14 of its 120 frames, because a run for a picture ends ten pictures after the load. After this measurement the training was mended and widened (all frames, scrolling, HTTP, pictures, `wgpu`), because what it does not run the compiler takes for rare.

**The second time, with the training that a release uses, the same seven pages gain 1.06 times.** The trial ran the release build's own step on Windows, with the profile and without, and then five runs in turns ([`step4-profile-trial.tsv`](../measurements/boa-speed/step4-profile-trial.tsv)). The pages need 39.9 s without and 37.7 s with the profile, 1.05 to 1.12 times less in each run; single pages gain 1.01 to 1.10 (the empty one is again not a result). That is just over the rule. Why it is less than 1.10 is not known: the machine was another one, which needed a quarter less time for the same pages, and the training had changed. Both programs passed the window's own check, drawn by the processor and by `wgpu`.

**Scrolling gets smoother where the processor draws.** `--check-smooth` scrolls for ten seconds, opens tabs and opens the menu, so a faster program shows more pictures in the same time ([`step4-profile-scrolling.tsv`](../measurements/boa-speed/step4-profile-scrolling.tsv), medians of five runs while scrolling):

| Page, drawn by | Pictures a second, without | With | Times more | In each run | Processor time of the whole run, times less |
| --- | ---: | ---: | ---: | --- | ---: |
| std/primitive.slice.html, the processor | 29.1 | 34.2 | **1.18** | 1.11 to 1.21 | 1.02 |
| book/print.html, the processor | 15.8 | 17.8 | **1.13** | 1.12 to 1.16 | 1.05 |
| std/primitive.slice.html, `wgpu` | 3.3 | 3.3 | 1.00 | 0.94 to 1.03 | 1.04, but 0.93 to 1.08 in each run |
| book/print.html, `wgpu` | 3.2 | 3.1 | 0.97 | 0.89 to 1.17 | 0.98, but 0.92 to 1.06 in each run |

With `wgpu` there is no gain and no clear loss. The machine has no graphics card, so Windows' stand-in for one did the drawing. This says nothing about a real card.

**One check that was set for the trial is not met.** It asked for 1.05 in the sum of everything that the trial measured. That sum, scrolling included, is 1.01 times less, and in one of the five runs the program with the profile needed more. 88% of it are the scrolling runs, which last a fixed time, so more pictures use up what each one saves, and most of that is the runs with the stand-in. The sum is therefore a poor measure of the gain, but that was seen only after the figures were there. The release keeps the profile because of the pages and of scrolling drawn by the processor.

- **What is recorded:** eight pages of our own in `etc/pgo/pages/` (boxes, text, painting, pictures, changes to a page, scrolling, a script of 17 parts, and a loop in WebAssembly), and nine files of eight public libraries, which `libraries.tsv` pins by version and SHA-256. They are fetched when a profile is recorded. Two of the pages are opened over HTTP as well. Three pages work in animation frames (changes, painting, scrolling): the window stays on each of them for more than ten seconds, the page tells `build.py` when its last frame is done, and the build stops if it has not. The window also scrolls a page and runs its own check, drawn once by the processor and once by `wgpu`. No script of a site is used, and nobody's library is in the repository.
- **Where the profile is kept, and how old it may get:** it is recorded new in every release build, from the source that is built, so it has no age. It is not checked in (90.6 MB for the window). The release holds it beside the zip.
- **Repeatable only with the kept file:** two recordings of the same program did not give the same bytes. `build.py --profile FILE` builds with a kept file and records nothing. It needs the same `--work` as the recording, because that path is one of the compiler's flags. Tried once for the window on Windows: of 158 million bytes 8 differed. Which ones was not looked at. That build linked the whole program again but compiled only `preck-shell` new and took the other crates from the build before, so a build from nothing is not tried.
- **What the build takes longer:** for the window on Windows, on a runner like the release build's, 3,247 s without a profile, and 4,297 s for the counting build and 2,760 s for the second with one: 63 minutes more, 2.2 times as long. In the trial, 1,929 s without, and 3,315 s, 106 s of training and 1,613 s with one: 52 minutes more. servoshell on Boa, on Linux with 8 jobs: 1,958 s without, and 2,683 s for the counting build alone.
- **An ordinary check does not get slower:** nothing calls the tool but a person and the release build. No profile is in `Cargo.toml` or in `mach`.

**A trap, which cost the first measurement.** With our first training the 99 sites gained only 1.04 to 1.07 times. The counting build had written a random number of 15 digits as the count of one place, the remainder of two BigInts. That was more than 99.99% of all counts, so the compiler took the rest of Boa for code that hardly runs. The training no longer takes such a remainder, and `build.py` stops when one place holds more than half of all counts. In the sound profiles that was 2 to 3% for Boa on Linux, 11% for Boa on Windows, and 20% for the window, where the processor filled rectangles pixel by pixel. After that our profile and the one from the sites overlap by 61%, before by 0.001%.

**Pulley's tail loop (issue #2677).** Optimised builds by `mach` for Linux and Windows run WebAssembly on Boa with Pulley's other loop, where each instruction calls the next one. Stable Rust does not promise that the compiler makes these calls jumps; without that the stack overflows. So after every release build, with a profile or without, the finished program runs a loop of 100 million rounds in WebAssembly (`etc/pgo/pages/wasm.html`), and the build fails if it does not come to its end with the right result. Debug builds keep the loop of before.

#### The whole browser on Boa with the profile (30 December 2026)

`servoshell` of `dev` at `717faf53b0` (Boa `7d0bee8d`), release, built twice on the same Linux machine: as it is, and with `etc/pgo/build.py`. The training holds none of the sites below. This is step 1 of [late-sites-again.md](boa-swap/late-sites-again.md), which calculated 10 to 16 s of 148 s.

**Visits to real sites, until the page can be used.** The 12 slow sites that count there, three visits with each build in turns, on the quiet Google machine. Sum over the sites of the means, seconds, with the standard error from the spread of the visits ([`step4-whole-browser-visits.tsv`](../measurements/boa-speed/step4-whole-browser-visits.tsv); the same rounds held SpiderMonkey as `sm` and, without its compilers, `nojit`):

| | Without the profile | With it | Difference |
| --- | ---: | ---: | ---: |
| Until usable | 161.0 ± 2.9 | 142.5 ± 3.2 | **18.6 ± 4.3 less, 1.13 times; less at all 12 sites** |
| of it the page's thread computing | 100.9 | 88.5 | 12.4 ± 3.5 less, 1.14 times |

The visits to position 14 take the two courses too (without the profile 26.9, 20.8 and 21.3 s, with it 17.6, 25.4 and 24.8 s), so its difference of 0.4 s is probably too small.

For comparison, in the same rounds SpiderMonkey needed 94.2 ± 7.9 s, and 147.5 ± 11.5 s without its compilers (one of those visits never became usable and is left out). Visits of 40 s to positions 14, 26, 36 and 78, two with each build: the page's thread computes 58.3 s without and 51.1 s with the profile ([`step4-whole-browser-window.tsv`](../measurements/boa-speed/step4-whole-browser-window.tsv)). `causes.py` puts almost nothing under "other built-ins" for the build with the profile. Compare the two builds by their totals, not cause by cause.

**Recorded sites, without a network.** Positions 14, 26, 57, 78, 89 and 99, eight replays with each build in turns. Time and memory are from the Google machine, which has no processor counters; instructions are from the same two programs and recordings on a second machine. Medians ([`step4-whole-browser-replays.tsv`](../measurements/boa-speed/step4-whole-browser-replays.tsv)):

| Position | Busiest script thread, s | Its instructions, billions | Peak memory of all processes, MiB |
| --- | ---: | ---: | ---: |
| 14, short course (time: 1 and 4 replays; instructions: 2 and 6) | 22.7 and 21.0, 1.08 times | 184.8 and 173.2, 1.07 times | 1,833 and 1,793 |
| 14, long course (time: 7 and 4 replays; instructions: 6 and 2) | 26.5 and 23.5, 1.13 times | 224.1 and 210.5, 1.07 times | 1,800 and 1,797 |
| 26 | 10.3 and 9.3, 1.11 times | 99.1 and 89.5, 1.11 times | 1,105 and 1,110 |
| 57 | 18.4 and 16.3, 1.13 times | 136.0 and 127.0, 1.07 times | 1,151 and 1,132 |
| 78 | 7.9 and 7.1, 1.13 times | 38.8 and 34.0, 1.14 times | 2,495 and 2,486 |
| 89 | 21.3 and 18.1, 1.17 times | 262.9 and 243.5, 1.08 times | 1,300 and 1,335 |
| 99 | 39.3 and 36.5, 1.08 times | 140.8 and 128.7, 1.09 times | 2,093 and 2,096 |
| **Sum, with 14's short course** | 120.0 and 108.3, **1.11 times** | 862 and 796, **1.08 times** | no difference |
| **Sum, with 14's long course** | 123.7 and 110.7, **1.12 times** | 902 and 833, **1.08 times** | no difference |

Each cell has the build without the profile first. Position 14 takes one of two courses, and the two builds took them in different numbers, so each course is compared by itself: a median over all eight replays would compare different work. Over all threads of the browser the instructions are 1.05 times fewer. The processor time of all threads shows no difference in the sum (668 and 664 s), because positions 14 and 99 keep drawing until the replay's limit of 120 s; at the other four it is 1.06 to 1.11 times less.

**The frozen benchmark** (`preck-js-measure`, built both ways, 99 sites, five runs in turns, [`step4-whole-browser.tsv`](../measurements/boa-speed/step4-whole-browser.tsv)): first visit 40,703 ms without and 34,535 ms with the profile, **1.18 times** (1.17 to 1.18 in each run); hot loops 1,251 and 1,007 ms, 1.24 times (1.21 to 1.24). Counted once, it executes 1.14 times fewer instructions on a first visit and 1.16 times fewer in the hot loops ([`step4-whole-browser-counted.tsv`](../measurements/boa-speed/step4-whole-browser-counted.tsv)).

**What it costs**, one build each on the Google machine while other jobs ran, so the seconds are rough:

| `servoshell` on Linux | Without | With the profile |
| --- | ---: | ---: |
| Build, seconds | 2,150 | 4,695 (2,823 counting, 1,852 with the counts) |
| Peak anonymous memory of the build's processes, GiB | 12.0 | 21.2 counting, 11.5 with the counts |
| Program, MB | 195.3 | 177.7 |
| Program without symbols, MB | 166.2 | 146.6 |

**What follows.** The release workflow needs no change: it builds with `etc/pgo/build.py` whichever engine `RELEASE_ENGINE` names, and the training that was made for the window on SpiderMonkey also serves Boa. No check of a pull request records a profile, so none gets slower. **On Windows** recording and using a profile works with Boa too: a trial of the release build (issue #2119, run 52844362095, 30 December 2026) took 220 of its 330 minutes ([releases.md](../checks/releases.md#releases)). Against a trial without a profile (run 52803239295) the zip went from 85,532,121 to 78,181,267 bytes, the unpacked folder from 225,839,713 to 200,801,377 bytes, and the working set with one page from 167 to 158 MB (median of 10 runs each on a virtual machine). **Not measured** there: the speed of scripts and of scrolling.

### Step 5, the collector: it starts later and grows further

One topic of the fork, `gc-growth` (issue #750). The other parts of step 5 are not in it.

**The rule.** The first limit is 16 MiB (before: 1 MiB). After every collection that the allocator starts, the limit becomes three times what is alive, at least 16 MiB and at most 64 MiB above what is alive. It can come down again; before, it only rose.

**Memory outside the heap.** Much memory belongs to a value but lies outside its own allocation. It is reported where it is allocated and added to the count for the decision to collect, until the next collection: the data of array buffers (shared ones too), the text of strings of every length, the element vectors and sparse elements of objects and arrays, their named properties (the values and the property tables), private elements, the bindings of function and block environments, the entries of maps and sets, and big integers.

**The bound on garbage.** The count of one page's heap, with what was reported, stays below the larger of 16 MiB and 64 MiB above what the last such collection left alive, plus what is allocated between two allocations of the heap. Not reported, and so outside this bound, among others: compiled regular expressions, what a suspended generator or async function has saved, and lists inside built-in objects such as promises. Garbage made of these is collected when the small boxes that own it reach the limit, which is later than with the 1 MiB of before.

All 99 heavy sites of the second recording, three runs in turns, 23 December 2026, step 3 switched on in both. Before is `preck-0.22` at `6108cca8`. Processor time in milliseconds, median (smallest to largest).

| Measure | Before | With the rule | Times less |
| --- | ---: | ---: | ---: |
| First visit | 116,771 (108,132 to 119,409) | **111,806** (104,734 to 112,656) | **1.04** |
| Later visit | 116,685 (111,649 to 117,702) | **110,659** (107,728 to 112,149) | **1.05** |

The hot loops, seven runs one at a time, took 4% longer (3,801 to 3,959 ms) and executed 1.3% more instructions; they were measured before named properties, environments and short strings were reported. In the three runs of the final build above, which shared the machine with other jobs and differ by half between runs, no difference shows.

The sum of the sites' peaks of memory goes from 10,082 to 10,694 MiB (6% more), the median site from 93 to 95 MiB, the largest from 235 to 239 MiB, and the largest increase is 46 MiB. The long page of the next table peaks at 687 MiB instead of 1,085 and ends at 81 MiB instead of 739. Its twenty pages take 3,419 MiB instead of 3,263 (5% more).

Peak memory in MiB of loops that drop what they make, each stopped after 90 or 150 seconds, on a GitHub runner:

| A loop that drops | Before | With the rule |
| --- | ---: | ---: |
| objects with 10,000 named properties | 3,852 | 30 |
| typed arrays of 1 MiB | 2,031 | 35 |
| strings of 100,000 characters | 1,019 | 29 |
| big integers of 100 KB | 989 | 34 |
| objects with 100 properties, each a string of 190 characters | 464 | 60 |
| regular expressions of 2,200 characters (not reported) | 433 | 240 |
| sparse arrays of 1,000 elements | 420 | 71 |
| typed arrays of 64 KiB | 260 | 34 |
| arrays of 1,000 numbers | 148 | 67 |
| objects with 1,000 named properties | 119 | 39 |
| strings of 200 characters | 87 | 204 |
| typed arrays of 4 KiB | 68 | 73 |
| objects with 100 named properties | 46 | 45 |
| small objects with a small array | 18 | 163 |

The last row and the strings of 200 characters are the price of the later start: their garbage now grows towards the bound before it is collected, and stays there.

**How the rule was chosen.** Seven rules, three runs in turns, first visit, step 3 on (`preck-0.22` at `07f08235`), before memory outside the heap was reported; the figures of this table are those of the rules without it. "Without parse" is the time on the clock less `Script::parse`. The memory of a site is the largest resident size of its process (median of the runs). The long page makes garbage for ten minutes; it holds 2 million objects at the start and drops all but 100,000 of them after one minute. The twenty pages are twenty heavy sites whose processes are kept alive at once.

| First limit, growth, most garbage | Processor time, ms | Without parse, ms | Sum of the sites' peaks, MiB | Largest site, MiB | Long page: peak / end, MiB | Twenty pages, MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 MiB, 1.4 times, no bound (before) | 124,355 | 105,246 | 10,015 | 244 | 1,398 / 1,002 | 3,212 |
| 16 MiB, 3 times, no bound | 114,653 | 94,672 | 11,007 | 269 | 1,556 / 110 | 3,482 |
| 64 MiB, 1.4 times, no bound | 113,972 | 95,219 | 12,667 | 270 | 787 / 161 | 3,889 |
| 16 MiB, 3 times, 32 MiB | 115,720 | 98,765 | 10,994 | 251 | 598 / 96 | 3,496 |
| **16 MiB, 3 times, 64 MiB** | **112,766** | **92,761** | **11,000** | **270** | **753 / 89** | **3,517** |
| 32 MiB, 3 times, 64 MiB | 114,830 | 94,929 | 11,555 | 259 | 832 / 103 | 3,596 |
| 32 MiB, 3 times, 128 MiB | 112,503 | 92,195 | 11,556 | 259 | 1,116 / 99 | 3,597 |

- **The six new rules are close in time** (1.07 to 1.11 times less than before), so memory decides. A bound on the garbage keeps the long page small while it holds much; a rule that can come down keeps it small afterwards. Without the second, the page ends at 1,002 MiB.
- **Less than the plan's numbers promised.** Section 6 measured 0.72 to 0.84 of the running time before step 3. Here the time without parse went to 0.88 without the reports, and reporting memory outside the heap takes part of that gain again: more collections find what was dropped.

**What one collection costs**, profiled once on the site at position 175 (step 3 off): about 35% of its instructions trace the live values, 23% are jemalloc freeing the garbage, and 14.5% are in `mark_heap`. A collection that finds garbage marks the heap a second time after the finalizers, because a finalizer may bring a value back to life. Skipping that safely is not a small change, and it is not made here (it is in the next section).

**Tests.** Test262 before and after: 45,041 pass and 6,991 fail, both. The fork's tests of the collector, the strings and the engine pass. The browser's tests of the DOM objects were run against the rule without the reports, with and without a collection at every step, and passed with one change: the test that expects 10 MiB of outside memory to start a collection needs 20 MiB, which goes in with the new revision of Boa.

The gain is not yet in the table below: the distance is measured again when the browser has this Boa.

### The collector looks at new objects first (issue 1942), 26 December 2026

Three topics of the fork, `gc-second-marking`, `gc-young` (fork pull request 158) and `gc-unwind-and-revival` (162). Every collection went over the whole heap, and one that found garbage did it twice. On the seven sites where Boa was late, that was 13 % of the time of scripts in load and 19 % in a minute of use.

**The rule.** After 8 MiB of new memory a *young* collection counts handles in, marks and frees only what was allocated since the last collection. What survives is old, and only a full collection frees it. A full collection runs by the rule of `gc-growth`, as before.

- **How an old object that points to a new one is noticed: by the count of references, and no write is noted down.** Each allocation knows how many handles to it there are. A young collection counts the handles that it finds inside the new objects. A handle in an old object is not among them, so its target has more handles than were found and is a root, as if the stack held it. CPython's collector [does the same](https://github.com/python/cpython/blob/main/InternalDocs/garbage_collector.md). So a write costs nothing more, neither in script nor through the browser's own handles, and nothing moves.
- **What this rests on:** the three functions that report the handles of a value (`trace`, `trace_non_roots`, `run_finalizer`) report the same ones, each at most once. An owner that is shared (`Rc`, `Arc`, `ServoArc`) reports what it holds only while it is the sole owner; for `ServoArc` that was a change in the browser (pull request 2020). A build with debug assertions checks this at every collection, with one gap: a handle that two owners report is noticed only if its target has fewer handles than reports.
- **Weak maps and weak references:** an entry whose key is freed is emptied in the same collection. An old entry has an old key, so a young collection need not look at it.
- **Finalizers:** what a finalizer keeps alive stays. The handles in the dead values are counted once more after the finalizers, and only if something came back is there a second marking.
- **Memory outside the heap** is charged to what survives, by its share, and blocks of 16 KiB and more whole. After 128 MiB of reports of smaller blocks the next collection is a full one (fork pull request 191, in the browser since the pin to `554f5a71`, 28 December; [collector-slices.md](boa-swap/collector-slices.md)). **Since the pin to `bab3e1ad`** (29 December): a string of any length is taken out again when it is freed and is no part of those reports (before, only a text of 16 KiB or more was taken out, fork pull request 182). After a full collection that found next to no garbage among the old objects, the limits are twice as high: 256 MiB of reports instead of 128, and 128 MiB of garbage instead of 64 (fork pull request 201; [collector-waits.md](boa-swap/collector-waits.md)).
- When more than three quarters survive a young collection, there is no other before the next full one. Since 182 not after a collection that had less than 2 MiB of new objects to look at.

**Real pages.** `servoshell`, release build, load and a minute of use as in "Real pages in the browser" and on the same machine, which did other work too; both builds in turns, three visits each to the first five sites, five to position 36 and two to the last three. Before is the fork at `c4a14b6d`, after is `gc-young` on it (`58f33b91`), so without `gc-unwind-and-revival`. The share is the collector's part of the processor time of scripts, median. The last column is worked out from the two shares: how much less script time the same work takes. It is not the time of the visits, which do not do the same work twice.

| Position | Before | After | Less script time for the same work |
| --- | ---: | ---: | ---: |
| 12 | 18.5 % | 10.8 % | 8.6 % |
| 40 | 29.4 % | 20.9 % | 10.7 % |
| 44 | 31.7 % | 29.4 % | 3.2 % |
| 13 | 5.1 % | 3.3 % | 1.9 % |
| 26 | 11.4 % | 5.1 % | 6.7 % |
| 36 | 39.2 % | 36.8 % | 3.9 % |
| 88 | 17.0 % | 13.1 % | 4.5 % |
| 95 | 9.7 % | 6.4 % | 3.5 % |
| 100 | 28.2 % | 16.5 % | 14.0 % |

- **The bar was 5 % on positions 12, 40 and 44. Position 44 does not reach it;** the mean of the three is 7.5 %, and it was built for that.
- **Loading is not slower.** Position 36 looked so at first. 25 loads with each build in turns: median 7.0 s before and 7.1 s after.
- **What is left on position 36:** a full collection still follows after every four young ones. It looks as if the page makes blocks of many MiB outside the heap again and again, which the rule above charges whole. This is read from the log and the code, not measured.

**The longest pause** is a full collection, and that one is not shorter for being rarer. On the clock, milliseconds, the median of the visits' longest:

| Position | 12 | 40 | 44 | 13 | 26 | 36 | 88 | 95 | 100 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Before | 391 | 773 | 1,317 | 98 | 130 | 399 | 390 | 178 | 382 |
| After | 200 | 879 | 391 | 114 | 79 | 412 | 282 | 84 | **642** |

On positions 44 and 95 every visit after was shorter than every one before; each was measured in one run only. On position 26 that was so in this run, but not in the second one (the run of the peak memory below, four visits with each build): there the median went from 147 to 173 ms (134 to 296 before, 118 to 291 after). On position 12 it went from 344 to 208 ms in the second run (167 to 449 before, 187 to 473 after). So neither of these two is clearly shorter or longer. On positions 13, 36, 40 and 88 the visits of the two builds overlap as well.

On position 100 both visits were **longer** (631 and 653 ms, before 379 and 384); why was not looked into. In all, the page stands still for less time there: 8 and 7 full collections instead of 42 and 40, together 1.5 and 1.6 s instead of 8.7 and 8.2 s.

On ten lighter sites (1, 9, 10, 11, 13, 19, 30, 31, 43, 50), two visits each, first one build and then the other, the longest pause went from 44 to 22 ms (the median of each site's visits as in the table, then the median of the ten sites); on position 50 it went from 85 to 108. There the build before had neither this change nor `swept-handles`. Full collections in slices are issue [#2013](https://github.com/preck-dev/project-sisu/issues/2013).

**Peak memory** of the largest content process, a second run (the fork at `fc12c650` before, `70958882` after), four visits with each build in turns, median (smallest to largest) in MiB:

| Position | Before | After 8 MiB (the rule) | After 4 MiB |
| --- | ---: | ---: | ---: |
| 12 | 482 (394 to 570) | 531 (524 to 535) | 545 (388 to 558) |
| 26 | 400 (398 to 404) | 403 (338 to 412) | 390 (363 to 423) |

On position 12 the median is 10 % higher, within what the build before does from visit to visit. A smaller limit does not help. The first run, with three visits, had larger differences on these two (458 to 537 MiB on 12, 345 to 399 on 26), and there too the visits of the builds overlap. On the other sites its median is 3 % higher (95) or lower than before (13, 36, 40, 44, 88, 100).

**Scripts.** 14 of them, 11 rounds in turns on one of GitHub's machines (Linux, four processors), `boa` in a release build. Processor time against the fork before (`2eae9432`), middle of the pairs. `gc-young` is `5aaacbf0`; the last build is `86c7a955`, with `gc-unwind-and-revival` too, which is what the browser gets. (`intl-scientific`, `host-prototype-circle` and a lint are in both as well.)

| Script | `gc-young` | With `gc-unwind-and-revival` |
| --- | ---: | ---: |
| much alive, much garbage | -40.4 % | -38.4 % |
| small arrays | -26.2 % | -23.4 % |
| strings | -24.5 % | -21.9 % |
| garbage only | -22.8 % | -20.6 % |
| buffers of 4 KiB | -18.6 % | -16.4 % |
| promises | -16.2 % | -12.4 % |
| closures | -22.1 % | -14.9 % |
| buffers that are kept | -11.2 % | -8.7 % |
| named properties | -5.7 % | -2.5 % |
| the hot loops (`kernels.js`) | -4.3 % | -4.4 % |
| buffers of 1 MiB | -3.7 % | -3.7 % |
| weak map | -3.7 % | +0.5 % |
| everything lives for a while, then dies | -2.9 % | +2.7 % |
| a large old tree that gets new children | +0.1 % | +2.6 % |
| **all, geometric mean** | **-15.3 %** | **-12.3 %** |

- The same program against itself: -0.2 % over all, -1.6 to +0.7 % for one script.
- **`gc-unwind-and-revival` costs 3.3 % of the time of these scripts, and closures 9 %.** It counts the handles in the dead values once more after the finalizers. The hot loops do not pay for it (+0.1 %). It mends faults of memory (issue 1992), so it stays. What it costs on real pages was not measured: the table of pages above is without it.
- **The longest pause** of the 11 rounds got shorter on most scripts, for example from 35 to 6 ms (garbage only) and from 120 to 67 ms (much alive). It got longer on three, with the last build: on the tree from 128 to 144 ms, on the script where everything lives for a while from 56 to 61 ms, and on the hot loops from 15 to 17 ms.
- **Peak memory**, median, falls where nearly all is garbage (closures 102 to 35 MiB, promises 121 to 49, garbage only 87 to 40) and changes by 5 MiB at most in the scripts where much lives (much alive, tree, weak map, everything for a while).

**Tests, on `86c7a955`:**

- Test262 with the optimiser on, as in the browser: 44,958 pass before and 44,969 after, no panic. The 11 tests that differ are all of `Intl.NumberFormat`, pass now, and come from `intl-scientific`.
- The browser's own types in a debug build, so with the collector's checks on: 453 tests of `preck-js`, `preck-js-check` and `preck-dom-check`, and 258 of the generated bindings, which also pass with a collection at every allocation.
- Before that, on `gc-young` alone, all of Test262 in a build with the checks on passed without one of them stopping, with young collections at random intervals and after every 128 KiB.

**The same scripts again without the feature `trace`,** 27 December 2026. The table above is of Boa's command line, which is built with `trace` and so without the short loop that the browser runs (`Context::run_simple`). This run has the engine in a small program built as the browser has it, on the same commits: 11 rounds in turns, on a shared and loaded Linux machine with an Intel Xeon Platinum 8581C (a load of 24 to 35 on 32 cores). Processor time against the fork before, middle of the pairs; the last column is the same program as before, so it shows the noise:

| Script | `gc-young` | With `gc-unwind-and-revival` | Before, again |
| --- | ---: | ---: | ---: |
| much alive, much garbage | -38.3 % | -34.1 % | +2.5 % |
| buffers of 1 MiB | -16.4 % | -17.2 % | -0.6 % |
| strings | -7.0 % | -2.5 % | -1.6 % |
| garbage only | -6.3 % | -7.2 % | -0.7 % |
| named properties | -5.2 % | -2.4 % | -1.4 % |
| promises | -5.1 % | +2.6 % | -0.1 % |
| buffers that are kept | -5.1 % | -7.3 % | -6.8 % |
| buffers of 4 KiB | -4.8 % | -2.7 % | +0.9 % |
| a large old tree that gets new children | -4.2 % | +7.4 % | -0.5 % |
| closures | -4.0 % | +10.1 % | +0.8 % |
| small arrays | -2.0 % | +4.4 % | +6.6 % |
| the hot loops (`kernels.js`) | -0.6 % | -4.3 % | -7.0 % |
| everything lives for a while, then dies | +7.0 % | +9.5 % | -2.0 % |
| weak map | +9.1 % | +17.0 % | +2.0 % |
| **all, geometric mean** | **-6.6 %** | **-2.8 %** | **-0.6 %** |

- **The gain is about half of what the first table says,** and most of it is one script, the one with much alive and much garbage. The sum of the 14 medians goes from 15.8 to 14.4 s, and to 15.2 s with `gc-unwind-and-revival`.
- The two runs differ in the machine and in the program around the engine as well, not only in `trace`, so the difference is not put down to `trace` alone. A single script moves by up to 7 % with nothing changed.
- This program does not report its collections, so there are no pauses in this run.
- The table of real pages above is of the browser itself and does not change.

The visits are in `collector-visits.tsv`, the scripts in `collector-scripts.tsv` and, without `trace`, in `collector-scripts-plain.tsv`.

### Step 5, calls and variables: the first four topics

Four topics of the fork, all merged since. They were measured before their reviews, on the fork without `gc-growth`.

**All programs of this section and the three after it were built with Cargo's own settings (16 codegen units, no link-time optimisation), not as the browser is released** (section "Step 4"). So a counted change of less than about 3% may be chance here too; "Step 5, four more topics" says why. That covers `own-write` and `value-drop` (1%), `text-copies` at positions 135 and 173 (3%), the first `check-names` (0.8%) and the two topics with 1.6% together.

The topics:

- **`open-environments`:** the variables of a call that an inner function may use stay off the heap until something keeps them. Section 6 has the numbers that led to it: 27% of the calls make such an environment, and nine of ten are not needed once the call is over.
- **`name-access`:** such a variable is read and written at its place directly, when no `with` and no `eval` can have moved it.
- **`own-write`:** a write to a property that is there looks its name up once and not three times.
- **`value-drop`:** a number is dropped without a call.

Instructions in millions, one counted run, first visit, 23 December 2026. Each column has the topics before it as well:

| Position | Before | `open-environments` | and `name-access` | and `own-write`, `value-drop` | Times fewer |
| --- | ---: | ---: | ---: | ---: | ---: |
| 53 | 12,196 | 12,190 | 12,196 | 12,154 | 1.00 |
| 135 | 40,678 | 34,104 | 32,288 | 32,204 | 1.26 |
| 175 | 52,491 | 37,684 | 35,419 | 34,746 | 1.51 |
| All three | 105,365 | 83,978 | 79,904 | 79,104 | **1.33** |

Processor time in milliseconds, five runs in turns, median (smallest to largest), added up over the eight sites of the usual ten that are in the second list:

| | Before | `open-environments` | and `name-access` | All four | Times less |
| --- | ---: | ---: | ---: | ---: | ---: |
| First visit | 48,341 (42,670 to 52,073) | 40,186 (36,785 to 42,568) | 39,034 (33,310 to 41,424) | 39,382 (32,670 to 41,390) | **1.23** |
| Later visit | 48,632 (38,861 to 52,023) | 40,515 (34,130 to 42,521) | 39,098 (31,656 to 41,199) | 39,668 (34,729 to 41,227) | **1.23** |

- **`open-environments` is nearly all of it.** `own-write` and `value-drop` save 1% on these sites, although they save up to 38% of a small loop that does nothing else: on pages the inline cache already knows most writes.
- **Position 53 gains nothing.** It is a site of parsing. On the whole list the gain is therefore smaller than here; it was not measured there.
- **Measured without step 3**, which is off in all columns. Step 3 takes away parsing only, so with it the same saving is a larger share.
- **The hot loops say nothing:** 5,737 ms before and 4,526 ms after, but the five runs of the build before lie between 4,021 and 6,602 ms. The run with step 3 (next section) measured them again and shows no gain: 5,941 ms before (4,372 to 6,683), 6,252 with the four topics (4,850 to 6,615) and 6,021 with step 3 as well (4,935 to 6,731).
- Test262: no test changes (44,786 pass). 7,787 random programs give the same as before.

The files are `step5-counted.tsv` and `step5-ten-sites.tsv`.

### Step 5, calls and variables, together with step 3

When this was measured, step 3 was in the fork but switched off, until a script that nests very deep threw an error there and did not end the process. It is on since 24 December 2026, in the browser too. This is what the switch brought on the eight sites above, all of them heavy (processor time in milliseconds, five runs in turns, first visit, 23 December 2026):

| | Median (smallest to largest) | Times less |
| --- | ---: | ---: |
| Before step 5 | 51,780 (44,860 to 53,635) | 1.00 |
| The four topics, step 3 off | 40,940 (37,855 to 42,398) | 1.26 |
| The four topics, step 3 on | 21,085 (18,691 to 21,940) | **2.46** |

**A fault that this profile showed:** a function that waits was not parsed, but its text was still read character by character, once for each function around it. On position 53 the lexer took 20.7 million steps for 0.9 million tokens. The topic `text-copies` (merged) copies and counts such a text in blocks. Instructions in millions, one counted run, first visit, step 3 on:

| Position | Before | `text-copies` | |
| --- | ---: | ---: | ---: |
| 53 | 4,429 | 2,700 | -39% |
| 119 | 5,899 | 4,367 | -26% |
| 129 | 6,312 | 4,186 | -34% |
| 135 | 28,336 | 27,494 | -3% |
| 171 | 11,116 | 9,540 | -14% |
| 173 | 5,100 | 4,924 | -3% |
| 175 | 27,679 | 26,414 | -5% |
| 184 | 13,009 | 11,157 | -14% |
| All eight | 101,879 | 90,781 | **-11%** |

In processor time the difference is within the spread of the runs (14,667 ms before, 13,738 ms after). A second change, `check-names`, lets the check read a name eight bytes at a time; its first version gave another 0.8%.

**What is left on the two sites that run most** (positions 135 and 175, with all of the above): 53,713 million instructions for 262 million opcodes, so about 205 for each. 28% of them are in the handlers of the opcodes themselves and 6% in the loop around them. A call costs roughly 700, and about 500 more where it has an environment for its variables, as two calls of three have there; both are sums over the functions that every call goes through. These are the next places to look at.

Two more topics, cheaper frames of calls and cheaper copies of values, gave 1.6% together on three sites and were not handed in alone; the first is part of `binding-list` below.

The files are `step5-late-counted.tsv`, `step5-late-ten-sites.tsv`, `step5-text-counted.tsv` and `step5-text-ten-sites.tsv`.

### Step 5, four more topics

- **`lean-handlers`:** the handler of an opcode does less around its own work. Reviewed, not merged when this was written.
- **`binding-list`:** the variables of an environment are one list, whose memory the next call uses again. In review.
- **`check-names`:** the check of step 3 reads a name eight bytes at a time. Merged.
- **`lean-lexer`:** the parser reads names and strings in runs, and an expression that is one token skips the levels of the grammar. In review.

Change of the instructions, one counted run for each build, first visit, step 3 on, 23 and 24 December 2026. The first two columns are from one job, each of the others from a job of its own, and each column compares two builds that differ in that topic only:

| Position | `lean-handlers` | `binding-list` | `check-names` | `lean-lexer` |
| --- | ---: | ---: | ---: | ---: |
| 1 | not counted | not counted | not counted | -2.8% |
| 53 | -0.5% | -0.7% | -5.6% | -6.6% |
| 119 | -1.3% | -1.0% | -3.5% | -7.7% |
| 129 | -1.1% | -0.6% | -4.4% | -6.8% |
| 135 | -6.1% | -5.1% | -0.4% | +0.2% |
| 171 | -4.1% | -1.1% | -1.1% | -4.2% |
| 173 | -6.2% | -2.6% | -0.3% | -1.3% |
| 175 | -5.7% | -8.7% | -0.5% | +0.3% |
| 184 | -3.4% | -0.9% | -1.6% | -4.2% |
| All added up | **-4.6%** | **-4.2%** | **-1.2%** | **-1.9%** |
| Mean of the sites | -3.5% | -2.6% | -2.2% | -3.7% |

- **Changes of less than about 3% in this table may be chance**, and so may those of the two sections before it. With 16 codegen units it changes from build to build which small functions are put into their callers. In a later comparison of two builds, about 2% of all instructions moved in functions that the change did not touch. So the sums of `check-names` and `lean-lexer` are not proven; the gains of 4 to 8% at single positions are more than this effect was there. They were counted again with the settings of the release: next section.
- **The columns must not be added up to a gain in time.** They are instructions, on eight or nine heavy sites, two of which (135 and 175) are more than half of the sum.
- `binding-list` stands on one topic more in both of its builds, `cheaper-calls`, which is handed in with it.

The file is `step5-topics-counted.tsv`.

### Step 5, counted with the settings of the release

One job on 24 December 2026, all builds with fat link-time optimisation and one codegen unit, one counted run each, first visit, step 3 on. Instructions in millions. Each column has the topics of the columns before it as well:

| Position | Before | `lean-handlers`, `binding-list`, `lean-lexer` | and `simple-opcodes` | and `lean-calls` | All |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 2,993 | 2,761 | 2,708 | 2,701 | -9.7% |
| 53 | 2,477 | 2,274 | 2,268 | 2,265 | -8.5% |
| 119 | 4,025 | 3,619 | 3,599 | 3,597 | -10.6% |
| 129 | 3,810 | 3,472 | 3,456 | 3,451 | -9.4% |
| 135 | 24,584 | 21,547 | 20,864 | 20,584 | -16.3% |
| 171 | 8,940 | 8,156 | 7,887 | 7,849 | -12.2% |
| 173 | 4,681 | 4,088 | 4,057 | 4,022 | -14.1% |
| 175 | 24,642 | 21,156 | 19,849 | 19,487 | -20.9% |
| 184 | 10,410 | 9,401 | 9,316 | 9,268 | -11.0% |
| All added up | 86,562 | 76,474 | 74,005 | 73,225 | **-15.4%** |
| Mean of the sites | | -10.3% | -1.9% more | -0.6% more | -12.5% |

- **"Before"** is the fork's `preck-0.22` with `own-write` and `check-names` (`c77172e2`).
- **The three topics of the first step hold:** 11.7% together, where the single counts of the section before come to about 10%. They were not counted apart from each other here.
- **`simple-opcodes`:** opcodes that only move, compare or count run within the loop of the machine, and so do reads and writes of captured variables. 3.2% in the sum, up to 6.2% (position 175), hardly anything where little code runs. Without the captured variables it is 1.4%; two jobs with the old settings had said the opposite.
- **`lean-calls`:** a call no longer writes to a second list for backtraces, and does not count its variables again. 1.1% in the sum, up to 1.8%.
- **With these settings small changes can be read.** Compared function by function, nearly all of the difference is in the functions that a topic changes: for `lean-calls`, 777 of 781 million in five functions that a call goes through.
- Both are merged since: `simple-opcodes`, and `lean-calls` on 24 December 2026.

The file is `step5-release-counted.tsv`. Its column `config` says `dev`, `base`, `v2` and `calls` for the columns above, and `v1` for `simple-opcodes` without captured variables.

### Step 5, two small topics for reading scripts

Counted in the same way on 24 December 2026, on a newer state of the fork (`preck-0.22` at `f1a78756`, which has the three topics of the first step above, but not `simple-opcodes` and `lean-calls`). So the sums must not be compared with those of the table before. Instructions in millions:

| Position | Before | `regexp-check` alone | `name-lists` alone | Both |
| --- | ---: | ---: | ---: | ---: |
| 1 | 2,845 | -0.3% | -1.8% | -2.0% |
| 53 | 2,389 | -1.4% | -3.6% | -5.0% |
| 119 | 3,806 | -1.0% | -4.2% | -4.9% |
| 129 | 3,636 | -1.1% | -2.5% | -3.5% |
| 135 | 21,833 | -1.9% | -1.0% | -2.8% |
| 171 | 8,124 | -0.3% | -0.4% | -0.7% |
| 173 | 4,183 | 0.0% | -0.6% | -0.7% |
| 175 | 21,553 | -0.3% | -0.9% | -1.3% |
| 184 | 9,725 | -0.4% | -1.3% | -1.9% |
| All added up | 78,094 | -0.8% | -1.3% | **-2.1%** |
| Mean of the sites | | -0.7% | -1.8% | -2.5% |

- **`regexp-check`:** a pattern is tested without the flag `i`, because the rules of its grammar do not depend on it and the test looked up every letter in a table.
- **`name-lists`:** the lists of declared names answer at once whether they have a name; they were searched from the front.
- Neither was merged when this was written.

The file is `step5-reading-counted.tsv`. Its column `config` says `dev`, `recheck`, `names` and `two` for the columns above.

### Reads without a property descriptor

**`plain-get`:** a read that no inline cache answers takes the value or the getter straight out of the object. Before, it built a description of the property, copied the value out of it and dropped it. Counted in the same way on 24 December 2026, on `preck-0.22` at `fdf31348`, millions of instructions, first visit, step 3 on:

| Position | Before | `plain-get` alone | and `lean-calls` |
| --- | ---: | ---: | ---: |
| 1 | 2,730 | 2,715 (-0.6%) | 2,706 (-0.9%) |
| 53 | 2,259 | 2,256 (-0.1%) | 2,256 (-0.1%) |
| 119 | 3,595 | 3,585 (-0.3%) | 3,583 (-0.3%) |
| 129 | 3,491 | 3,471 (-0.6%) | 3,469 (-0.6%) |
| 135 | 20,610 | 20,342 (-1.3%) | 20,113 (-2.4%) |
| 171 | 7,955 | 7,817 (-1.7%) | 7,922 (-0.4%) |
| 173 | 4,125 | 4,028 (-2.4%) | 3,996 (-3.1%) |
| 175 | 20,006 | 19,896 (-0.5%) | 19,700 (-1.5%) |
| 184 | 9,462 | 9,329 (-1.4%) | 9,281 (-1.9%) |
| All added up | 74,233 | 73,438 (**-1.1%**) | 73,025 (**-1.6%**) |

Position 171 takes 1.3% more with `lean-calls` than without; why was not looked into. Test262 gives the same with both topics together, with step 3 on and off; one test of `Atomics.notify` fails now and then with and without it. `lean-calls` was merged on 24 December 2026, and `plain-get` was still in review that day. The file is `step5-reads-counted.tsv`.

### Less copying while a script is loaded

**`less-copying`** was chosen by a count over all 99 sites (the profile of 24 December below). The largest waste that was left was not in running but in copying and growing while a script is read:

- The interner keeps the engine's text of a name. The compiler had made it new at every use of a name, 14 million times.
- ASCII is changed between UTF-8 and UTF-16 in blocks, and the lexer takes the memory for a source text once.
- The check of the syntax finds a name of one letter by the letter. That is four of ten names.
- Nobody looks through a finished tree for a `{ a = 1 }` that is no pattern if the parser has not met one.

Instructions of a first visit, all 99 sites, one counted run with the settings of the release: 358,955 million before (`preck-0.22` with `plain-get` and `plain-add`) and 348,046 million after, **3.0% fewer**. The mean of the sites is 3.7%, from 0.6% to 15.2%; no site takes more. Test262 gives the same but for one test of `Atomics.notify` that fails now and then. The file is `step5-copies-counted.tsv`.

### New properties, `push`, and reads and writes with a computed key

Two topics of the fork, both in review on 24 December 2026. The second stands on the first:

- **`plain-define`:** a new property of an object literal or of a class goes into the object at once, when nothing can refuse it. `push` and `unshift` put all values in together. Before, each such property was first described and then checked against that description.
- **`borrowed-keys`:** `o[k]`, `o[k] = v` and a read of `o.name` that the inline cache answers use the object and the key where they are. Before, each was counted up and down again two to four times: about 80 of the 144 instructions of a read with a computed key.

Instructions of a first visit, all 99 sites, one counted run each, with the settings of the release:

| Topic | Before, millions | After, millions | Sum | Mean of the sites | Best and worst site |
| --- | ---: | ---: | ---: | ---: | ---: |
| `plain-define` | 350,549 | 346,454 | 1.17% fewer | 1.14% | 14.2% fewer, 1.6% more |
| `borrowed-keys` | 346,823 | 337,436 | 2.71% fewer | 1.66% | 11.1% fewer, 0.4% more |

- **The expectation was 1.5% and 4%**, so both brought less than expected.
- **Position 076 takes 1.6% more with `plain-define`:** the compiler no longer puts three small functions into the one that calls them, and that site writes 4.4 million elements. With `borrowed-keys` it takes 5.9% fewer than with `plain-define` alone.
- Test262 gives the same but for the test of `Atomics.notify` that fails now and then. The files are `step5-define-counted.tsv` and `step5-borrowed-counted.tsv`.

### A step back that the counts did not show: the stack of a worker

The fork's topic `stack-depth` lets the parser go deep without a crash. For that it looks at the stack that is left before it parses a text, compiles a function late or drops a syntax tree, and asks for 2 MiB in a release build. A thread that has only 2 MiB can never give that, so each time a piece of 8 MiB is mapped and unmapped.

Microseconds for one round, the least of five runs of 5,000 rounds on 24 December 2026, Boa alone, built with the settings of the release. Before is the fork at `ceed37c6`, after is `preck-0.22` at `24036ff2`:

| One round | Before, 2 MiB | After, 2 MiB | After, 8 MiB |
| --- | ---: | ---: | ---: |
| Parse two nested functions | 11.7 | 52.4 | 12.5 |
| Run the script `1;` | 4.6 | 27.6 | 4.9 |
| Run a script with two nested functions that throws | 13.7 | 65.2 | 17.1 |
| `new Function` and a call of it | 17.1 | 50.3 | 17.2 |

- **No released state of the browser was slower by it:** the Boa that was pinned then (`ceed37c6`) is from before the topic. The thread of a page has 8 MiB. Threads of workers and worklets had 2 MiB and have 8 MiB since pull request 1113, before the pin moves. A worker in the browser itself was not measured.
- **On 8 MiB the topic costs up to 9% more instructions** on such small texts (parsing the two functions: 55,609 before it and 60,751 with it).
- **Counting instructions does not find such a thing.** On 2 MiB the parse takes 10% more instructions than before the topic and 4.5 times the time: the rest is spent in the kernel, which Callgrind does not count. It was found because one slow test took three times as long.

The raw output is not in the repository.

### Where the time goes on all 99 sites after that

One counted run of all 99 heavy sites on 23 December 2026, first visit, step 3 on, with the topics above except `check-names` and `lean-lexer`: 437,399 million instructions.

| Part | Share |
| --- | ---: |
| The check of the syntax | 12.8% |
| Parsing (scripts 11.3%, functions at their first call 9.6%) | 20.9% |
| Scopes | 2.3% |
| Compiling | about 8% |
| Running, with everything that it calls | about 54% |

- **Running is now a little over half**, on the whole list and not only on the sites that hot code dominates.
- **The parser is the largest single part outside of it.** It takes about 1,950 instructions for each token, and the check, which makes no tree, about 290.
- The rest to 100% is not divided further. The raw output of the profile is not in the repository, because it is one large file for each site.

### The same profile on 24 December 2026

One counted run of all 99 sites with the build called "now" in the next section: 364,096 million instructions, 17% fewer than in the profile above.

| Part, with everything that it calls | Share |
| --- | ---: |
| The check of the syntax | 13.5% |
| Parsing whole scripts | 10.4% |
| Compiling whole scripts, with their scopes | 6.0% |
| Functions at their first call: parsing, scopes and compiling | 14.2% |
| Running, without that | about 55% |

- **Everything before running is 44%.** If all of it cost nothing, a first visit would be 1.8 times as fast, and not 19.
- **Running has no single large part left.** Reading and writing properties by name or by a computed key is about 18% of all instructions (the computed keys alone 9%), the loop of the machine with the simple opcodes that run inside it 12%, and no other function that only running needs has more than 2% of its own. So what is left for the interpreter is many small steps; a large one needs a compiler (step 8).
- **An inline cache for computed keys would bring almost nothing.** A read with a computed key takes 146 instructions, and only 59 of them are the lookup that a cache could save.
- **The waste beside it is a write that adds a property:** about 1,130 instructions on a plain object (3.7 million times on the 99 sites) and 610 on an array (4.3 million times), only for the last step, which builds a description of the property and checks it against nothing. The topic `plain-add` puts the value into the object at once if no prototype has a say.
- The shares are read off the call graph and rounded; about 1% is in none of the rows.

### The distance to 100 times

Measured on 24 December 2026: all 99 sites and the hot loops, three runs, the three builds in turns. Processor time in milliseconds, median (smallest to largest):

| Measure | Baseline | Steps 1 to 3 | Now | Against the baseline | Still missing |
| --- | ---: | ---: | ---: | ---: | ---: |
| First visit | 365,040 (337,942 to 367,128) | 106,208 (100,799 to 106,859) | 70,375 (64,220 to 71,019) | **5.2 times** | 19 times |
| Later visit | 352,640 (338,688 to 364,607) | 103,781 (100,242 to 104,354) | 69,278 (67,359 to 70,523) | **5.1 times** | 20 times |
| Hot loops | 11,833 (10,430 to 13,681) | 5,104 (3,977 to 6,632) | 4,457 (2,853 to 4,933) | **2.7 times** | 38 times |

- **"Baseline" and "Steps 1 to 3" are the same two programs as on 23 December**, not built again. They gave 3.4, 3.3 and 2.3 times then, and 3.4, 3.4 and 2.3 now.
- **"Now"** is the fork's `preck-0.22` at `8a98813e` with `lean-calls` (merged later that day), the switch of step 3 and `plain-get` (both still in review that day), built with fat link-time optimisation and one codegen unit. The other two were built without those settings. So 1.5 times came on a first visit since step 3, from the settings and from step 5 together; this run does not tell them apart.
- **The browser did not have the build "now" when it was measured:** its pinned Boa was `9f980488`, with step 3 switched off and without `lean-calls` and `plain-get`. Pull request 1228, merged later that day, moved it to `dd43ee7f`, which has the first two and not `plain-get`. Pull request 1299 moved it on to `233e3995` in the evening of the same day, with `plain-get` and `plain-add`. The browser itself was not measured.
- **The machine did other work at the same time.** All three builds took longer than on a quiet machine (the baseline's first visit was 306 s in section 2). So read the ratios and not the times. The hot loops spread most: in the single runs they are 2.7 to 3.7 times faster.
- **From site to site it is very different:** 1.4 to 20 times on a first visit, half of the sites 5.8 times or more, ten of the 99 at least 10 times.
- **In instructions, which the load of the machine does not change:** 1,805,451 million for the baseline, 578,735 million after steps 1 to 3 and 364,096 million now, on a first visit to all 99 sites, one counted run each. That is 3.1 and 5.0 times fewer.
- The files are `distance-20261224.tsv` and, for the instructions, `distance-20261224-counted.tsv`: `before`, `late` and `now` are the three builds.

### Real pages in the browser, 26 December 2026

The benchmark runs scripts without a page. This looks at the page: where does the processor time of the script threads go on target sites, while they load and while somebody uses them?

**How.** `servoshell`, release build of `dev` at `9874f6cf38`, once with each engine, without a window, content processes on. 16 sites: ten that worked (1, 7, 10, 13, 17, 31, 41, 42, 43, 50), and the seven where Boa was usable more than a second later than SpiderMonkey in the second run of [the 50 sites](../measurements/boa-sites.md) (12, 13, 21, 23, 26, 40, 44). Each is loaded and then used for about a minute: scrolling, a menu, typing into the search field. `pages/pages.py` drives it, `pages/sampler.py` takes a sample of the stack 199 times for each second of processor time, `pages/report.py` adds up. **One visit with each engine**, on a machine that did other work, and the pages differ from visit to visit: read the large differences only. **The machine:** AMD Ryzen 7 5800X (8 cores, 16 threads), Debian 13, Linux 7.0.14. The recorded calls of `indexOf`, the loops over pixels below and the rounds for `further-prototypes` ("Tried and not merged") ran on the same one. Positions 17 and 41 show little more than a notice. Position 26 stopped answering on Boa during the use, so its use is cut short.

Seconds of processor time of the script threads, all 16 sites:

| Kind of work | Load, Boa | Load, SpiderMonkey | Use, Boa | Use, SpiderMonkey |
| --- | ---: | ---: | ---: | ---: |
| JavaScript, with parsing, collector and bindings | 50.5 | 20.1 | 155.6 | 25.7 |
| Layout and style | 12.8 | 11.7 | 113.5 | 109.3 |
| DOM, messages, HTML parser | 4.7 | 5.7 | 25.7 | 32.9 |
| **All** | **68.0** | **37.5** | **295.3** | **167.8** |

The parts of JavaScript on Boa, in seconds: in load the interpreter 29.7, collector 6.5, parser 5.7, scopes 3.1, the rest 5.5; in use the interpreter 117.7, collector 20.6, the rest 17.3. On SpiderMonkey the samples that fell in the engine without a name that says so are counted as JavaScript. The table by site is `pages-20261226.tsv`.

The three largest things, with what mending each gives:

1. **The search for a text in a text: 40 s, all on position 50.** The page makes about 515,000 calls of `indexOf`, and Boa compared the whole text searched for at every place. The page stood still for a minute. Mended in the fork (`text-search`, fork pull request 141): the recorded calls take 1.7 to 1.8 s, 42.4 to 43.1 s before.
2. **Layout and painting lists, on both engines alike: 113 s of the use.** On most sites this is the largest part of the use. The two engines are alike in the sum (113.5 and 109.3 s) and not on each site: position 1 has 7.0 s on Boa and 0.4 s on SpiderMonkey, position 12 has 14.1 and 24.5 s. It has nothing to do with Boa, and is issue [#1925](https://github.com/preck-dev/project-sisu/issues/1925).
3. **The interpreter and the collector on the sites where Boa is late: 12, 13, 23, 26, 40.** In the load of the seven sites JavaScript takes 40.0 s on Boa and 16.9 s on SpiderMonkey. (Position 40 is slower in its use only, 18.7 and 5.0 s; in its load JavaScript takes 2.2 s on Boa and 3.2 s on SpiderMonkey.) No single function stands out: the loop of the machine is the largest, at 15 % of the load on position 12. The collector takes 9 % of the load of all 16 sites and up to 15 % of the use (position 12), and it always goes over the whole heap. A collector that looks at new objects first came next (section 5, "The collector looks at new objects first").

#### The interpreter's three largest costs

The seven sites where Boa was late (12, 13, 21, 23, 26, 40, 44), from the samples above. Each sample goes to the innermost opcode or call, so a script that is called does not count for its caller. The gains are estimates from reading the code, made before anything was tried.

| | Load | Use | What would help | Estimate, of the script time | Tried since |
| --- | ---: | ---: | --- | ---: | --- |
| **The loop itself** | 16.1 % | 15.0 % | Frequent pairs of opcodes as one; the frame, the code and the registers not looked up again after each handler | 2 to 3 % | No |
| **Reads and writes of properties** | 11.4 % | 13.2 % | Inline caches that compare an address without a weak handle and a borrow flag; a small shared table for computed keys | 1 to 2 % | Two other rules of the caches, no gain of 1 % shown ("Reads and writes of properties: two rules of the inline caches, not merged") |
| **Calls and returns** | 8.1 % | 8.2 % | A plain function is entered from the loop: no copies of realm, script and environments for the frame | 2 to 4 % | Cheaper frames and arguments, below 1 % ("Calls and returns, step by step") |

- **The loop:** of its own time in load, choosing the next opcode is 28 %, going to a handler and coming back 14 %, and the rest is the work of the opcodes (`Move` 12 %, `GetName` 9 %). On position 26 the loop is 32.5 % of the load.
- **The estimates were too high** where something was tried, here and with `simple-opcodes-2` (5 % estimated, 0.3 % found). So the 2 to 3 % for the loop needs a trial on a page before it is built.
- **The collector was larger than any of the three** (12.8 % in load, 19.3 % in use), and came first for that reason (section 5, "The collector looks at new objects first").

#### Loops over pixels

The slow WebGL conformance tests of issue #1893 stand in the interpreter, in loops over the bytes of a picture. [`pixels.js`](../measurements/boa-speed/pixels.js) has four such loops, beside the six kernels and apart from their total. In the browser, 512 x 512, three rounds in turn, milliseconds, lowest and highest:

| Loop | Boa before | Boa with `typed-elements` | SpiderMonkey without compilers |
| --- | ---: | ---: | ---: |
| `check`: compare with a colour | 342 to 366 | 244 to 276 | 167 to 196 |
| `grey` | 649 to 1,013 | 171 to 192 | 255 to 315 |
| `blur` | 197 to 305 | 48 to 67 | 83 to 137 |
| `histogram` | 1,435 to 1,532 | 218 to 275 | 285 to 457 |
| all four | 2,623 to 3,187 | 699 to 800 | 841 to 1,076 |

- **About 4 times as fast**, and the four together now take less than in SpiderMonkey's interpreter. The change is fork pull request 148, merged on 26 December 2026: elements are read and written within the loop of the machine, with the bounds checked at each access.
- **SpiderMonkey with its compilers takes 12 to 17 ms.** No interpreter comes near that.
- **The WebGL tests gain little.** Their loop is `check`: it calls `Math.abs` for each byte, and the call is most of it. `multisample-corruption` will still not end within its time.

#### Four sites that are much later on Boa (issue 1991), 27 December 2026

Positions 36, 88, 95 and 100 took much longer until usable in the third run over 100 sites. [`sites-1991.js`](../measurements/boa-speed/sites-1991.js) holds the causes as small scripts.

**The four again**, five visits of each on each engine, in the browser built from `dev` with the young collections (pull request 2049) and the fork at `ed08f584`, which has fork pull request 166. Seconds until usable, the median of five. The machine of 32 processors was not quite quiet: a load average of 9.8 in the mean over the visits, at most 23.

| Position | SpiderMonkey | Boa | Boa / SpiderMonkey |
| --- | ---: | ---: | ---: |
| 36 | 7.2 | 19.6 | 2.7 |
| 88 (see below) | 0.5 | 2.2 | 4.4 |
| 95 | 10.4 | 14.7 | 1.4 |
| 100 | 6.0 | 19.2 | 3.2 |

**Position 88 has two kinds of visit, and 4.4 holds for one only.**

- **With an empty first page before the site:** SpiderMonkey was usable after 7.8 s in one visit and never in the other; Boa after 6.6 and 7.4 s. Boa was not later.
- **Without it:** SpiderMonkey 0.5 s three times; Boa 1.7, 2.1 and 2.2 s.

So SpiderMonkey's 0.5 in the table is not a median of five: one of its five visits never became usable.

**Where the time goes on Boa.** One visit of each, with a sampler in Boa that is not kept, on `dev` at `2053890563`, which did not have the young collections yet. The machine was very busy, and 36, 95 and 100 did not become usable in these visits: their shares are of the first minute.

- **95:** a loop with one large `switch` over numbers is the largest cost of its own, 23%. Boa compared the value with one case after the other. Script `machine`, and `tags` for a small `switch`. Mended in the fork (`switch-table`, fork pull request 166): a `switch` whose cases are numbers jumps by a table.
- **36:** no function takes a tenth. Which cause is the largest depends on what is measured:
  - In this profile, CSS that a CSS-in-JS library compiles while the page runs: its tokenizer, hash and serializer together are about 12% of the samples of the script threads. Script `css`; the script that builds CSS is issue [#2071](https://github.com/preck-dev/project-sisu/issues/2071). There is no single thing to mend in it: it is the loop of the machine and calls.
  - The collector has 6.3% of the samples of this profile in the first minute and 13.5% in the whole visit.
  - With the young collections, over the load and a minute of use, the collector had 36.8% of the processor time of scripts (above, "The collector looks at new objects first"). That is far more than the CSS. Script `churn`; issues [#1942](https://github.com/preck-dev/project-sisu/issues/1942) and [#2013](https://github.com/preck-dev/project-sisu/issues/2013).
- **88: the cause of the 4.4 is not known.** The profiled visit is of the first kind (empty page first, usable after 43.9 s), in which Boa was not later. Two things in it take over a tenth:
  - A consent banner notes a choice for each of many vendors. For each it calls `findIndex` on a growing list of texts, with a function that makes the text anew up to twice and calls `includes`: the time grows with the square of the number of vendors. These calls, from 20 s on, take about 30% of the samples of the script threads. Script `consent`; issue [#2082](https://github.com/preck-dev/project-sisu/issues/2082).
  - A script that looks like a check for a human is on the stack in 19% of the samples until usable; issue [#2079](https://github.com/preck-dev/project-sisu/issues/2079).
- **100:** React, spread over many functions. The largest single part is the collector, 14.7% of the samples. Script `churn`; the collector is issues [#1942](https://github.com/preck-dev/project-sisu/issues/1942) and [#2013](https://github.com/preck-dev/project-sisu/issues/2013).

**The small scripts**, with Boa built without `trace` as the browser has it (`boa_cli` has `trace`, which leaves out the loop that the browser uses). `before` is the fork at `7d4a2199`, without the table, and `after` at `97096dd49a`, the pin of `dev`. Milliseconds, the best of five, on a machine of GitHub with 4 processors:

| Script | Boa before | Boa after | SpiderMonkey without compilers | SpiderMonkey |
| --- | ---: | ---: | ---: | ---: |
| `css` | 79 | 79 | 21 | 1 |
| `machine` | 234 | 28 | 22 | 6 |
| `tags` | 118 | 99 | 31 | 1 |
| `churn` | 409 | 397 | 56 | 3 |
| `consent` | 495 | 487 | 89 | 10 |

SpiderMonkey's compilers may remove the objects of `churn` altogether, so its 3 ms says little about its collector.

### Reads and writes of properties: two rules of the inline caches, not merged

Issue 1983, 26 December 2026. On the seven sites where Boa is late, reads and writes of properties take 11 to 13% of the script time. **Two rules that mend the two largest causes of misses were written and measured. Neither shows a gain of 1% on the sites, so neither is merged.** The fork's branch `topic/property-costs` keeps both.

**What the caches answer**, counted in the browser on positions 12, 13 and 23, one visit each, with the fork as it was before the rules. It is 65.5 million reads and writes of a named property (the `length` of an array or a text is not among them). The caches answer 89.5% of them (88.1, 94.4 and 83.9% on the three sites). The 6.9 million others, each counted once:

| Why the cache has no answer | Millions | Positions 12, 13, 23 |
| --- | ---: | --- |
| the write adds a property | 2.48 | 1.97, 0.06, 0.45 |
| the property is further up the prototypes than the first | 1.68 | 0.79, 0.49, 0.40 |
| more than four shapes at one place | 1.45 | 0.57, 0.09, 0.78 |
| an object that does not look names up by its shape (the browser's own, a proxy and others) | 0.60 | 0.05, 0.53, 0.03 |
| a read of a name that no object of the chain has | 0.40 | 0.22, 0.07, 0.10 |
| the first time at this place, or a new shape | 0.17 | 0.06, 0.03, 0.08 |
| an object with a shape of its own (a dictionary) | 0.09 | 0.00, 0.00, 0.08 |
| an accessor | 0.01 | 0.01, 0.00, 0.00 |

**The two rules.** `further-prototypes`: an entry for a property up to eight prototypes up. `cached-additions`: an entry for a write that adds a property. Three builds, each with the ones before it: `before` is the fork at `14d84292`, `further` has the first rule (and the `length` of typed arrays, which is on the same branch), `after` has both. Counted again with `further`, the first rule mends its cause: on position 12 the reads that miss for a property further up fall from 3.0% of all reads to 0.3%.

**Hot loops**, 30 runs of each in turns, milliseconds, median:

| Loop | before | further | after |
| --- | ---: | ---: | ---: |
| `fib` | 114 | 106 | 114.5 |
| `sieve` | 555 | 559.5 | 559.5 |
| `objects` | 1,307.5 | 1,334 | **1,013** |
| `arrays` | 692.5 | 657.5 | 682 |
| `strings` | 226 | 242.5 | 235 |
| `json` | 774.5 | 778 | 775.5 |
| all six | 3,717 | 3,725.5 | 3,399 |

**The scripts of the three sites** without a page, first visit, seven runs: 1,467, 1,464 and 1,470 ms of processor time, and 6,050, 6,066 and 6,086 million instructions (one counted run). No gain. Position 12 is nearly all of this sum; the recording of position 13 runs for less than a millisecond.

**The three sites in the browser**, five rounds in turns, processor time of the script threads against `before` in the same round, median (smallest to largest):

| | further | after |
| --- | ---: | ---: |
| until loaded | +0.3% (-1.8 to +35.4) | -1.9% (-6.0 to +4.1) |
| the whole visit, loading and a minute of use | -3.4% (-7.1 to +7.0) | -3.0% (-8.0 to +6.8) |

**The browser cannot tell 1% here: its visits differ by several percent**, so these rows neither show a gain nor rule out a small one. What decides is the scripts, which show none, and an estimate for the writes: `objects` makes 1.8 million additions and saves 295 ms, about 0.16 microseconds each. All 2.48 million additions that were counted would save 0.4 s. The 70 s of the script threads in the counted visits hold about 54 s of JavaScript, with the shares of another visit (`pages-20261226.tsv`, load and use: 74, 78 and 88% on positions 12, 13 and 23). So this is **about 0.75% of the script time of the three sites, and about 1.2% on position 12 alone** (0.32 s of 27 s), whose recorded scripts show no gain. It is an estimate and not a limit: it takes each addition to become a hit, but one hit may save more behind a longer chain of prototypes than the two of `objects`. No such estimate was made for the properties further up: no loop shows what one hit saves.

With both rules Boa's unit tests passed, Test262 passed the same 45,158 tests before and after, and the collector's stress mode (a collection at every allocation) found nothing in the tests of `preck-js` with the first form of the second rule. The final form, which also adds where a writable property of that name stands further up, did not have that run: it has only its own test with a collection at every allocation (`additions_under_a_collection_at_every_allocation`). Each of the second rule's checks that was taken out in turn made a test fail.

The files are `properties-kernels.tsv`, `properties-scripts.tsv`, `properties-visits.tsv` and `properties-load.tsv`. The counts came from a build of the fork with counters, which is not kept.

### The script of a human check (issue 2019), 27 December 2026

On three target sites the page is, or was, a human check whose script kept Boa busy for 12 to 27 s before the picture (positions 38, 57 and 64). At position 82 the page answered late after the picture.

**How.** The tools of "Real pages in the browser" above, on the same machine: a release build of `dev` at `0f8a8051c`, one visit with each engine, loaded and then used for about a minute. A second build notes the running JavaScript function every two milliseconds. The script itself is not in the repository, nor what it is called.

Seconds of processor time of the script threads:

| Position | What | Boa | SpiderMonkey | Boa: interpreter | collector | parser and scopes |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 57 | whole visit | 71.1 | 4.1 | 67 % | 26 % | 2 % |
| 64 | whole visit | 43.5 | 3.2 | 66 % | 24 % | 5 % |
| 82 | the three to four seconds after the consent dialogue is closed | 3.8 to 4.5 | 1.1 | 34 to 36 % | 15 % | 17 to 19 % |

"Collector" holds the counting of handles too, about half of it at 57 and 64.

- **57 and 64, the check.** No function of the script is over a tenth at 57 (the largest has 9.8 %); at 64 one has 10 %, and the script's nameless functions 23 % together. What they share is the way they are written. Every number is a sum in parentheses, `7 ^ (5 ^ (3 | 0))`, also the cases of a `switch`. Calls go through small functions that pick one of several equal ways by such a number. The order of the steps stands in a text that a `switch` reads letter by letter. **Boa's optimiser stopped at parentheses, so it computed all these numbers again on every pass.**
- **82, after the picture.** Closing the consent dialogue lets the page load the scripts that waited for it. They are parsed, compiled and run in one go, and an answer waits for the script that is running. The time is spread out: no function of the page or of the engine has a tenth of it by itself. Two kinds of work are over a tenth beside the interpreter: parsing with the scopes, and the collector.
- **38.** The site showed no check to this machine, so its script is not in the profile. It did show one to the machine of the visits below. The page's own time goes to a cookie library that looks through a list of companies again and again, spread over many small functions.

**The small script.** [`obfuscated.py`](../measurements/boa-speed/obfuscated.py) writes three functions of our own the way an obfuscator leaves them ("hidden"), and the same with plain numbers. A shared and loaded Linux machine with an Intel Xeon Platinum 8581C (a load of 24 to 35 on 32 cores). Boa's engine is in a small program built without the feature `trace`, so with the short loop that the browser runs, and with the optimiser on; before at `3c8099a5` of the fork. Milliseconds, the best of five in each of five rounds in turn, median (lowest to highest):

| Function | Boa before | Boa with `fold-parentheses` | SpiderMonkey, interpreter only | SpiderMonkey |
| --- | ---: | ---: | ---: | ---: |
| Calls through a `switch`, hidden | 111 (107 to 121) | 86 (81 to 98) | 91 (87 to 96) | 1 (1 to 2) |
| the same, plain | 88 (83 to 94) | 94 (84 to 122) | 59 (57 to 63) | 0 |
| Steps through a `switch`, hidden | 191 (183 to 200) | 135 (118 to 185) | 152 (144 to 158) | 2 (1 to 2) |
| the same, plain | 126 (123 to 136) | 132 (126 to 185) | 49 (45 to 63) | 2 |
| Masks and shifts, hidden | 68 (65 to 74) | 26 (22 to 33) | 84 (80 to 87) | 1 (0 to 1) |
| the same, plain | 24 (23 to 27) | 27 (22 to 34) | 29 (27 to 34) | 0 |

SpiderMonkey is the nightly shell of that day. Every round is in [`human-check-bench.tsv`](../measurements/boa-speed/human-check-bench.tsv). The mend does not touch the plain rows; that they differ too, and single rounds by up to half, is most likely other work on the machine.

**The mend** is fork pull request 165 (`fold-parentheses`), in the browser since 27 December 2026 (pull request 2068). A constant is computed through parentheses, once, when the script is compiled. The hidden form now takes the time of the plain one. Test262 with the optimiser on: 45,157 tests passed before and 45,158 after, none newly failing. An older fault of the optimiser, `x ** 2` for a BigInt or an object, now also reaches `x ** (2)`: issue [#2044](https://github.com/preck-dev/project-sisu/issues/2044).

**On the sites the mend shows no clear gain.** Five visits with each build in turn on one shared machine, built as released: Boa at the pin `2eae9432` ("before"), the same with `fold-parentheses` and `switch-table` (fork pull request 166) together, and SpiderMonkey. So the two changes are not told apart, and the collector that looks at new objects first is in neither. Positions 38, 57 and 64 ended at the check itself; nobody ticked its box.

The probe asks for a picture again and again for 45 s; a picture that is not there after ten seconds counts as failed. The first picture depends on whether it is asked for before the check's script begins, so it says little at 38, 57 and 64. The second table is the better measure: the end of the first good picture after which none failed or took over two seconds. Seconds from the start of the load, median (lowest to highest); "none" is a visit without such a picture and counts as the highest:

| First picture: position | Boa before | Boa with both changes | SpiderMonkey |
| ---: | ---: | ---: | ---: |
| 38 | 3.3 (2.7 to 31.3) | 4.7 (2.7 to 17.2) | 3.0 (1.8 to 3.8) |
| 57 | 3.1 (3.0 to none, in 1 of 5) | 22.3 (2.9 to 29.6) | 2.5 (1.8 to 2.8) |
| 64 | 7.6 (2.9 to 27.7) | 3.7 (2.4 to 24.4) | 2.8 (1.9 to 5.3) |
| 82 | 6.2 (5.9 to 9.1) | 6.5 (5.8 to 8.8) | 5.9 (5.3 to 8.3) |

| Picture without a later stall: position | Boa before | Boa with both changes | SpiderMonkey |
| ---: | ---: | ---: | ---: |
| 38 | 31.3 (26.7 to none, in 1 of 5) | 30.9 (26.2 to 50.8) | 3.0 (1.8 to 3.8) |
| 57 | 34.1 (31.6 to none, in 2 of 5) | 32.4 (27.8 to 50.3) | 2.5 (1.8 to 6.4) |
| 64 | 34.0 (28.8 to 51.3) | 35.0 (28.1 to 46.8) | 2.8 (1.9 to 5.3) |
| 82 | 6.2 (5.9 to 9.1) | 6.5 (5.8 to 8.8) | 5.9 (5.3 to 43.2) |

The check keeps Boa busy for about half a minute, before and after; SpiderMonkey is through in about three seconds. The medians of the two builds of Boa differ by less than 2 s, in both directions, and single visits with one build by 20 s and more. The machine was heavily loaded in the first round (a load of 72 on 32 cores at the start, 14 at the end), and Boa's slowest visits are from the first two rounds. A gain of a few seconds could hide in this.

At position 82 the longest of the ten answers after the consent dialogue took 0.3 s before (0.2 to 2.6), 0.2 s after (0.1 to 2.1), and 0.0 s on SpiderMonkey (up to 1.0). The five seconds that the issue names did not come again, before the mend either.

Every visit is in [`human-check-visits.tsv`](../measurements/boa-speed/human-check-visits.tsv).

**What is left, and where it stands:**

- The wait of about half a minute at positions 38, 57 and 64: the next section (issue [#2079](https://github.com/preck-dev/project-sisu/issues/2079)).
- The collector, 15 to 26 %: issue [#1942](https://github.com/preck-dev/project-sisu/issues/1942), a collector that looks at new objects first. It is in the browser now; the next section has the check with it.
- Parsing and scopes, 17 to 19 % at position 82: issue [#561](https://github.com/preck-dev/project-sisu/issues/561), whose steps are in this document.
- The interpreter's own work on plain numbers, calls and environments. Calls were looked at in issue 1961 (below); the slowest sites are issue [#1991](https://github.com/preck-dev/project-sisu/issues/1991).

**Two traps for the next measurement.** Boa's command line is built with the feature `trace`, which leaves out the short loop that the browser runs for simple opcodes (`Context::run_simple`). The small script above was timed without `trace`. The 14 scripts of "The collector looks at new objects first" were timed with it, so their milliseconds are those of the command line, not of the browser: what a change gains there may be a different share in the browser. Without it the gain is about half (the second table there). The profiles and the visits to sites are of the browser itself and are not touched by this.

And Boa's command line and its Test262 runner leave the optimiser off unless they are given `-O`; the browser has it on. The first run of the small script was without it and showed no gain.

### The same check again, down to what stays (issue 2079), 27 December 2026

The check of positions 38, 57 and 64, on `dev` with the constants, the table and the collector of the last sections in it. **It still keeps Boa busy for 24 to 25 s. Two topics of the fork take 12 and 21 % off its processor time. No interpreter gets near SpiderMonkey with its compilers here; against SpiderMonkey without them, which is what the gate asks for, Boa needs 1.2 to 1.4 times as long, and about 1.1 times with the two topics.**

**Five visits with each engine, the machine quiet** (Intel Xeon Platinum 8581C, 32 cores, a load of 8 at the start and 1 at the end). Seconds to the first picture after which none stalled, median (lowest to highest):

| Position | Boa, `dev` at `6903570f2` | with `known-constants` | SpiderMonkey |
| ---: | ---: | ---: | ---: |
| 38 | 25.2 (23.4 to 27.4) | 21.2 (20.4 to 27.6) | 2.0 (1.7 to 3.6) |
| 57 | 23.9 (21.8 to 28.0) | 21.7 (21.3 to 25.0) | 3.0 (2.0 to 3.4) |
| 64 | 24.9 (19.9 to 26.0) | 22.4 (19.4 to 27.1) | 2.5 (2.4 to 3.1) |

Before the last sections it was 31 to 34 s, in another run on a loaded machine. Fork pull request 172 (variables beside an `eval`) had one visit to each position at the end of that run: 28.8, 27.9 and 26.2 s. Nothing suggests that it helps, and it cannot help much: the check's own scripts hold no direct `eval`, `Function` or `with`. `eval` runs in a small worker (0.04 s) and, at 64, on large texts that come from outside.

**Processor time of one check** is the steadier measure. Five visits with each build in turn on another, shared machine (AMD Ryzen 7 5800X, 16 threads, a load of 3 to 11); `dev` at `ced7bf9d4`, which has 172 in it. The build with both topics also holds the change under "Tried and left out", which shows no gain by itself. At 57 the page often runs the check twice; this is the first one. Seconds, median (lowest to highest):

| Position | Boa, `dev` | with both topics | SpiderMonkey without compilers (three visits, earlier) | SpiderMonkey (five visits, earlier) |
| ---: | ---: | ---: | ---: | ---: |
| 57 | 22.1 (19.6 to 24.2) | 19.4 (16.5 to 21.4) | 18.3 (15.5 to 19.9) | 2.8 (2.0 to 6.7) |
| 64 | 23.9 (23.0 to 25.4) | 18.9 (17.2 to 20.4) | 17.5 (17.0 to 19.6) | 3.0 (2.0 to 3.4) |

At 64 the steady picture comes after 18.5 s (14.1 to 21.3) in place of 24.2 (22.1 to 25.1). Position 38 shows no check to this machine. An earlier run there, `known-constants` alone, showed no gain in processor time (24.4 to 24.1 and 23.5 to 24.4 s): the few percent of that topic are smaller than what single visits differ by.

**Where the time goes.** Samples of the script threads, one visit to 57 and one to 64 with each build, share of all samples:

| Part | `dev` at `6903570f2` | with both topics |
| --- | ---: | ---: |
| The interpreter's loop itself | 33 % | 33 % |
| in it: copies from register to register (`Move`) | 8.5 % | 2.6 % |
| in it: from one opcode to the next | 6.7 % | 6.8 % |
| Looking up captured variables (`unchanged_binding`) | 5.3 % | 3.1 % |
| The collector | 11 % | 10 % |
| Calls and returns | 11 % | not divided again |
| Parsing and scopes | 3 % | 6 % |

**What was mended,** both in the fork:

- **`known-constants` (pull request 179).** The script hides its numbers as `5 ^ k`, with `k` a `const` at the start of the outermost function and its value as `(a => a).length + 7`: at about 7,400 places, each looked up at run time. The compiler now knows such a `const`. A small page of the same shape went from 62 to 14 ms.
- **`straight-into-variables` (pull request 180).** `x = a ^ b` computed into a new register and copied it into that of `x`. Now it computes straight into it, unless the old value can still be read.

**Tried and left out:** before each `eval` the browser makes Rust strings of the text for the content security policy and Trusted Types, one character after the other. In the profile of one build that was 6 to 7 % of the samples. Converting whole pieces takes the work away, but on `dev` at `ced7bf9d4` the visits show no gain (57: 23.4 s, 64: 24.1 s), and the profile there has only about 0.2 s of it.

**What stays.** The loop, the calls and the collector are over a tenth each, together a little more than half. Were all three free, which they cannot be, some 9 s of the 19 would stay, about three times SpiderMonkey with its compilers. The gate ([`boa-swap/gate.md`](boa-swap/gate.md), issue [#2069](https://github.com/preck-dev/project-sisu/issues/2069)) asks for 1.5 times SpiderMonkey *without* them; the check is inside that. A person still waits about 20 s where they waited 2 to 3. Only a compiler would change that, and Boa has none.

Every visit is in [`human-check-visits-2.tsv`](../measurements/boa-speed/human-check-visits-2.tsv).

### Members found further up the prototypes, without a walk (issue 2130), 27 December 2026

An element of a page has most of its methods and accessors two to five prototypes up (`Element`, `Node`, `EventTarget`), and our inline caches stop at the first prototype, so each such read is searched for by hash. **A cache for these places was written and measured. No target site gains the 3% of script time that was set as the limit, so it is not merged.** The fork's branch `topic/cached-further-up` keeps it, to be measured again together with other changes of the inline caches.

**How far up.** A build that counts every read by name from an object that has `addEventListener`, itself or on its prototypes; one load of each of three target sites, one script thread in each row, counted to the last full thousand reads. "Up" is the number of prototypes between the object and the one that has the member.

| Site and thread | Reads | Own | 1 up | 2 up | 3 up | 4 up | 5 or more up | Not found |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 26 | 49,000 | 0.1% | 12.1% | 2.2% | 35.3% | 46.3% | 3.0% | 1.1% |
| 57, first | 10,000 | 0.0% | 99.8% | 0.2% | 0.0% | 0.0% | 0.0% | 0.0% |
| 57, second | 1,000 | 0.0% | 14.6% | 14.1% | 24.2% | 47.1% | 0.0% | 0.0% |
| 64, first | 10,000 | 0.0% | 100.0% | 0.0% | 0.0% | 0.0% | 0.0% | 0.0% |
| 64, second | 2,000 | 0.0% | 10.3% | 10.9% | 29.0% | 49.7% | 0.2% | 0.0% |

**The cache.** Each object between the one that is read and the one that has the member gets a shape of its own with a note. When such a shape is replaced (a property is added or removed, a data property becomes an accessor, the prototype changes), a count of the thread goes up. An entry keeps the object that has the member and the count, so a hit does not walk the prototypes. A hit also compares the object's internal methods, and no entry is made if an object on the way finds names by other means than its shape, as a proxy does, or a typed array for a name like `NaN`.

**The sites.** `servoshell`, release builds of `dev` without a window, on the fork before the change (`73e486c6`) and with it (`330d9b78`), visited in turns on one Linux machine. Processor time of the script thread, in seconds, median; for positions 57 and 64, a check for a human, of its first busy stretch. Two series, one after the other, with the same two builds; the changes are from the medians before rounding:

| Position | 5 visits: before | after | change | 10 visits: before | after | change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 26 | 18.3 | 17.3 | -5.5% | 18.6 | 19.1 | +2.1% |
| 57 | 25.8 | 24.6 | -4.7% | 26.2 | 26.1 | -0.6% |
| 64 | 25.0 | 24.4 | -2.4% | 25.8 | 25.4 | -1.6% |
| 89 | 32.1 | 33.0 | +2.8% | 32.8 | 33.1 | +0.9% |

**The first series looked like a gain on two sites, and the second does not repeat it.** Visits of one build differ by more than 3%, so read a single series of five with care. These times alone cannot show or rule out a gain of 1%, but the count above says more. On 26 about 42,500 of the counted reads are two or more prototypes up, in about 18 s of script time. Even if the cache saved 1 µs on each (assumed, not measured), that is 0.04 s, or 0.2%; on 57 and 64 the reads are far fewer. **So reads of DOM members cannot bring 1% here.** The count has limits: one load of each site, and no writes, no `o[key]` and no plain objects. Instructions were not counted, and the 14 scripts, which have no DOM, were not run with this form. The visits are in [`further-up-visits.tsv`](../measurements/boa-speed/further-up-visits.tsv).

**Correctness.** With `preck-0.22` at `b66d35d5` merged in (`e42dfaef`), the tests of `boa_engine` and `boa_gc` pass and Clippy of `boa_engine` is clean. Test262 with `-O`, run before that merge and the last check on the way (`65996ee6` against `4531a822`), gave the same counts with and without the change: 44,973 passed, 7,128 failed, no panic. There are no tests with objects of the DOM, since the change is not in the browser.

### Adding a property is cached: small loops up to 3.4 times as fast, no gain on the sites, not merged

Issue 2132, 27 December 2026. In a loop that makes, reads and writes small objects, 28.8% of the time was in adding properties ([weighed-again.md](boa-machine-code/weighed-again.md), section 2). An inline cache for such writes, and object literals that start with their last shape, were written and measured. **None of the target sites 26, 57, 64 and 89 gains the 3% of script time that was set before, so it is not merged.** The fork's branch `topic/added-properties` (`57cf38f0`) keeps it (merged since, after [a measurement at other sites](#added-properties-and-members-further-up-measured-at-positions-14-and-100-the-first-is-merged-29-december-2026)). `cached-additions` (above) was an earlier form of the same idea, measured on other sites.

**What it does.** An entry leads from the shape before the write to the shape after it. It is made only if no object further up can have a say (a setter, a read-only property, a proxy, an object of the browser that answers for itself). When an object that serves as a prototype changes, the objects further up are looked at again. Whether the object may be extended is asked at each write. A literal with fixed names takes its last shape at once and only fills in the values.

**Small scripts**, 100,000 rounds each, `once` 5,000 (`added-properties.py` writes them): median of seven runs in turns on a runner of GitHub, and one run counted with Callgrind. Built with the settings of the release and without the feature `trace`; the fork at `4531a822` against `dfab2bdb`, a first form of the branch.

| Script | Before, ms | After, ms | Before, million instructions | After |
| --- | ---: | ---: | ---: | ---: |
| `literal10`: a literal with ten names | 55 | 16 | 1,001 | 296 |
| `constructor8`: a constructor that sets eight | 112 | 44 | 1,936 | 828 |
| `changing`: the prototype gets a new property each round | 217 | 95 | 3,270 | 1,689 |
| `literals`: a literal with four names | 28 | 13 | 486 | 221 |
| `objects`: the loop named above | 65 | 48 | 1,119 | 847 |
| `ownwrites`: only writes to properties that are there | 8 | 5 | 172 | 126 |
| `manykinds`: more shapes than a place has entries for | 41 | 38 | 692 | 613 |
| `ownparent`: each object has a prototype of its own | 172 | 168 | 1,991 | 1,933 |
| `once`: literals that run once | 43 | 43 | 431 | 424 |

**The four sites in the browser.** Eight visits with each build in turns, loading only, `visits.py` of [boa-machine-code/again](boa-machine-code/again/README.md), on a shared machine (Ryzen 7 5800X, 16 threads, Linux). Processor time of the script threads and workers in seconds; the fork at `4531a822` against `93c63722`:

| Position | Before, median | After, median | After / before | Each round's ratio: median (smallest to largest) | Where that median lies, 95% |
| --- | ---: | ---: | ---: | ---: | ---: |
| 26 | 15.66 | 15.83 | 1.010 | 1.033 (0.93 to 1.29) | 1.00 to 1.16 |
| 57 | 43.26 | 43.61 | 1.008 | 1.006 (0.94 to 1.13) | 0.95 to 1.09 |
| 64 | 24.22 | 24.49 | 1.011 | 1.053 (0.89 to 1.25) | 0.96 to 1.11 |
| 89 (six rounds) | 27.60 | 27.95 | 1.012 | 0.995 (0.93 to 1.08) | 0.96 to 1.04 |

- **No site shows a gain, but the visits are too rough to rule out 3% on 57, 64 and 89.** The last column draws the rounds again 20,000 times. On 26 a gain of 3% lies outside it, and the rounds lean towards a small loss.
- Position 89 is without its first two rounds: the page did not start its check there, with either build (5.1 to 5.2 s). With them its medians are 26.36 and 27.18 s.
- The later build also has the mend for proxies (issue 2139), which is merged on its own. The two cannot be told apart here.
- Why so little: not measured. The additions on these four sites were not counted. On positions 12, 13 and 23 they were, and the estimate was 0.75% (above).

**Correctness.** The engine's tests, Clippy and all 21 mutants (each check taken out in turn makes a test fail) are clean on `57cf38f0`. Of 1,000 random programs run on `a90f64a3`, an earlier commit of the branch, all give V8's values, apart from how deep an endless recursion goes. Test262 with the optimiser on passed the same 44,973 tests before and after, on `93c63722`; it was not run again after the last merges. **The random programs also found a wrong value that the engine had before:** a proxy shared the shape of `{}`, so an inline cache answered for it without asking its handler. That is mended and merged (fork pull request 185).

**When to take it up again:** a page that spends its time in making small objects, or a compiler, for which such an entry is one comparison and one write. Before a merge the branch needs the newest `preck-0.22` and Test262 again.

The files are `added-properties-scripts.tsv` and `added-properties-visits.tsv`.

### Added properties and members further up, measured at positions 14 and 100: the first is merged, 29 December 2026

Issue 2298. The two caches that were not merged ([added properties](#adding-a-property-is-cached-small-loops-up-to-34-times-as-fast-no-gain-on-the-sites-not-merged), issue 2132; members further up the prototypes, issue 2130) had been measured on sites where few accesses are of their kind.

**Why no cache answers.** One replayed visit, loading only, with a build that counts, millions of accesses:

| Position | All | Added property | Computed key | First time at its place | Too many shapes | A dictionary object | Another shape, cache not full |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 14 | 11.2 | 5.0 | 5.2 | 0.5 | 0.2 | 0.1 | 0.2 |
| 100 | 7.2 | 4.6 | 0.9 | 0.8 | 0.5 | 0.2 | 0.1 |
| 28 | 8.1 | 0.5 | 0.0 | 7.4 | 0.1 | 0.1 | 0.0 |
| 26 | 7.0 | 0.5 | 6.4 | 0.1 | 0.0 | 0.0 | 0.0 |

"First time" is a place whose cache is empty. At 28 nearly all of them are reads of a member further up the prototypes: nothing is cached for them, so the cache stays empty.

**Replays.** The fork at `0ed6a42e` against the same with `topic/added-properties` merged in, and with `topic/cached-further-up` merged in; release builds of servoshell, the builds in turns, medians of the script threads. Each change is compared with `before` in the rounds that have both (one round is left out, in which other replays ran beside these). Shared machine, load 3 to 17.

| Position | Change | Rounds | Instructions, billion | | Time, s | |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 100 | added properties | 7 | 96.4 to 92.9 | -3.6% | 19.65 to 19.83 | +0.9% |
| 14 | added properties | 7 | 220.7 to 222.6 | +0.9% | 22.38 to 21.98 | -1.8% |
| 26 | added properties | 6 | 103.1 to 102.7 | -0.4% | 10.02 to 9.48 | -5.4% |
| 28 | added properties | 6 | 127.0 to 126.6 | -0.4% | 15.14 to 15.08 | -0.4% |
| 100 | further up | 4 | 96.9 to 96.2 | -0.8% | 19.15 to 18.32 | -4.3% |
| 14 | further up | 4 | 220.4 to 223.7 | +1.5% | 22.31 to 22.13 | -0.8% |
| 26 | further up | 3 | 103.3 to 102.7 | -0.5% | 9.86 to 9.24 | -6.3% |
| 28 | further up | 3 | 127.6 to 126.4 | -1.0% | 14.63 to 16.02 | +9.5% |

- **Added properties:** 3.6% fewer instructions at 100, where each round with the change is below each round without it (90.8 to 93.1 against 94.8 to 97.2). At 14 the instructions of one build differ by up to 7% between rounds, so nothing is shown there. **No time difference is shown at any of the four:** two runs of one build differ by more than the medians do.
- **Members further up:** no position gains 3%. It stays out.

So added properties go into the fork (fork pull request 209, on `preck-0.22` at `d6a839a2`); in the browser since the pin to `52c01cd1` (29 December). Tests of the engine, the parser, the syntax tree, the runtime and the collector pass (2,927), Clippy of the engine is clean, five rules of the cache taken out in turn each make a test fail, and Test262 with `-O` passes the same 44,974 tests before and after. The figures above were measured on `0ed6a42e`, before the two topics that `preck-0.22` gained since.

**Not done:** computed keys, the largest kind at 14 and 26.

The rows are in `added-properties-late-sites.tsv`.

### Small arrays made by one opcode: loops up to 26% shorter; the opcode is merged, the storage inside the object is not

Issue 2133, 27 December 2026. In a loop that calls through small arrays, 28% of the time was in making and filling them ([weighed-again.md](boa-machine-code/weighed-again.md), section 2). Two changes were written and measured. **Visits showed the 3% of script time on a target site that the issue asks for with neither of them, so neither was merged at first.** With visits repeated without a network, the first, `small-arrays`, then took 2.9% off the instructions of position 57 and 4% off its time ([boa-speed-against-v8.md](boa-speed-against-v8.md), section 2). **It is merged** (fork pull request 186, `734588b1`), and the browser has it since the pin to `554f5a71` (28 December). The second is not merged; the fork keeps it as `topic/small-storage` (`e470a119`). The figures below are from before the merge.

**What one array of two to four elements needs today:** three blocks of memory. The object takes 104 bytes, its `length` 8, its elements 32. If the elements are of different kinds, as in `[1, {}]`, a fourth block of 48 bytes comes when they change from integers to values. The shape is shared by all arrays, and the collector's list takes no block for each object.

- **"Opcode":** a literal of one to four elements, without holes and spreads, is made by one opcode that gets all its elements at once. They take one block of just their size, also when they are mixed. No new `unsafe`.
- **"Inside":** two named properties are stored in the object itself, which stays 104 bytes large. So `length` needs no block, and neither do the `value` and `done` of an iterator's result. The object of `arguments` has more than two and gains nothing. One new `unsafe impl Trace`, which has had no second review, because it is not merged.

**Small loops** (`small-arrays.js`, 2,000,000 rounds, `entries` 200,000; the last row is `calls` of [`shapes.js`](boa-machine-code/again/shapes.js)): median of nine runs in turns, of five for `calls`; instructions with Callgrind, a tenth of the rounds, start of the engine included. Settings of the release, without the feature `trace`, on the fork at `4531a822`.

| Loop | Before, ms | Opcode | Opcode and inside | Instructions, opcode | Opcode and inside |
| --- | ---: | ---: | ---: | ---: | ---: |
| `four`: four integers | 418 | -17.0% | -26.3% | -22.0% | -28.7% |
| `mixed`: an integer and an object | 424 | -13.2% | -21.2% | -17.6% | -24.0% |
| `pair`: two integers | 348 | +1.4% | -1.7% | -12.3% | -20.2% |
| `box`: one function | 482 | -0.6% | -4.6% | -7.6% | -12.9% |
| `entries`: the entries of a `Map` | 1,364 | -0.4% | -4.1% | 0.0% | -3.8% |
| `argumentsStrict`: reads `arguments` | 689 | -1.9% | -2.0% | 0.0% | +1.8% |
| `five`: an object with five properties | 935 | +1.4% | +6.3% | 0.0% | +2.7% |
| `reads`: only reads of properties | 164 | +1.8% | +1.2% | 0.0% | +2.7% |
| `calls` | 44 | -2.3% | -9.1% | not counted | not counted |

The machine did other work. Times of loops whose instructions stay the same differ by up to 6%, so smaller differences in the times say nothing.

**With both changes, four other loops of `shapes.js` take longer** (medians of five runs): `loop` 37 ms in place of 35 (+5.7%; 37 in each run, against 34 to 35 before), `mixing` 14 in place of 13 (+7.7%), `sha256` 32 in place of 30 (+6.7%) and `steps` 51 in place of 50 (+2.0%). The other two take less: `decode` 67 in place of 69, `objects` 96 in place of 99. With the opcode alone the medians of the first four stay the same. These times are whole milliseconds and the instructions of these loops were not counted, so the cause is open.

**Which sites could gain.** Share of the samples in scripts, from a profile of one visit each. Giving the memory back is not in it:

| Position | Array literals | Arrays of built-ins, `arguments` and results of iterators |
| --- | ---: | ---: |
| 26 | 0.1% | 2.2% |
| 57 | 9.6% | 0.3% |
| 64 | 10.8% | 0.2% |
| 89 | 0.5% | 1.9% |

At 26 and 89 the two columns together are 2.3% and 2.4%. Giving the memory back comes on top, so the whole cost may reach 3%. But the changes take away only a part of it: some of the blocks go, the object itself stays. So a gain of 3% is out of reach there in practice, and they were not visited. At 57 and 64 a change has to take away about a third of what the literals cost.

**The two sites in the browser.** 15 visits with each build in turns, `visits.py` of [boa-machine-code/again](boa-machine-code/again/README.md), on a shared machine (Ryzen 7 5800X, 16 threads, Linux, a load of 2 to 10). Processor time of the first human check in seconds. The rule was written before the first visit: kept if the median of the rounds' ratios is 0.97 or less at 57 or 64, and the 90% range of that median ends below 1.

| Position | Build | Median, s | Each round's ratio: median (smallest to largest) | Where that median lies, 90% | Highest private memory, MB |
| --- | --- | ---: | ---: | ---: | ---: |
| 57 | before | 17.9 | | | 598 |
| 57 | opcode | 17.4 | 1.006 (0.84 to 1.20) | 0.93 to 1.01 | 601 |
| 57 | opcode and inside | 18.0 | 1.028 (0.71 to 1.24) | 0.96 to 1.04 | 598 |
| 64 | before | 18.0 | | | 398 |
| 64 | opcode | 17.4 | 0.975 (0.72 to 1.14) | 0.93 to 1.05 | 400 |
| 64 | opcode and inside | 18.4 | 1.002 (0.69 to 1.27) | 0.96 to 1.08 | 395 |

- **No gain shows, but the visits are too rough to rule out 3%.** Every range goes from below 0.97 to above 1. No rounds were added after the result was known.
- The first change may cost a little memory at 57: its peak is 0.6% higher in the middle of the rounds (90%: 0.3 to 1.1%).
- Why the gain of the loops does not show was not measured.

**Correctness.** The browsers of the visits are built on the fork at `4531a822`. The tests, Test262, the address sanitizer and the mutants ran after `c7ab233d` of `preck-0.22` was merged into both branches. The engine's tests pass with both, and Test262 with the optimiser on gives the same result for each of its 53,578 tests before and after (45,174 passed). The address sanitizer finds nothing in 1,564 tests of the library; one test of deeply nested regular expressions was left out, because it overflows the stack under the sanitizer. With a collection at every allocation 241 of 243 tests of arrays, spreads, iterators and `arguments` pass; the other two did not end within the limit of 15 minutes, with either change. Nine of nine mutants of the first change are caught; the second has had none. Clippy is clean for the first; for the second it named one unused import, which is gone, and was not run again.

**When to take it up again:** a page that makes most of its small arrays from four elements or of mixed kinds, or a quieter way to measure these two sites. The first change stands alone and is the one to begin with. Before a merge the branches need the newest `preck-0.22` and the tests again.

The files are `small-arrays.js`, `small-arrays-scripts.tsv` and `small-arrays-visits.tsv`.

### Where the distance to V8's interpreter comes from (issue 2161), 27 December 2026

V8 without any compiler needs 2.2 times less time than Boa at position 57 and about 4 times less at 26. [boa-speed-against-v8.md](boa-speed-against-v8.md) says where that is, with visits that are repeated without a network and counted in instructions:

- **Three forms of code are named and priced:** texts and names in backticks, calls of functions that are one operator, and small arrays that never leave their function. By calculation 16 to 17% of the script time at 57 and 12% at 26. All three are built since (below).
- **All topics of issues 2099, 2130, 2132 and 2133 together** take 3.6% off the instructions at 57 and nothing at 26. `small-arrays` alone gives 2.9% of it and is merged; the others stay out.
- **Since the pin to `554f5a71`** (28 December) the browser has `small-arrays`, the constant texts ([#2167](https://github.com/preck-dev/project-sisu/issues/2167)), the calls of one operator ([#2168](https://github.com/preck-dev/project-sisu/issues/2168)) and small arrays that never leave their function, kept in registers ([#2169](https://github.com/preck-dev/project-sisu/issues/2169), fork pull request 190). What the whole pin gives at 57 and 26: [boa-speed-against-v8.md](boa-speed-against-v8.md), "With the pin".

### A script that is read again (issue 2140), 27 December 2026

**What was there already:** section 8. A function of a script is checked, and parsed when it is called, so "compile only what is called" is in the pinned Boa. `eval`, `Function` and modules were still parsed whole then; the fork has changed that since, but for a direct `eval` ("Modules, `eval` and `Function` wait too", below).

**What two target sites read**, one visit each with a Boa that prints every text it reads (the fork at `b66d35d5`, `dev` at `bdfceccb08`; a release build, a shared Linux machine). "Again" means the same text in the same script thread:

| | Position 78 | Position 89 |
| --- | ---: | ---: |
| Scripts read (of them again) | 595 (348) | 201 (84) |
| Code units of scripts (again) | 39.8 million (15.3) | 10.3 million (0.3) |
| Functions parsed at a call (again) | 62,333 (53,796) | 13,076 (1,791) |
| Code units of them (again) | 29.8 million (22.7) | 10.0 million (0.3) |
| Functions compiled, never called | 3,637 of 82,596 | 5,936 of 22,639 |
| Check, ms (again) | 695 (247) | 152 (7) |
| Parse of scripts, ms (again) | 842 (259) | 141 (11) |
| Parse at a call, ms (again) | 2,034 (1,666) | 534 (46) |
| Analysis of scopes, ms | 551 | 118 |

So the functions that are never called are mostly not compiled any more, and the analysis of scopes is the small part. On 78 the large part is that the frames of a page run the same scripts, and each realm checked and parsed them again.

**What changed** (the fork's topic `read-before`): a context keeps the table of the check of a script and, from the second reading on, the parsed body of each function that it compiles. Scope analysis and the compiler work on a copy. The check and the parse are the same as before, so an early error is reported at the same time. Scripts only. What is kept is bounded: 32 Mi code units of scripts and 4 Mi of function bodies for a context. The parser still reads each script again for what is outside its functions. The browser has the change since the pin to `554f5a71` (fork pull request 189, 28 December).

**Read again with the change**, one visit each in the same way, with a first limit of 8 Mi for scripts (the time of a parse at a call now includes looking up and copying a kept body):

| Milliseconds, all (of them again) | Position 78 before | with it | Position 89 before | with it |
| --- | ---: | ---: | ---: | ---: |
| Check | 695 (247) | 535 (59) | 152 (7) | 160 (7) |
| Parse of scripts | 842 (259) | 785 (256) | 141 (11) | 129 (10) |
| Parse at a call | 2,034 (1,666) | 1,704 (1,355) | 534 (46) | 508 (46) |

**The limits.** The heaviest script thread on 78 reads 23 million code units of different scripts. With a limit of 8 Mi everything kept was dropped two or three times in a visit, so the limit is 32 Mi now. Counted with a Boa that prints each parse at a call, on the same two sites (medians, smallest to largest in brackets; 16 visits of each site with 8 Mi, 4 with each of the others, on the same machine at another hour):

| Limits for scripts / bodies | 8 Mi / 4 Mi | 32 Mi / 4 Mi | 32 Mi / 16 Mi |
| --- | ---: | ---: | ---: |
| 78: times everything was dropped | 2 to 3 | 0 | 0 |
| 78: kept body used, of about 62,500 calls | 10,400 (9,100 to 16,000) | 20,000 (18,400 to 20,100) | 20,100 (20,065 to 20,083) |
| 78: parse or copy at a call, ms | 1,612 (1,373 to 1,807) | 1,491 (1,430 to 1,562) | 1,528 (1,413 to 1,616) |
| 78: `rss`, MiB | 2,948 | 3,059 | 3,058 |
| 89: kept body used, of about 15,200 calls | 42 | 817 | 817 |
| 89: parse or copy at a call, ms | 591 (541 to 647) | 592 (558 to 613) | 566 (545 to 615) |
| 89: `rss`, MiB | 1,882 | 1,912 | 1,904 |

- A copy of a kept body takes about 8 ns for each code unit of the function, a parse about 70 ns.
- 32 Mi costs about 110 MiB on 78 and 30 MiB on 89. On 78 the kept body is used about twice as often as with 8 Mi; the time saved is small against the spread of the visits.
- More room for bodies changes nothing that shows, so it stays 4 Mi.
- With 32 Mi about two thirds of the calls on 78 still parse. A body is kept only from the second reading of its script on, so a script that is read twice gains nothing. How much of the rest this explains is **not measured**.

**The two sites**, with the limit of 8 Mi, five visits with each build in turns (`visit.py` of [boa-sites](../measurements/boa-sites/visit.py)); seconds until usable, median (smallest to largest), and the memory of all processes as the median of `rss`:

| Position | Before | With `read-before` | `rss` before, MiB | with it |
| --- | ---: | ---: | ---: | ---: |
| 78 | 18.4 (16.8 to 19.6) | 17.1 (15.7 to 18.8) | 2,924 | 2,942 |
| 89 | 13.2 (5.8 to 19.6) | 14.7 (9.1 to 20.9) | 1,885 | 1,886 |

**No gain in the time until usable shows.** The visits differ by far more than the parsing that is saved, the pages come from the network, and the machine was busy.

**Correctness.** Test262 with the optimiser on: 45,173 passed, 6,928 failed and 1,477 ignored, before and after. The random programs give the same lines before and after, and now run each program with late functions again in other realms. Four mutants are caught (kept at the first reading, a tagged template kept, strictness not part of the key, nothing kept). These runs were with the limit of 8 Mi. The drop at the limit has a test of its own since, which catches two more mutants (the bodies not cleared, the list of scripts read twice not cleared).

**The text is not held twice any more** (issue 2198, fork pull request 193): what is kept shares the text with the source of the script that was read first. Sites 78 and 89, the browser with the fork at `e9779dc741` and with the change, six visits of each in turns, median (smallest to largest) of the `rss` of all processes: 78: 3,050 MiB (3,047 to 3,090) before, 3,002 MiB (2,983 to 3,024) after; 89: 1,898 (1,880 to 1,925) and 1,889 (1,870 to 1,904), inside the spread. A counting build shows 47 MiB of shared text on 78 and 19 to 20 MiB on 89. The time until usable shows no difference: 15.0 s and 15.0 s on 78, 12.6 s and 11.5 s on 89. Test262 with `-O` (variant `ours`, without `Intl`): 43,947 passed before and 43,948 after; the one difference is `Atomics/notify/bigint/notify-all-on-loc.js`, which passed 12 of 12 times alone with the old engine.

**The same function in another script is parsed again.** (Since 29 December the fork copies its finished code instead: [same-text.md](boa-swap/same-text.md). What follows is why its syntax tree was not copied.) Counted on the same builds, two visits of each site: on 78 about 26,700 of the parses at a call are of a function whose text the same content process had parsed as part of a *different* script (8.8 million code units, about 680 ms in all script threads together); on 89 about 400 (10 to 20 ms). A kept body cannot be used there as it is: it holds positions in its own script (for errors and `toString`) and the numbers of its inner functions in that script's table. Each would have to be rewritten in the copy, and the syntax tree has no way to change them, so the fork would need a walk over every kind of node, carried through each merge from upstream, where a mistake shows only as a wrong line or text in some scripts. The gain would be at most about 0.6 s of the script threads on one of the two sites (the parse less a copy of about 8 ns a code unit), and these bodies would need more room than the 4 Mi. Not built.

### A property read with a computed key is remembered (issue 2086), 28 December 2026

Position 14 ships two interpreters of its own, which make 88 % of all calls while the page loads. One of them keeps the names of its properties in an array and reads each as `a[names[5]]`. An inline cache belongs to one name, so `o[k]` had none: each use hashed the text and compared it. Both interpreters also ask for the `length` of a typed array at every step, which walked two prototypes and called the getter. Fork pull request 192 keeps one table of 256 entries for each context, found by the shape of the object and the address of the text, and reads that `length` without a call.

**What stays at position 14 is no single fault.** With the settings of the window, SpiderMonkey takes 3.8 s, without its compilers about 15 s, and Boa before the table 25.4 s: about two thirds of the distance is what the compilers save, the rest is the price of calls and of each step (one and two runs of SpiderMonkey, on the pin before this one).

The browser has this since the pin `2e919639`, with fork pull requests 193 (above) and 194 (tests, and the table is emptied through a counter of the collector). Test262 with `-O`, `554f5a71` against `2e919639`: 45,173 passed on both sides, and none of the 53,578 results differs.

**The whole pin, replayed** (192, 193 and 194 together; the two builds differ in the pin only). Builds of GitHub's machines, run in turns on the machine of [boa-speed-against-v8.md](boa-speed-against-v8.md) with other work on it, medians of the busiest script thread (smallest to largest), series 10 of [`replays.tsv`](../measurements/boa-speed/replay/replays.tsv). "Window" is position 14 with the settings of the window.

| Position | Runs of each | Instructions before and after | Time before and after |
| --- | ---: | ---: | ---: |
| 14, window | 6 | 270.0 and 252.6 G, 6.4 % fewer | 26.0 s (25.6 to 27.6) and 23.7 s (23.3 to 25.3), 9 % less |
| 14 | 6 | 117.7 and 107.4 G, 8.8 % fewer | 10.6 s (10.4 to 11.0) and 9.4 s (9.1 to 10.0), 11 % less |
| 57 | 5 | 122.6 and 121.1 G, 1.2 % fewer | 13.2 s (13.0 to 13.4) and 13.2 s (13.1 to 15.0), no difference |
| 26 | 14 | 124.7 and 124.6 G, no difference | 10.6 s (10.2 to 13.0) and 10.6 s (10.2 to 14.0), no difference |

### Modules, `eval` and `Function` wait too (issue 2249), 28 December 2026

**What changed** (the fork's topic `late-modules`, fork pull request 197): the check of section 8 reads a module and the body given to `Function` too, not only a script. So the functions of a module, of the text of an indirect `eval` and of what `Function` makes are parsed at their first call. `read-before` keeps modules as well. The texts of `eval` and `Function` are not kept, and are checked only if a `{` follows a `)` or a `>` in them: most of what pages give to `eval` is data.

**A direct `eval` is still parsed whole.** What a name in its functions means depends on what later `eval`s add around them. It would not be worth much: on the six sites below there were at most five such texts, 1 ms in all.

**Reading, in a replay without a network**, milliseconds in all script threads, one run with each build. Both builds have a clock around each step, only to measure (the fork at `263aa912` and with the change):

| Position | All reading | Modules | Functions at their first call | Indirect `eval` |
| --- | ---: | ---: | ---: | ---: |
| 94 | 1,337 and 492 | 1,308 and 286 | 14 and 191 | none |
| 28 | 1,299 and 778 | 842 and 176 | 333 and 459 | none |
| 78 | 3,927 and 4,016 | 56 and 12 | 2,608 and 2,613 | none |
| 14 | 1,183 and 1,174 | none | 890 and 886 | none |
| 26 | 883 and 879 | none | 717 and 709 | none |
| 57 | 589 and 660 | none | 185 and 184 | 338 and 404 |

- **94 and 28 gain, 78 does not:** it has two small modules. What it reads are classic scripts and functions at their first call.
- **57 lost at first.** It gives one text of 1.3 million code units to `eval` again and again, nearly all of it data, and the search for a function went through it unit by unit. Since then the search goes by blocks of 32 units. The two tables below have that build, this one does not.

**The whole visit, replayed three times with each build in turns**, the fork at `b5e514ce` without and with the change, the settings of the window; medians of the busiest script thread, and the peak of the resident memory of all processes (series 13 of [`replays.tsv`](../measurements/boa-speed/replay/replays.tsv), which has no memory):

| Position | Instructions before and after | Script time | Peak memory |
| --- | ---: | ---: | ---: |
| 94 | 17.5 and 14.0 G, **20 % fewer** | 3.5 and 2.9 s | 1,173 and 878 MiB, **25 % less** |
| 78 | 54.2 and 53.6 G, 1 % fewer | 10.4 and 9.3 s (9.1 to 12.8 and 9.2 to 11.3) | 1,881 and 1,878 MiB |
| 28 | never at rest, ends at the limit of 120 s | the same | 1,079 (928 to 1,133) and 1,043 MiB (1,004 to 1,080) |
| 57 | 124.2 and 124.3 G, no difference | 14.5 and 13.5 s (13.3 to 14.8 and 13.3 to 16.3) | 611 and 616 MiB |
| 14 | 158.3 and 157.9 G, no difference | 14.4 and 14.6 s | 877 and 860 MiB |
| 26 | 144.3 and 144.9 G, no difference | 15.6 and 15.1 s | 778 and 774 MiB |

One of the three runs with the change at 14 took 204.9 G; the machine was busy then (load 16), and the other two took 157.9 and 157.5.

**Live visits until the page can be used**, three with each build in turns, means in seconds ([`late-modules-visits.tsv`](../measurements/boa-speed/late-modules-visits.tsv)):

| Position | Reading scripts, before and after | Usable, before and after |
| --- | ---: | ---: |
| 94 | 1.46 and 0.53 | 12.0 and 11.1 |
| 28 | 1.42 and 0.81 | 23.3 and 22.6 |
| 78 | 3.60 (two visits) and 3.59 | 14.7 (two visits) and 14.1 |
| 14 | 1.28 and 1.37 | 32.9 and 24.0 |

- **The time until usable proves nothing here:** the visits differ by more than the reading. At 14 the page has two kinds of visits, of about 20 and about 32 s: all three before the change were long, one of the three with it. Three visits cannot say whether that is chance; the replays, which show no difference, speak for it.
- **26 cannot be judged live:** that evening it was usable after half a second with hardly any script. One visit to 78 before the change was like that too and is left out.

**Correctness.** Test262 with `-O`, `7675faca` against the change (`38afe7e9`): 44,974 passed, 7,127 failed and 1,477 ignored on both sides, and none of the 53,578 results differs (the features that Boa calls experimental are off). 100,000 random programs of each of six kinds gave no panic, and did the same with and without late functions; so did 300,000 of each on the build of the replays (`2db828ef`). Of 38 mutants 37 are caught; the one left takes away a check that `export { if }` fails without it too, because nothing can declare such a name.

The review found two faults in the build of the replays, both in `Function` and both mended since. A function in the *parameters* took its text from the body, so `toString` gave a wrong text or ended the process; now the body is parsed whole if the parameters could hold a function. And the text of the body was kept when no function was in it; 20,000 functions of 5,000 letters now take the 427 MiB that they took before the change. The replays and visits were not repeated after these mends.

**What makes the first call of a function dear.** The clock gives, for parse, scopes, optimiser and compiling: 1,250, 283, 70 and 588 ms at 78; 506, 100, 30 and 250 ms at 14. So the parser is the largest step, 57 % at both. Samples below the first call (77 at 14, 80 at 26 and 421 in three runs at 78) show no single cause in it: the parser's own functions 27 to 36 %, the lexer 21 to 25 %, the buffer of tokens 17 to 21 %, the table of names 8 to 17 %, the checks on the finished tree 6 to 10 %, allocation 4 to 10 %.

**What a cheaper parser would bring (an estimate, nothing of it is built):** without the buffer of tokens at all, at most about 0.25 s at 78 and 0.1 s at 14; a parser twice as fast, 0.6 s at 78 and 0.25 s at 14. That is under 5 % of the time until 78 can be used and about 1 % at 14, for a rewrite of the parser that every merge from upstream would have to carry.

### Tried and not merged

- **`further-prototypes`: no gain that shows.** The inline caches keep a property that stands further up the chain of prototypes than the direct one, up to eight levels; a `div` has six. It was measured on positions 12, 13 and 23, three rounds with the old and the new build in turn. The load took 71.6 s of the script threads before and 59.6 s after, 17 % less, and less in each round (23.5, 23.9 and 24.2 s before; 20.4, 18.8 and 20.5 s after); the interpreter's part went from 42.2 to 32.8 s. **But the new build had three changes**, `typed-elements` and a first form of `text-search` too, and this comparison cannot tell them apart. Visits differ much as well: position 13 took 4.5 to 8.2 s with the old build alone. The reads that no cache answers, which this change is about, went from 5.1 to 4.5 s, less than 1 % of the load; the estimate was a few percent. So a gain of its own is not shown, and not ruled out. **Measured alone since (the section before this one): no round showed more than 2% less until loaded, so the 17% were not this change's.** The branch `topic/prototypes-further-up` of the fork keeps it, with the `length` of typed arrays; its tests and Test262 are clean.
- **Less work in a call and a return: below 1 % on the sites.** The next section.
- **`object-literal-walk`: 0.3% fewer instructions.** The check for `({ a = 1 })` goes through every function once more for each function around it. Stopping it at function bodies is right and small, and does not show on the three sites that were counted. The branch `topic/object-literal-walk` of the fork keeps it, for a page with deeper nesting.
- **`simple-opcodes-2`: 0.3% fewer instructions.** `this`, texts of the source and elements of arrays, read within the loop of the machine like the other simple opcodes. They are among the most frequent opcodes that still go to a handler (68, 48 and 36 million on the nine sites), and the estimate was 5%. It was wrong: the handlers of these opcodes cost little, and the loop took over what they did (949 million instructions more in the loop, about 1,200 million fewer elsewhere). Position 173 gained 3.0%, position 175 lost 1.2%. The branch `topic/simple-opcodes-2` of the fork keeps it.
- **The check on another thread (step 6): the load is about 5% shorter, the first paint is not.** The script came from the network, another thread checked its syntax, and the page's thread then parsed and ran it. Measured on 24 December 2026 on the clock, with 23 pages made from the recorded scripts with their `async` and `defer`, seven runs in turns. Each run's sum over the pages against the same run without it, median (smallest to largest):

  | Cores | First contentful paint | DOMContentLoaded | Load |
  | --- | ---: | ---: | ---: |
  | 8 | 1.04 (1.00 to 1.18) | 0.95 (0.91 to 1.02) | 0.95 (0.92 to 1.01) |
  | 2 | 1.08 (1.00 to 1.19) | 0.95 (0.93 to 1.09) | 0.96 (0.92 to 1.11) |

  The rule was set before: with 8 cores shorter by more than the runs differ, and with 2 cores not longer. The runs without it took 51 to 84 s with 8 cores, so 5% is far inside that, and with 2 cores the first paint is later. It is no better with only scripts from 50,000 bytes on. The run began with 24 sites; position 009 gave no times and is left out. The pages do not have the elements of the real ones, the machine did other work, and two runs without it were not compared with each other. Not tried: only `async` and `defer` scripts. The branch `topic/check-elsewhere` of the fork keeps it (fork pull request 101), but only the half of the engine. The other half, in the browser, is not in the repository. It had a fault when a page is stopped (`window.stop()`, `document.open()`) while a script is checked: the task that ends the check must be cancelled with the load, or it takes a script from an empty list. The mend, with the task on the networking task source, was written and never tested. The files are `check-elsewhere-clock.tsv` and `clock.py`.

  **Calculated again on 31 December 2026 (issue 2471), nothing built.** `dev` at `c8088515f2` with lines that time each parse, built without a recorded profile; replays of positions 14, 57 and 78, three each, with 8 cores and no delay of a network. For most of the time spent reading, the gap between the request for a script and the start of its parse was longer than the parse (all of it at 14, about 80 % at 57, 97 % at 78), so the whole check is taken as what another thread could do. The check is counted in samples at 14 (one more replay) and 78 (three more): it is 10 to 11 % of "reading scripts" (which holds compiling too) at 14, and 15 to 20 % at 78 in the first 5 s. At 57 the whole parse stands for it. 89 was not replayed; its figure is 20 %, the highest of these shares, of "reading scripts" in the live visits.

  | Position | The most that could move | Time until the page can be used | Share |
  | --- | ---: | ---: | ---: |
  | 14 | 0.10 to 0.18 s | 18 to 26 s | 1 % or less |
  | 57 | 0.07 s | at least 14 s (the human check alone) | 0.5 % or less |
  | 78 | 0.23 to 0.29 s | 4.3 to 5.4 s | 4 to 7 % |
  | 89 | at most 0.03 s | 2.9 to 3.9 s | under 1 % |

  Times until usable are from live visits (`until-usable-20261230*.tsv`; at 57 `small-arrays-visits.tsv`), so each share sets one measurement against another. By replay position 78 reaches the 3 % set for going on; by its live visits it does not. They spent 0.22 to 0.54 s on "reading scripts", of which 15 to 20 % is 0.7 to 2.3 % of the time until usable. The replay reads 1.4 to 1.5 s in its first 5 s, so its 4 to 7 % is too high. The branch would be merged only if the time until usable fell beyond the spread at two of the four positions, which these bounds give no reason to expect, so it was not brought up to date. For clicks and scrolling there is little in it either: the longest single parse was 28 ms.
- **`fewer-passes`: 0.4% fewer instructions.** The search for a direct `eval` takes what blocks, loops and arrow functions know already, and private names are looked for only if one was read. Counted on all 99 sites on top of `plain-define`: 0.37% in the sum and 0.47% in the mean. The limit, set before, was a mean of 0.5%. The branch `topic/fewer-passes` of the fork keeps it; its tests and Test262 are clean.
- **A shorter `realloc` in jemalloc: 1.2% fewer instructions on the 99 sites, dropped.** jemalloc's own takes 530 instructions for a small block, and vectors that grow call it 19 million times; a new block, a copy and a free take about 130. These counts come from profiles that are not in the repository. But the published browser does not have jemalloc (section 1), so nobody would have gained by it.
- **mimalloc in place of jemalloc: not a result.** The first table had it 2 times faster than the C library's allocator. That was wrong: four of the ten sites had stopped early (why is not known: the first three scripts of one of them run to their end under the benchmark's cap on address space), and a program that stops early looks fast. Over the six sites that finished, it takes about 1.2 times less than the C library's allocator, which is what jemalloc brings there too. `bench.py` now leaves a site that one build does not finish out of every row and says so.
- **Short ways for built-ins (issues 2382 and 2481): loops got about twice as fast by their instructions, the sites did not gain, not merged (31 December 2026).** Known names read from their remembered place, the flags of a regular expression, `instanceof`, `Array.from`, `test`, `slice`, `Object.keys` and `in` take a short way. One turn of a small loop with `test` went from 9,628 to 2,974 instructions, with `slice(1)` of four elements from 8,207 to 3,496, with `Object.keys` of five from 6,785 to 3,673 and with `in` from 965 to 584; their time was not measured. At the sites: replays of positions 100, 57 and 89, both builds with a recorded profile of their own, ten rounds in turns, the script threads. A round was done again above a load of 10, not of 6 as usual. The ranges are 95% ones of the mean difference.

  | Position | CPU cycles, before | with the change | instructions |
  | --- | ---: | ---: | ---: |
  | 100 | 63.4 G | -2.2% ± 4.5 | -2.8% |
  | 57 | 53.5 G | **+3.8% ± 2.3** | +1.3% |
  | 89 | 83.7 G | +3.2% ± 3.8 | +3.4% |

  No position got faster beyond the spread and 57 got slower beyond it. Loops that got about twice as fast did not help the sites, where instructions rose by 1.3% at 57 and 3.4% at 89. Why they rose is not proven. The two programs show that the compiler inlined the ordinary property read, which the change does not touch, differently. The branch `topic/cheap-builtins` of the fork keeps it (fork pull request 212). At the measured commit, `7180e6d3`, its tests passed and Test262 lost nothing.

### Calls and returns, step by step (issue 1961), 26 December 2026

On the seven real sites where Boa is late, calls and returns took 8 % of the script time. This is what a call does, and what mending its two largest steps gave. The fork's `preck-0.22` at `c4a14b6d`; `preck-js-measure` built with the settings of the release, with jemalloc, under Callgrind on a shared Linux machine with 32 processors. The raw figures are in [`calls-1961.tsv`](../measurements/boa-speed/calls-1961.tsv).

**What a call does.**

1. The caller pushes `this`, the function and the arguments on the value stack.
2. The interrupt flag, the depth of calls and the size of the value stack are checked.
3. The frame is made: the code, the realm, the environments and the script of the function are taken (a count of references each), the frame is moved into the list of frames and its registers are pushed.
4. `this` is bound: in sloppy code a missing one becomes the global object.
5. Where a variable or `this` must outlive the call, its environment is made (the scope).
6. The function reads its arguments into registers and runs.
7. At the return the stack is cut back to where the call began, one value at a time, the result is pushed and the frame is dropped.

A function of the engine (`Math.abs`) gets no frame of its own: its arguments are taken off the stack, its realm is entered, its name is noted for backtraces, and all of that is undone afterwards.

**The two largest steps** of a script call are the frame and the arguments. Both were mended (branch `topic/leaner-calls` of the fork, `9f088a04`):

- **Frame:** the functions that push the frame, drop it, return from it and make the call are compiled into their callers, so that less is moved and saved between them; the registers are pushed in one step.
- **Arguments:** up to four are moved off the stack without a draining iterator. Only a function of the engine takes its arguments off; a script function reads them where the caller pushed them.
- Beside them: a function of the engine in the caller's own realm no longer enters and leaves it, and `this` of sloppy code is read once.

**Instructions for one call**, before → after. Each kernel is a loop of a million turns, less the empty loop, so "the rest" holds the machine's loop and the body too. The steps are told apart by Callgrind's count for each instruction and the chain of functions that the compiler put together there:

| Step | `add(i, 1)` | `o.m(i)` | a call with an environment | `abs(i)` |
| --- | ---: | ---: | ---: | ---: |
| Checks (depth, value stack, interrupt) | 21 → 21 | 21 → 21 | 21 → 21 | 17 → 17 |
| Scope (environments, names) | 26 → 26 | 42 → 42 | 582 → 592 | 0 |
| `this` | 103 → 79 | 82 → 87 | 132 → 108 | 0 |
| Values dropped at return (arguments and registers) | 110 → 110 | 101 → 101 | 88 → 88 | 0 |
| Arguments and callee: pushed, read, taken off | 134 → 134 | 84 → 84 | 95 → 95 | 161 → 144 |
| Frame: made, pushed, popped, dropped | 390 → 345 | 386 → 341 | 452 → 412 | 81 → 71 |
| The wrapper of a function of the engine | 0 | 0 | 0 | 223 → 215 |
| The rest | 479 → 479 | 873 → 873 | 543 → 543 | 168 → 168 |
| All | 1,263 → 1,194 | 1,589 → 1,549 | 1,913 → 1,859 | 650 → 615 |

The frame got 45 instructions cheaper in a plain call. The arguments of `abs(i)` got cheaper, those of a script call did not: their cost is that of the instructions that push and read them, and I see nothing to take out there without other bytecode. Of the 345 that are left in the frame of `add(i, 1)`, roughly 43 drop the frame's fields, 30 count references, 30 move the frame into the list and 25 push the registers; the other 217 are spread over the call and the return.

| Instructions | Before | After | Less |
| --- | ---: | ---: | ---: |
| `new P(i)`, whole process, millions | 4,695 | 4,649 | 0.96% |
| The six kernels of `kernels.js`, millions | 23,370 | 23,152 | 0.93% |
| Recorded site at position 012, millions | 5,800 | 5,761 | 0.68% |
| Position 021 | 5,399 | 5,369 | 0.56% |
| Position 023 | 301.9 | 301.6 | 0.09% |

On each of positions 021 and 023, two of the 15 scripts threw, in both builds; their instructions are counted like the others.

The kernels, 30 runs of each build in turns, milliseconds on the clock, median (lowest to highest). The differences are inside the spread; in the total the new build was slower in 12 of the 30 pairs, faster in 17 and equal in one:

| Kernel | Before | After |
| --- | ---: | ---: |
| `fib(27)` | 66 (65 to 70) | 65 (64 to 70) |
| `sieve(2e6)` | 294 (290 to 310) | 294 (289 to 297) |
| `objects(3e5)` | 657 (650 to 704) | 659 (648 to 684) |
| `arrays(2e5)` | 356 (351 to 366) | 353 (350 to 427) |
| `strings(4e4)` | 120 (116 to 127) | 122 (119 to 125) |
| `json(2e4 x5)` | 417 (408 to 430) | 417 (407 to 427) |
| All | 1,908 (1,899 to 1,990) | 1,907 (1,889 to 2,005) |

**Not merged: every site gains less than 1 %.** So Test262, the fork's tests, the limit of depth and the stopping of a script were not run on the branch; `preck-0.22` and the pin are as they were. Position 012 makes about 331,000 calls of script functions and 649,000 of functions of the engine, position 021 about 368,000 and 316,000. For 1 %, another 18.5 and 23.5 million instructions would have to go: 19 and 34 for each call of either kind, or 56 and 64 if only the script calls got cheaper. That is not shown to be impossible. Position 023 makes too few calls to gain 1 % this way. The estimate of 2 to 4 % does not hold for these mends.

Before the branch could be merged: a function of the engine that enters another realm and does not leave it is no longer put back, if its own realm is the caller's. And the inlining may make each nested call take more of the machine's stack, which the limit of depth would have to be measured against.

### Calls, methods of texts and outer variables (issue 2099), 27 December 2026, not merged

The script that builds style sheets in the page (issue #2071) left three costs: calls of the page's own functions, methods of a string and variables of an outer scope. Two changes were written and measured. **Neither shows what was asked for (1% on the 14 scripts or 3% on a target site), so `preck-0.22` and the pin are as they were.** The fork's `preck-0.22` at `b01426dc`; `preck-js-measure` without the feature `trace`, on a shared Linux virtual machine.

**The three costs alone.** Each case of the script below, the best of five times within a run, median of five runs (smallest to largest), in milliseconds. SpiderMonkey runs without its compilers.

| Case | Boa | SpiderMonkey | Boa, texts changed | Boa, outer changed |
| --- | ---: | ---: | ---: | ---: |
| calls | 122 (118 to 122) | 130 (127 to 145) | 120 (119 to 122) | 123 (120 to 124) |
| strings | 62 (61 to 65) | 105 (105 to 112) | 55 (54 to 55) | 59 (58 to 60) |
| outer | 80 (78 to 82) | 58 (57 to 60) | 81 (79 to 84) | 65 (64 to 72) |

Calls and methods of texts already take Boa less time than SpiderMonkey's interpreter. Only the variables of an outer scope take more.

<details>
<summary>The script (run with <code>--prelude ../boa-vs-spidermonkey/print.js --after "__flush()"</code>)</summary>

```js
function time(name, f) {
    let best = Infinity, result;
    for (let round = 0; round < 5; round++) {
        const start = Date.now();
        result = f();
        best = Math.min(best, Date.now() - start);
    }
    print(name + " " + best + " ms " + result);
}

(function () {
    function add(a, b) {
        return a + b | 0;
    }
    function twice(a) {
        return add(a, a);
    }
    const object = { get(a) { return a; } };
    time("calls", () => {
        let sum = 0;
        for (let i = 0; i < 300000; i++) sum = add(sum, object.get(twice(i)));
        return sum;
    });
})();

(function () {
    const text = ".button .label { font-weight: 600; padding: 4px 8px; }";
    time("strings", () => {
        let sum = 0;
        for (let i = 0; i < 100000; i++) {
            const at = i % 40;
            sum += text.charCodeAt(at) + text.charAt(at).length;
            sum += text.slice(at, at + 3).length + text.indexOf("{", at);
        }
        return sum;
    });
})();

(function () {
    var position = 0, total = 0, step = 3;
    let kept = 1;
    function inner() {
        return function () {
            position++;
            total += step + kept;
            step = step ^ (position & 1);
            return total;
        };
    }
    const next = inner();
    time("outer", () => {
        position = 0;
        total = 0;
        step = 3;
        let last = 0;
        for (let i = 0; i < 300000; i++) last = next();
        return last + " " + position;
    });
})();
```

</details>

**Methods of texts** (`charCodeAt`, `charAt`, `slice`, `indexOf`). The lookup goes through an inline cache already: `get_by_name` starts at `String.prototype` and keys the entry by its shape, as for an object, so a changed prototype is seen. What was missing is only the short way within the loop of the machine, which answered objects alone. Branch `topic/string-methods` of the fork adds texts to it, with a test of a changed `String.prototype`.

**Variables of an outer scope.** The compiler knows the place of a variable; what is left is to follow the parents of the environments up to it. A count of those steps over the recorded scripts of 20 sites (at `55bc4bb2`): of 115 million reads, 81.7% take no step, 17.8% take one and 0.4% take two or more. The sites differ widely: position 100 alone has 78% of the reads, and at position 95 25% of them take two steps or more. **The walk was left as it is:** where it is one step, it follows one pointer, and a cache would have to load and check a place of its own, which is not less. What the small script shows is another cost: `x += y` and `x++` on an outer `var` make a locator (a copy of the binding with its name) and look the scopes through with it. Branch `topic/outer-variables` leaves it out where no `with` and no `eval` can bring another variable of the name in between.

**Calls.** Nothing new was tried. "Calls and returns, step by step" (issue 1961, above) has what a call does; its two mends gave less than 1% on every site. A call from a built-in back into the page (issue #2082) is another place: it starts the function from outside the loop of the machine, and has its own change, which is in the base measured here.

**The 14 scripts**, instructions of the whole process under Callgrind (a plain runner without `trace`):

| Script | Boa, millions | Texts changed | Outer changed |
| --- | ---: | ---: | ---: |
| garbage | 16,381 | +0.81% | -0.07% |
| held | 18,615 | +0.73% | -0.06% |
| tree | 8,223 | +0.84% | -0.03% |
| queue | 12,393 | +0.37% | +0.05% |
| closures | 15,161 | 0.00% | +0.07% |
| weak | 8,637 | +0.93% | +0.04% |
| buffers 1 MiB | 3,216 | 0.00% | 0.00% |
| buffers 4 KiB | 4,067 | 0.00% | +0.02% |
| kept buffers | 4,690 | +0.67% | -0.10% |
| strings | 4,967 | -3.22% | +0.02% |
| named properties | 8,850 | 0.00% | 0.00% |
| promises | 9,639 | +0.09% | +0.01% |
| small arrays | 7,507 | +0.42% | 0.00% |
| kernels | 21,111 | +0.45% | -0.06% |
| All 14 | 143,458 | +0.33% | -0.01% |

The change for texts gains 3.2% on the one script that calls a method of a text, and costs up to 0.9% on scripts that do not (probably because the loop of the machine holds more code).

**Sites**, instructions of the recorded scripts under Callgrind:

| Sites | Texts changed | Outer changed |
| --- | ---: | ---: |
| 20 sites in one sum (82,294 million) | -0.05% | -0.06% |
| the best of the 20 | -1.6% (position 95) | -0.2% (position 106) |
| the worst of the 20 | +1.1% (position 106); +1.0% at position 47 | +0.2% (position 150) |
| position 57 | -0.03% | 0.00% |
| position 64 | 0.00% | +0.04% |
| position 89 | -0.51% | -0.14% |

Position 26, the fourth target site named for this, did not end under Callgrind within 29 minutes and was not counted.

The 20 are positions 1, 2, 3, 9, 12, 21, 29, 36, 47, 53, 95, 96, 100, 106, 116, 135, 136, 150, 173 and 175. At 57 and 64 some scripts throw, in every build alike; their instructions are counted like the others. **These counts say nothing about the time of the check at 57 and 64:** the recorded scripts of both stop before the human check (about 0.34 billion instructions each, where a visit's script runs for 17 to 22 seconds).

**Position 57 with the check.** The measurement of issue [#2161](https://github.com/preck-dev/project-sisu/issues/2161), of the same day, repeats a visit without a network and counts the script thread. Both changes together against their base, three runs each in turn:

| Position 57, medians | Without | With both changes |
| --- | ---: | ---: |
| Instructions, billions | 173.2 | 172.9 (-0.2%) |
| Processor seconds (smallest to largest) | 18.17 (17.97 to 18.37) | 18.48 (18.33 to 19.09), +1.7% |
| Jumps guessed wrong, billions | 0.473 | 0.563 (+19%) |

So **measured and not merged: no gain is shown.** Position 26, the other site named for visits, was not replayed with these two changes alone, and no visits were made to compare them.

**Not run**, since nothing is merged: Test262 and Clippy on the two branches, and mutants of their tests. The tests of `boa_engine` and `boa_ast` passed with both changes together.

## 6. The plan

In the order of expected gain for the work. An estimate is an estimate until its row is in section 5.

| | Step | Measure | Estimate | Reason |
| --- | --- | --- | --- | --- |
| 1 | The scope search, the copies of the tree, the lexer, one loop for operators | first, later | **done: 1.90 times** | section 5 |
| 2 | `JSON.parse`, regular expressions, the search in a text | hot loops | **done: 2.1 to 2.8 times** | section 5 |
| 3 | **A function that is not called is checked and not parsed.** No tree, no scope analysis, no bytecode until its first call | first, later | **done: 1.85 times** | sections 5 and 8 |
| 4 | Build settings: link-time optimisation, one codegen unit, profile-guided | all three | 1.2 times on pages, 1.4 on hot loops | Measured on the ten heaviest with the C library's allocator, before step 1, three runs: link-time optimisation alone 1.10 and 1.13 times, with a profile 1.18 and 1.43. The profile came from 72 sites outside the benchmark. **The settings are done: 1.13 times on pages and 1.24 on hot loops with step 3 on, 1.04 and 1.34 without it** (section 5). A recorded profile gives 1.22 times more on a first visit; `etc/pgo/build.py` makes such a build (section 5) |
| 5 | Interpreter: cheaper calls (no environment for a function that needs none), a collector that starts later, names of the global object found once, inline caches for more kinds of access | hot loops, and the running part of pages | 2 to 4 times on `fib`, `sieve`, `objects` | SpiderMonkey's interpreter is 1.7 to 3.4 times faster on them without making machine code. Running is 29% of the list now and is most of it after step 3. **Partly done:** the collector, and calls and variables: with step 3, 2.46 times on eight heavy sites, 1.26 of it without step 3 (section 5) |
| 6 | Parse and compile on other threads while the page downloads | first, on the clock | **tried with the check, not merged:** the load is about 5% shorter, the first paint is not (section 5, "Tried and not merged"). The check is 13.5% of a first visit's instructions, and only it can move | Boa's interner and strings belong to one thread. The checker of step 3 needs neither, so it is what can move first. A page only gains while it can do something else: 81% of the bytes of script on the 99 sites are in `async` and `defer` scripts, 14% in scripts that the parser waits for, and 5% in the page itself |
| 7 | Compiled code kept between visits, per site, never from a private window | later | to be measured now that step 3 is done, which takes away much of what it would save | Needs a form of the bytecode that is read in place, a design, and the Senior's review of the cache on disk |
| 8 | A baseline compiler | hot loops | counted: 1.5 to 1.7 times on the sum of the six, 6 times on `fib`; the 56 times of section 4 need an optimising compiler | **The design is written, and it says not now** ([boa-machine-code.md](boa-machine-code.md)): on a first visit a compiler brings 1.2 to 1.3 times. Content processes may not make machine code, and would not have to |

After step 3 the profile is taken again and the rest is put in order again.

**Measured on 24 December 2026, with the settings of step 4, without its profile and with the finished part of step 5: 5.2 times on a first visit.** The estimate from before that measurement stays here for comparison. With the profile of step 4 it would be about 6.0 to 6.3 times, and about 16 to 17 times would be missing (5.2 times 1.15 to 1.22; the two were not measured together).

**What is still missing after steps 4 and 5 (an estimate, nothing of it measured):** a first visit would be at about 5.5 to 7 times, so **about 14 to 18 times are missing, and no step that is known brings them.** The sum: 3.4 times after step 3; step 4 makes it 3.8 with its settings and 4.5 with the profile (measured with step 3 on); a little over half of what is left then is running (the 29% of section 3, of a sum that step 3 has nearly halved), and step 5 makes that half 2 to 4 times as fast. Steps 6 and 7 move work to other threads or to a later visit and do not change this figure.

**What step 5 can take from calls and from the collector.** Measured on 22 December 2026 on the counted scripts of the 108 sites, with counters in a build of the fork that is not kept. The raw output of the two tables is not in the repository.

*Calls.* An environment object holds the variables of a call that an inner function may use. Each comes with a second object for its place in the chain.

| | Number | Share |
| --- | ---: | ---: |
| Calls | 29.4 million | 100% |
| that make an environment object | 7.98 million | 27.2% of the calls |
| of those, held by a function object or a generator at any time | 0.81 million | 10.1% of the environments |

So nearly three of four calls make none today, and nine of ten that are made are not needed once the call is over. Up to 97% of all calls could do without one on the heap. That is a limit and not an estimate: the engine has to know it before the call, or has to move the variables to the heap when a function object is made.

*The collector.* It takes about 40% of the running time (26.8 s on the clock, of 65.1 s of processor time; the first is a little too high because the machine is shared). Three runs in turns, processor time:

| It starts at | and next at | Running, seconds | Against today | Collections | Sum of the sites' peaks of memory |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 MiB (today) | 1.4 times what is left | 65.1 (62.3 to 68.0) | 1.00 | 1,448 | 19.5 GB |
| 4 MiB | 1.4 times | 66.0 (63.4 to 66.2) | 1.01 | 943 | +0.1% |
| 16 MiB | 1.4 times | 62.5 (60.2 to 65.8) | 0.96 | 456 | +1.4% |
| 1 MiB | 2 times | 56.5 (53.6 to 64.8) | 0.87 | 718 | +1.1% |
| 16 MiB | 2 times | 54.7 (52.2 to 63.3) | 0.84 | 240 | +2.1% |
| 16 MiB | 3 times | 51.9 (49.6 to 57.0) | 0.80 | 148 | +4.2% |
| 64 MiB | 1.4 times | 46.7 (45.1 to 49.9) | 0.72 | 37 | +12.7% |

A later start alone gives little below 64 MiB; how far the limit grows matters more. The largest peak of one site moves by 2% at most. What the table does not show: a page that stays open for hours, and many tabs at once, where 64 MiB of garbage in each counts. The numbers are for one site in one process that ends.

**Where steps 6 and 7 attach.** Issue #614 (not merged when this was written) gives the browser one entry, `compile_script(cx, source, filename, first_line)` in `preck/js/src/boa/rust.rs`, and `execute_script` for its result. Both steps go behind `compile_script`:

- The key of kept code is `source` as it was passed, with the file name and the first line. `compile_script` itself puts `first_line - 1` line ends before the text, so the text that the parser sees is not the key.
- `compile_script` only parses. The bytecode is made at the first run and stays in the `Script`. So a cache cannot take it from what `compile_script` returns: it has to compile there, or be filled after the first run.
- Kept code is used only after the fetch has passed its checks (content security policy, integrity).

## 7. Inventions

These avoid work instead of doing it faster. For each: the most it can bring, what could break, and the smallest experiment that would prove or kill it.

What they are fed by, measured on the recording of 22 December (heavy sites, by bytes of script):

| | All 108 heavy sites | Google's domains counted once (97 sites) |
| --- | ---: | ---: |
| The same file, byte for byte, on two or more sites | 25.1% | 21.3% |
| The ten shared files with the most bytes | 11.6% | 10.2% |
| A whole file of a public npm package | 0.3% | not looked up apart |
| The same function text on two or more sites | 37.2% | 33.8% |
| The same, when names are numbered in order, so that a minifier's choice of names does not count | 42.1% | 39.0% |
| The same function text on ten or more sites | 15.8% | 11.7% |
| The same, names numbered, on ten or more sites | 20.0% | 16.1% |

The right column is the honest one: twelve domains of one company are not twelve sites. The table is from `overlap.py` and `function-overlap`; the raw output is not in the repository.

**The same a day later:** the sites were recorded again on 23 December 2026, about a day after the first time. 54.8% of the bytes were the same file on the same site, and 58.7% without the five sites that gave no scripts on the second day (positions 46, 99, 131, 167 and 170). On the middle site it is 57.4%; two sites had not changed at all, and on 40 less than half was the same. The figures come from the SHA-256 sums of all scripts of both days, compared by a small script; neither the full list of sums of the second day nor the script is in the repository. The two `frozen` lists hold the sums of the heavy sites of each day only. So code that is kept between visits by whole files (step 7 of the plan) can serve little more than half of a site's script on the next day. How much single functions would add is not known: the texts of the first recording are lost.

**Where they stand:** A as a whole picture is dead; with holes it is dead for a visit on the next day, and open only for one soon after the last. B is proved in its first half and became step 3. C and D are not worth their cost. E is not tried. F has a design and an experiment, and is not worth it for pages now.

**A. A picture of the memory after start-up** (later visit). *Most:* the only way past the 4 to 6 times of kept code, because the scripts do not run; the cost becomes reading the picture, a few milliseconds for each 10 MB. *What could break:* the page would get another result if a script had read something that has changed: the time, a random number, a cookie, storage, the size of the window, the answer of a server. So each script is recorded with what it read, and its part of the picture is used only when every one of those reads gives the same again; from the first script that differs on, everything runs. It is kept per site and never made in a private window.

*The experiment was run, and the idea is dead in this form.* [`reads.py`](../measurements/boa-speed/reads.py) counts the reads on the 108 sites and weighs the scripts by their processor time on Boa (the raw output is not in the repository):

| What is read | Time before the first script that reads it | Time in scripts that do not read it | Sites that never do |
| --- | ---: | ---: | ---: |
| The time | 5.5% | 34.3% | 2 |
| A random number | 5.0% | 37.5% | 2 |
| What the site stored (cookies, storage) | 10.9% | 54.9% | 5 |
| The size of the window | 58.5% | 94.9% | 31 |
| Any of them | **3.6%** | **30.9%** | 2 |

A picture of the beginning saves 3.6%. Even a picture for each script, if scripts did not depend on each other (they do), saves at most 31%: 1.4 times.

*What is left of it: a picture with holes.* A script mostly keeps the time that it read and does not decide by it. If a start-up takes the same path whatever the clock and the random numbers say, only those values differ in the picture, and they can be filled in again. [`path.py`](../measurements/boa-speed/path.py) ran each site with another clock and other random numbers and compared the order of the instructions (the raw output is not in the repository):

| Compared | Time in scripts with the same path | Time before the first other path | Sites with one path |
| --- | ---: | ---: | ---: |
| The same clock and random numbers twice | 100.0% | 100.0% | 108 (100.0% of the time) |
| Another clock and other random numbers | 98.3% | 85.3% | 84 (72.0% of the time) |

So for the clock and the random numbers the idea is open: 84 of 108 sites take one path whatever these say, and 85.3% of the time comes before the first script that takes another. This run did not change what a site stored, the size of the window or the answers of servers, and it says nothing yet about how to find the holes in a picture.

*The next visit, run on 24 December 2026.* [`visits.py`](../measurements/boa-speed/visits.py) runs two visits of each of the 99 sites of the second recording, one after the other, and then the second again with one thing changed. The storage is what the visit before really left behind. The rule was written before the run: kept code (step 7) saves the 44% of a visit that is not running, and a picture is only worth its risks if it leaves at most half of what kept code leaves. So at least 72% of the time has to come before the first script that takes another path.

| Changed | Time in scripts with the same path | Time before the first other path | Sites with one path |
| --- | ---: | ---: | ---: |
| Nothing | 100.0% | 100.0% | 99 (100.0% of the time) |
| The clock and the random numbers | 91.9% | 81.4% | 76 (72.0% of the time) |
| What the site stored | 88.4% | 82.0% | 76 (76.1% of the time) |
| The size of the window (only this, for comparison) | 98.9% | 93.4% | 89 (92.8% of the time) |
| The next visit: clock, random numbers and storage | 85.1% | **74.0%** | 73 (67.0% of the time) |

That is just above the limit, and it is the best case: every script is the same file on all visits, and no request gets an answer.

*But the files are not the same.* [`next_day.py`](../measurements/boa-speed/next_day.py) compares the sums of the two recordings, about a day apart, on the 93 sites that are in both, with the same limit of 72%, also set before the run. Only **4.8%** of the time comes before the first script that the site did not have the day before (4.0% if it must also stand at the same place), and 2 of the 93 sites had no new script. A picture holds what all scripts before a point have done together, so it ends there. **For a visit on the next day the idea is dead, with or without holes.** Kept code does not have this limit, because each script counts for itself: 53.9% of the time is in scripts that the site had the day before.

*What is not known:* how much changes within minutes or an hour. Of the scripts that stand in the page itself, 34% were new after a day, and of the loaded files 22%; how many of them change with every request was not measured. The smallest experiment is to record the sites twice, a few minutes apart, and run `next_day.py` on the two lists. A picture for so short a time would be kept in memory and not on disk, so it competes with E, which is much simpler.

**B. Run first, check beside it** (first visit, on the clock). A skimmer finds where function bodies end without a grammar, at about the speed of memory, and the script starts at once. The full syntax check of the skipped bodies runs on other threads, and nothing that the outside can see (a request, a paint, a message) leaves before it is done. *Most:* the parse of everything that is not called goes from the time that a user waits for: with step 4, up to the 4 to 6 times. *What could break:* a syntax error in a skipped body must stop the script before it did anything, so the engine must be able to go back to before the script; and a skimmer can take a division for a regular expression. 

*The experiment was run, twice, and the idea got better than it was.* [`skim.rs`](../measurements/boa-speed/function-overlap/src/skim.rs) finds the braces without a grammar: 2,406,220 functions in 7,205 scripts, **no wrong end**, 616 million bytes in 3.2 seconds. Then [`check.rs`](../measurements/boa-speed/function-overlap/src/check.rs), a full check of the syntax that makes no tree, turned out nearly as cheap (section 8). A check that costs so little need not run beside the script, so nothing has to go back. This is step 3, and moving the check to another thread is left for step 6.

**C. Functions of common libraries that ship with the browser, compiled** (first visit). Whole files are no use: 0.3% are files of a public package. By *function* it is up to 39%. The set is the same for everybody and nothing is looked up over the network, so it says nothing about a user. *Most:* that share of parse and compile, so well under 2 times. *What could break:* the size of the download; a function text that means something else inside another scope, so only the parsed form can be shared and not the scopes. *The experiment was run: it works and is not worth it.* The library was made from every second site and looked for on the other heavy ones, Google's domains counted once (names numbered in order; from `function-overlap --library`, raw output not in the repository):

| Functions in the library | To ship, million code units | Share of the other sites' script |
| --- | ---: | ---: |
| 100 | 13.4 | 16.4% |
| 1,000 | 15.6 | 21.5% |
| 10,000 | 21.6 | 26.0% |
| all 26,971 | 25.1 | 26.9% |

It is not dead by the rule that was set before (a few percent for 10,000 functions). But 26% of the text, free of all parsing and compiling (70% of the time), is 18% of the time: **1.2 times at most**, for over 20 MB in the browser that grow old with every release of a library. Step 3 takes most of the same work away without shipping anything. Look at it again only if step 3 fails.

**D. The machine code of those functions in the signed program** (hot loops, first visit). It falls with C.

**E. Compiled code kept in memory for the length of a visit.** The second page of a site loads mostly the scripts of the first. Nothing is written to disk, it is dropped with the site's last tab, and it works in a private window. *Most:* the 4 to 6 times, from the second page on. *What could break:* memory. *Smallest experiment:* record three pages of 20 sites and count the bytes of script that the second and third share with the first. The benchmark has no such measure, and it would get a line of its own and not change the three.

**F. The compiler in a process of its own** that hands finished machine code to the content process. *Most:* that of any compiler, section 4. *What could break:* the content process must be able to map code that it cannot write, which is what the ban is about. *Smallest experiment:* a design for the Senior, before any code. That is [boa-machine-code.md](boa-machine-code.md).

## 8. Step 3: check a function, and parse it when it is called

**Where it stands, 24 December 2026: built, measured (section 5), merged, and switched on in the browser.** The text below is the design with what came out of it. What was found while building it:

- **A script is checked once, before the parser starts.** The parser then jumps over the body of each function that can wait. Parsed with the script are: a function that is called where it stands, the constructor of a class, a function with a direct `eval` in it, and a function inside one that holds a sloppy direct `eval`. The last was found by random programs: such an `eval` adds its variables to the scope that the compiler keeps, so what a function sees would depend on whether it was called before.
- **The check may refuse what is right, never accept what is wrong.** Of the 8,596 recorded scripts it refuses one that the parser takes, and it accepts none that the parser refuses.
- **Boa's parser refuses some scripts that are right** (`let a = 1`, line break, `, b = 2`). Without step 3 the whole script fails. With it, if this stands in a function that waits, the call of that function throws a `SyntaxError` and the rest of the script runs. That is not worse for a page, so the check does not have to copy these faults; issue #694 mends the parser.
- **A page can write a script that is made to hurt the check.** It has limits for nesting, for reading again what may be the parameters of an arrow function, for the lists of names, and for searches (names that share one hash, names outside ASCII, rows of labels). Past a limit the parser decides.
- **Test262:** the same with and without late functions, 44,779 pass. The 44,588 of step 2 are from an earlier state of the fork, so the difference between the two is not a gain of step 3.

**The idea.** When the parser comes to the body of a function, a checker runs over it: is it right, where does it end, which names are in it. The function object keeps its place in the source. At its first call it is parsed, analysed and compiled as today. 90.6% of the functions never get that far.

**What was missing was the price of the check.** The older document put it at the least a third of a parse (a lexer alone) and more likely half, and expected 5,000 to 8,000 lines in the parser. So it was written, as an experiment outside Boa: `check.rs`, about 2,400 lines without its tests, the whole grammar of a script and its early errors, with no tree and no copies of names.

**It costs 3% of a parse.** Three runs over every script of the 108 sites, one thread, processor of the build machine, 22 December 2026:

| | Scripts | Million bytes | Milliseconds |
| --- | ---: | ---: | ---: |
| `check.rs` | 7,266 | 618.8 | 7,361, 7,026 and 7,426 |
| Boa's parser with scope analysis (`a15823b0`) | 7,266 | 618.8 | 243,241, 237,067 and 245,505 |

The parser in this comparison is the one before step 1, because the tool is built with it. Parsing takes about half as long since then, so the check is about 6% of a parse today.

**It finds what the parser finds.** This table, the one above and the figures of Test262 are from `function-overlap` (`--check` and `--test262`); the raw output quotes scripts of the sites and is not in the repository.

| | Both accept | Only the check refuses | Only the parser refuses | Both refuse |
| --- | ---: | ---: | ---: | ---: |
| The scripts as recorded | 7,202 | 3 | 0 | 61 |
| 20 copies of each of the 6,417 scripts that the check accepts and that have at most 200 kB, one token removed, doubled or replaced | 17,809 | 208 | 1 | 110,322 |

- The three are Hindi letters in names, which the check did not know yet. The parser would decide there, so no page breaks.
- The 208 changed copies that only the check refuses are wrong scripts that Boa accepts, as far as they were looked at: a comma is missing in a pattern (`let {a b} = c`). The one that only the parser refuses is right, and Boa is wrong: `(async => 1)`.
- **Test262** (`test/language` and `test/annexB/language`, without modules): the check gives the right answer for 42,849 of 45,053 cases, Boa's parser for 44,841. 527 of its wrong answers are early errors that it does not see, and they have six causes: the pattern of a regular expression, which it left out on purpose; `delete` of a private member, or of a variable in more than one pair of parentheses; a private name in what a class extends; a function with a label as the body of a loop, an `if` or a `with`; which letters outside ASCII a name can have; and U+2028 in a regular expression. All six have to be closed before the check may decide anything. The rest is right code that it refuses, most of it new syntax (`using`, `import.defer`, decorators), where the parser decides.

**One check for the whole script.** It is cheap enough to run once, before the parser starts, and to leave a table: where each function with braces starts and ends, whether it is strict, whether it holds `this`, `super`, `new.target` or a direct `eval`, and which names it takes from outside. The parser jumps from the `{` to the `}` with it. The table stays with the script, so a function inside a function that is called late is not checked a second time.

**What stays to be shown, the cheapest first:**

1. *Variables.* A skipped function must say which variables of the functions around it it uses, because those cannot live in registers. `check.rs` gives every name in the body, which is never too few and mostly too many. *Experiment:* let the scope analysis treat those names as captured, skip nothing, and time the running part. If it gets slower by more than a tenth, the checker has to resolve names itself (it already knows the declarations). *Result, 22 December 2026, all 108 sites, five runs in turns:* 70.8 s of running before (62.2 to 87.2) and 72.0 s with it (63.2 to 84.9), 1.018 times; 0.7% more calls make an environment object. Under the limit. The runs differ from each other by more than the result, so the five sites with the most to lose were counted in instructions as well: 0.2% to 1.6% more (positions 135, 131, 125, 119 and 133). The raw output is not in the repository.
2. *A function that is called is read twice:* once by the checker and once by the parser. With one table for the script, one that is nested in others is not checked again for each that is called around it, only jumped over. *Experiment:* in the prototype. A function that is called on the spot, `(function () { ... })()`, is parsed at once and never checked first.
3. *The whole gain:* the prototype in the fork on the frozen list. *Result:* 1.85 times, section 5.

**What could break, and what guards it:**

- *An early error that the checker does not see* would come at the first call and not before the script starts. Guard: Test262, a test that holds the check against the parser on some ten thousand changed scripts, and generated programs: of 84 million, 97,539 were accepted by the check and refused by the parser, and every one that was listed (56,000) is right for V8. (The first plan was that a debug build stops when the parser finds an error in a body that the check accepted. That is no longer right, because the parser refuses some bodies that are right.)
- *A right script that is refused* breaks a page. Guard: when the checker refuses a body, the parser reads it and decides. The checker can then only cost time.
- *`eval` in a skipped body* can read every variable around it. The body counts as using all of them, and the scope that holds the name of a function expression is one of them (#623 is that fault without any skipping). The `eval` counts wherever it is in the body: also in a method of an object or a class, in the value of a class field and in a static block. The tests of step 3 have to hold each of these.
- *Positions* in messages of errors and `toString` must be those of the whole script.
- *A function text that is compiled many times.* `items.map(function () { ... })` in a loop makes a thousand function objects of one text. "Not compiled yet" is therefore a state of the code block that they share, never of the function object. Step 3 brings a test that counts the compiles for 1,000 closures of one text; it has to be one.
- *A late compile that fails though the text is right,* because the stack or the memory ends at that call. It throws at the call, and the code block stays as it was, so that a later call tries again. If the body uses a variable that the check did not list, that is a fault of the check, and a debug build stops.
- *A script that is made to hurt the checker.* It calls itself for each level of nesting and reads what looks like the parameters of an arrow function twice. Both have a limit, after which it refuses and the parser decides.
- *Memory:* the source is kept anyway; a function that is not called costs its place in it and no tree.

**Size:** the checker in `boa_parser`; an entry that parses one function from the middle of a script; a kind of code block that is not compiled yet, and its first call. About 3,000 to 4,000 lines with tests, in three pull requests: the checker with its tests against the parser (nothing uses it), the late compile, and the switch.

## 9. Could the graphics card do part of the work?

Issue [#1981](https://github.com/preck-dev/project-sisu/issues/1981), the owner's question of 26 December 2026.

**The answer is no, for ordinary scripts and for each of the five parts that were looked at.** A graphics card is fast when thousands of values need the same step at the same time. A script is mostly the opposite: short steps, each of which depends on the one before. Where a page does have a large even loop, ordinary compiled code on the processor finishes it in about the time that the way to the card and back takes. **The one exception is work on very large pictures (from about four million pixels), and only for a page that asks for the card itself**, through WebGL or WebGPU. That is a matter of those interfaces and not of Boa.

Three figures carry this:

- Loops of 1,000 rounds or more are **6.4%** of the work of the scripts on our heavy sites, and about 4%, by this count, has rounds that do not need each other or could be rewritten so. If the card did that part in no time at all, the scripts would be 1.04 times as fast; with all 6.4% it would be 1.07 times.
- One trip to the card and back takes **0.05 to 0.16 ms** at best. In Chrome on Windows it is about **2.5 ms**, nearly all of it because Chrome notices late that the card is done. The mean call of an array function on those sites has 4 elements.
- The four loops over pixels of section 5 take 699 to 800 ms in Boa, with making the picture. As compiled code, without making it, they take **0.7 ms on one core** with the vector instructions AVX2 and 1.7 ms without. What is missing there is compiled code, not a card.

### What others found

Read in the abstract or in excerpts, not in full, unless it says otherwise.

| Trial | Result |
| --- | --- |
| [A Python interpreter on the card](https://josefdean.co.uk/gpusnek.pdf), 2026 | One task on the 5,120 cores of a V100: 2.5 to 2.7 s. The same in ordinary Python: 3.4 s on one core, 0.42 s on 16. In C on 16 cores: 0.009 s. The author calls it "a tremendously bad idea" |
| [Java's bytecode on the card](https://users.ece.utexas.edu/~gligoric/papers/CelikETAL19GVM.pdf), 2019 | Pays for very many small, like programs at once (generated tests). A page is one program |
| [ParallelJS](https://dl.acm.org/doi/10.1145/2588768.2576788), 2014 | Up to 26.8 times faster than a browser on the processor, if the author writes the program with special building blocks |
| [ParaWeb](https://arxiv.org/html/2608.19935), 2026 | Up to 260 times with WebGPU for heavy arithmetic, up to 11.6 times with 16 threads on the processor. The author chooses the pattern here too |
| [R translated for the card while it runs](https://dl.acm.org/doi/10.1145/3050748.3050761), 2017 | 57 times on average with all start-up costs, against an interpreter, on number-crunching programs. It needs a compiler |
| [How parallel is JavaScript?](https://homes.cs.washington.edu/~luisceze/publications/fortuna-iiswc2010.pdf), 2010 | Up to 8.9 times on average in theory, but between functions and not in loops: 52% of the loops ran once or twice |
| [The same question](http://dig.cs.illinois.edu/papers/radoi_HICSS50.pdf), 2015 | In 12 heavy web applications (games, pictures) about three quarters of the loops looked at could run side by side, often only after changes to the code and the browser |

So the large gains are real, and all of them are for programs that do much arithmetic on many numbers and were written or compiled for it. Nobody was found who made ordinary pages faster this way.

### How much of a page's script is such work

The scripts of the 99 heavy sites ran in V8 (Node 22) with the stand-in for the page (`shim.js`), and V8 counted how often each piece of the source ran. A piece that runs more often than what is around it is the body of a loop. "Work" is the length of a piece times its runs: a stand-in for time, not time. Position 090 is left out: it walks without end over the stand-in. That leaves 98 sites.

| Loops of at least | Share of the work, all sites together | Mean of the sites | Middle site |
| --- | ---: | ---: | ---: |
| 10 rounds | 21.8% | 15.7% | 9.6% |
| 100 rounds | 17.0% | 9.9% | 4.0% |
| **1,000 rounds** | **6.4%** | **6.4%** | **0.2%** |
| 10,000 rounds | 4.9% | 4.7% | 0.0% |

The largest loops of at least 1,000 rounds, 87% of that work, were read one by one. Most unpack something. In compressed data and most of the hidden texts each step needs the one before. Shares of the work of all these loops:

- **9% is independent as it is written:** small tables of 32,768 entries that unpacking needs.
- **About 20% more could be rewritten easily:** bytes put together to words, and a loop that only passes time.
- **Another 20% is base64.** As written, each step needs the one before, but every 4 characters give 3 bytes on their own, and [it has been done with vector instructions](https://dl.acm.org/doi/10.1145/3132709).

Together that is about 48%. With everything that was not read counted as suitable too, it is about 61%, which is **about 4% of all work**.

What the built-in functions were given, on all 99 sites:

| | Calls | Mean size | Calls with 1,000 or more |
| --- | ---: | ---: | ---: |
| Array functions that call a function for each element | 244,542 | 4 elements | 49 |
| `sort` | 1,986 | 4 elements | 0 (the largest has 127) |
| Search, split and replace in a text | 900,579 | 76 characters | 1,841 |
| Regular expressions | 169,359 | 224 characters | 6,166 |
| `JSON.parse` | 1,754 | 9,589 characters | 164 |

**Limits of this count:** a function that a loop calls is not charged to the loop, so the 4% is a count and not an upper limit; the number of rounds is a mean; and it shows the start of a page, not its use. A page that edits pictures or runs a model is not among the sites.

### What the way to the card costs

Nothing of this was measured by us: no machine that we may use for it has a card. The figures are from public reports.

| One small job, sent and its result read back | Time |
| --- | ---: |
| [Dawn, Chrome's library, outside the browser](https://issuetracker.google.com/issues/582387826), two cards | 0.05 to 0.08 ms; 0.14 to 0.16 ms for 1 MB; 0.55 to 0.89 ms for 6 MB |
| The same library in Chrome on Windows, same report | about 2.5 ms; 0.1 ms if the result is asked for when the card is already done |
| [Another machine](https://github.com/LostBeard/webgpu-wait-latency-test) | 0.1 to 0.16 ms outside the browser, 2.9 ms in Chrome |

In our browser a content process has no access to the card. Each job would go to the first process and back as messages.

**The 2.5 ms are not the price of those messages.** By the report, Chrome's graphics process looks only every few milliseconds whether the card is done. Ours has a thread that waits for the card (`components/webgpu/poll_thread.rs`). So we would expect the first row plus the messages between the processes; that sum is not measured. And the script has to stand still meanwhile, because the next line of JavaScript may read the result.

There is a second obstacle: **JavaScript calculates with 64-bit numbers, and the language of WebGPU has none** ([open request](https://github.com/gpuweb/gpuweb/issues/2805)). Results could differ in the last digits, which a browser may not allow itself, unless Boa proves for each loop that 32 bits are enough.

### The five parts

| Part | Estimate | Reason |
| --- | --- | --- |
| Loops over pixels and typed arrays | No gain below about four million pixels | The trial below |
| Large array functions (`map`, `sort`) | Slower | 4 elements in the mean, and 49 of 244,542 calls have 1,000 or more. `map` calls a function of the page, which may do anything |
| Marking in the collector | Slower | It takes 9% of the load, so 1.1 times is the most that any way could bring. A [trial with Java](https://martinmaas.github.io/publications/maas-ismm12-gpugc.pdf) was 40 to 80% slower than the processor on real programs, and a [later one](https://arxiv.org/html/2012.06281v1) has "worthless" in its title. Boa's objects are single blocks of memory that point to each other; the card would need a copy of them all first. The collector that looks at new objects first ([#1942](https://github.com/preck-dev/project-sisu/issues/1942)) goes for the same 9% |
| Search in a text | Much slower | Position 50 makes about 515,000 calls of `indexOf`. They take 1.7 to 1.8 s since `text-search`. One trip of 0.05 ms for each would be 26 s |
| Reading JSON | No gain | All 99 sites together read 16.8 million characters, half of them in one text. A [parser with vector instructions](https://arxiv.org/html/1902.08318v7) reads about 2 GB a second on one core, so all of it would take about 8 ms. A [parser on the card](https://vldb.org/pvldb/vol18/p3216-bonetta.pdf) needs 200 to 400 MB at once to reach its speed. Making the objects stays with the processor in any case |

### The trial: the same loops on the processor

The four loops of [`pixels.js`](../measurements/boa-speed/pixels.js) in Rust, with 64-bit numbers as in JavaScript. An AMD EPYC 9V74 with 4 threads (2 cores) on a machine of GitHub, [run 51978437295](https://github.com/preck-dev/project-sisu/actions/runs/51978437295), three rounds of 200 runs, the middle one of the three medians, in milliseconds. AVX2 are the vector instructions of processors since about 2013. The Rust loops leave out making the picture, which the times of Boa hold.

| Loop | 512 x 512, plain | AVX2 | AVX2, 4 threads | 2048 x 2048, plain | AVX2 | AVX2, 4 threads |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `check` | 0.36 | 0.05 | 0.12 | 5.86 | 0.81 | 0.49 |
| `grey` | 0.75 | 0.27 | 0.21 | 11.97 | 4.39 | 2.17 |
| `blur` | 0.29 | 0.08 | 0.13 | 5.01 | 1.93 | 0.83 |
| `histogram` | 0.30 | 0.31 | 0.22 | 4.79 | 5.05 | 2.37 |
| **all four** | **1.70** | **0.71** | **0.68** | **27.6** | **12.2** | **5.9** |

- **At 512 x 512 the processor is done when the card has only just answered.** Four trips with 1 MB cost about 0.6 ms outside a browser, without the way there and without the work itself. For us the messages between the processes come on top. (In Chrome on Windows it would be 10 ms, for the late look described above.)
- **At 2048 x 2048 (16 MB) the card comes into reach.** At the 11 GB a second of the report above, 16 MB take about 1.5 ms in each direction. That is an estimate. `grey` and `histogram` could gain a little against one core; against four threads hardly anything is left.
- **The card side was not tried.** The rule of the issue was a trial if a part looks worth it, and with these figures none does.
- **Against Boa of today the card would win clearly**, some milliseconds in place of 700 to 800 (with making the picture). But the loop would first have to be translated into a program for the card, with a proof that its rounds are independent. That is a compiler, and a harder one than the one in [boa-machine-code.md](boa-machine-code.md), which would help all other loops too.

### Memory safety, and what a page could learn

These two alone would be reasons to be careful, also if it were faster.

- **It takes work out of the sandbox.** A content process cannot reach the card, so the first process, which is trusted, would hand programs made from a page's script to the card's driver. The driver is C and C++ of the card's maker, which neither Rust nor our sandbox covers. Google's security team [writes](https://chromium.googlesource.com/chromium/src/+/main/docs/security/research/graphics/webgpu_technical_report.md) that faults in graphics code are "especially useful" for getting out of Chrome's sandbox. It would need a graphics process of its own first.
- **The card's memory is shared by all programs.** On cards of several makers one program could read [what another had left there](https://arxiv.org/html/2401.16603); a [later study](https://dl.acm.org/doi/full/10.1145/3763075) found more such faults on AMD and Apple. Browsers clear memory and check every access, which costs time.
- **A page can listen.** Because all pages and programs share the card, a page can measure how busy it is. From within a browser, researchers told [when keys were pressed](https://dl.acm.org/doi/10.1145/3634737.3656283) (82 to 98% on NVIDIA), [which of 100 websites was open](https://arxiv.org/abs/2612.21982) (89 to 95%), and [the pixels of another site](https://www.hertzbleed.com/gpu.zip). If ordinary loops ran on the card, every page would have such a tool without asking. Today WebGPU is off in our browser, and pages are drawn without the card unless the user asks for it.
- **A page can take the card away from everybody.** A program that does not end makes the system reset the card, for all windows ([device-loss.md](device-loss.md)).

### What to do instead

The same wish, more work at once, is better served on the processor: the collector of #1942, cheaper calls, and vector instructions inside our own built-in functions where a profile shows a long input, as in the search for a text. Nothing of this needs the card. **Look at the question again if** WebGPU is switched on for pages, which then use the card by their own choice, or if Boa gets a compiler and a site that matters spends its time in loops over millions of numbers.

The scripts that counted and their tables are not in the repository.

## Cached reads and writes by name, within the loop (issue 2404), 30 December 2026

Positions are those of [the list of target sites](../compatibility-target-sites.csv). Figures from replays of recorded visits; the counts from a build with counters that is not merged.

### What one cached read consists of

Instructions of one read in `Context::run_simple`, stepped one by one (`boa_engine` alone, release with line tables, not `trace`). The three totals are the same before and after the change.

| Step of `a.b`, a data property that the object itself has | Instructions |
| --- | ---: |
| operands, the place's cache, the object from its register | 34 |
| borrow the object | 23 |
| borrow the cache, find the entry, compare the shape, ask whether it is still there | 48 |
| read the slot, count the reference to the value | 17 |
| give the object back | 17 |
| write the register, drop the old value | 14 |
| go to the next instruction | 13 |
| **all** | **166** |

| Step of `a[i]` | dense array | typed array (`Uint8Array`) |
| --- | ---: | ---: |
| operands, the key is a whole number, the value is an object | 36 | 36 |
| what kind of object, borrow it (and the buffer) | 12 | 27 |
| find the element: bounds, buffer bytes, element type | 17 | 37 |
| make the number a value | (in the line above) | 13 |
| give back | 11 | 8 |
| write the register, drop the old value | 11 | 11 |
| go to the next instruction | 13 | 13 |
| **all** | **100** | **145** |

In `a.b` about a quarter is the cache and the shape. The borrow flags of the object and the cache, and counting references, are a large part of the rest. No change for that is made here.

### How often the caches answer

Before the change, one replay of each. "Loop" is within `run_simple`; "handler" is answered by a cache in the opcode's handler; "not" had no answer from a cache.

| Position | Reads by name | loop / handler / not | Reads by key | loop / handler / not | Writes by name | handler / not |
| --- | ---: | --- | ---: | --- | ---: | --- |
| 14 | 17.2 million | 90 / 7 / 3 % | 12.0 million | 75 / 21 / 4 % | 6.3 million | 99 / 1 % |
| 57 | 6.1 million | 79 / 20 / 1 % | 37.6 million | 83 / 9 / 8 % | 1.6 million | 99 / 1 % |
| 89 | 20.4 million | 19 / 48 / 33 % | 60.4 million | 98.4 / 1.2 / 0.4 % | 3.4 million | 23 / 77 % |
| 95 | 8.0 million | 86 / 11 / 3 % | 28.8 million | 73 / 26 / 1 % | 0.4 million | 92 / 8 % |

Places that read by name, by the number of shapes they saw (places, and how many of the reads ran there):

| Position | 1 | 2 to 4 | 5 to 16 | more |
| --- | --- | --- | --- | --- |
| 14 | 59,015 (16.1 million) | 2,909 (0.41) | 1,397 (0.47) | 383 (0.20) |
| 57 | 19,026 (5.65 million) | 1,158 (0.28) | 183 (0.01) | 54 (0.01) |
| 89 | 44,027 (13.3 million) | 2,539 (0.52) | 504 (0.11) | 945 (6.40) |
| 95 | 27,807 (4.92 million) | 2,629 (2.85) | 587 (0.08) | 72 (0.09) |

Cycles of the reads and writes by name that no cache answered, in millions (time stamp counter, with part of the counters' own work): 14: 1,475 and 374; 57: 238 and 66; 89: 6,135 and 5,325; 95: 1,001 and 353. At 89, 6.0 million reads and 1.7 million writes of them are at places with too many shapes, with an own property: the table of `keyed-cache` can answer those.

**Position 28** (recorded the same day) is another case: of 5.1 million reads by name, 1.84 million find their property two or more prototypes up, where our caches stop, and they take most of the cycles of the reads that no cache answers. This change does not serve them. The fork's `topic/cached-further-up` does ([measured before](#members-found-further-up-the-prototypes-without-a-walk-issue-2130-27-december-2026), not at this position).

### What was changed, and by replay

The fork's `named-in-the-loop`: `o.x = v` that changes an own value, and a method of a text, are answered within the loop; a place with too many shapes asks the table of `keyed-cache`. "Three topics" is the same with `cheap-builtins` (fork pull request 212) and `fixed-names`. Script thread, each round against the build before in the same round; the runs are in [`cached-reads-visits.tsv`](../measurements/boa-speed/cached-reads-visits.tsv).

| Position | This change: instructions | time | Three topics: instructions | time |
| --- | --- | --- | --- | --- |
| 89 | -8.3, -8.5, -8.5 % | -1.6, +0.1, +3.0 % | -9.0, -9.5, -9.2 % | -10.4, -9.9, -7.5 % |
| 57 | +0.1, +0.3, +0.3 % | +11.9, +9.0, -5.0 % | -2.0, -2.1, -2.2 % | -4.0, -0.7, -12.4 % |
| 14, rounds 1 and 3 | -0.5, +1.9 % | +6.3, -1.0 % | -3.5, -3.0 % | -0.8, -8.4 % |

Round 2 of position 14 is left out: the run of the build before took another course (185 G instructions, the other rounds 228 and 222 G). Test262 with `-O`, without `trace`, is the same before and after: 43,947 passed, 8,154 failed, 1,477 ignored.

**What does not help, or is not settled.**

- At 89 the change alone takes 8% fewer instructions and no less time. With the three topics the time fell by about a tenth in these rounds; the later ones below show that this was chance, or where the compiler put the code.
- Alone, it has more mispredicted indirect branches (57: 12 to 17%, 14: 9%, 89: 8 to 11%). The three topics hold the same code and have none of that, so it looks like where the compiler puts the code; this is not shown. The time of 57 alone is within the spread of the rounds.
- At 14 and 57 the change alone brings no gain that can be told.
- Position 95 is not among the replays for instructions: its page never comes to rest.
- An add that a cache entry knows is answered within the loop too, so that a refused one is not asked twice. Setters, and adds for which the chain of prototypes has to be looked at again, stay in the handler: looking at it can give prototypes new shapes, which the loop must not do. The replays above are of the state before this, with every add in the handler.

**Position 28 by replay**, three rounds, the same three programs. The change alone takes 0.4, 0.3 and 0.3% fewer instructions, the three topics 2.4, 2.3 and 2.4%. The times of these rounds say nothing: the machine was busy (load 7 to 19).

**The tree that would land** (the three topics, the cached add in the loop, and fork pull request 213), three rounds beside the build before:

| Position | instructions | time | mispredicted indirect branches |
| --- | --- | --- | --- |
| 89 | -8.9, -8.9, -8.5 % | +1.5, +7.7, -9.8 % | +7.8, +17.0, +9.2 % |
| 57 | -1.4, -1.5, -1.5 % | +7.7, -0.5, +2.8 % | +14.4, +10.6, +14.5 % |
| 14 | +18.6, -2.5, -16.7 % | +17.2, -11.3, -16.5 % | |

The work is saved, the time is not shown to be. Round 2 of 89 ran on a busy machine (load 19 to 23). At 14 rounds 1 and 3 each compare a short course of the page with a long one; round 2 is the only fair pair. Both builds are without a recorded profile.

### Built with a recorded profile: not taken, 31 December 2026

The tree that would land and the build before it, both built with a recorded profile as the downloads are, five rounds in turns. The means of the three rounds of each position whose visits ended with a load below 6 (the load is read at the end of a visit, not at its beginning). One other replay ran beside some of them: at 89 in rounds 3 and 4, two of the three used; at 57 in round 4. Round 1 of 89 had none beside it and says the same (78.9 and 78.8 G cycles).

| Position | before: s / G cycles | with the change: s / G cycles | instructions |
| --- | --- | --- | --- |
| 57 | 11.48 / 53.1 | 11.31 / 52.4 | -2.6% |
| 89 | 17.76 / 80.3 | 17.73 / 80.8 | -8.7% |

The loss at 57 is gone. At 89 22 G fewer instructions save no cycle. **The change is not taken** (fork pull request 214 stays a draft).

### Where the cycles go at 57 and 89

Counters of the script thread, the build before (with a profile), mean of three visits; an AMD Ryzen 7 5800X. The counters, the samples and the scripts that read them are not in the repository. The time of one kind of wait is the count times a usual cost of this processor (mispredicted branch 18 cycles, load from the second cache 12, third 46, memory 350, address translation from the second table 7, table walk 40). **These are rough and overlap: they are upper bounds, not parts of a sum.** The two rows on operations held back are counted in cycles by the processor itself, not estimated.

| | 57 | 89 |
| --- | ---: | ---: |
| Cycles, G | 54.9 | 80.3 |
| Instructions, G | 103 | 262 |
| Instructions per cycle | 1.9 | 3.3 |
| Indirect branches, G (about one for each opcode that is not joined to another) | 1.54 | 4.60 |
| Cycles for each of them | 36 | 17 |
| Mispredicted branches: G, share of cycles | 0.40, 13% | 0.22, 5% |
| of them indirect, G | 0.33 | 0.08 |
| Front end had nothing to hand on | 15% | 7% |
| Data from the second cache, the third, memory | 13%, 9%, 12% | 5%, 4%, 7% |
| Data address translation | 8% | 2% |
| Operations held back, the schedulers were full: G cycles, share | 5.9, 11% | 6.8, 8.5% |
| Operations held back, no room in registers or load and store queues | 3% | 2% |

- **89 is bound by the work in the core.** None of the waits for branches, the front end or data outside the core is large. The loop of the machine holds 63% of the samples of cycles (70% with the change).
- **At 89 full schedulers are the largest wait counted, and the change raises it:** from 6.8 to 9.5 G cycles (8.5 to 11%), higher in all three rounds. At 57 it goes from 5.9 to 5.5 G (11 to 10%). Full schedulers mean operations waiting to run, as they do behind a chain of results; the counter does not name what they wait for.
- **57 waits.** Mispredicted indirect branches, data beyond the first cache and the front end are each more than a tenth. In the samples of mispredicted branches, `Context::run` has 61%, a call 9%; within the loop "go to the next instruction" has 9.5%, `GetName` and the jumps to handlers 9% each.
- **The saved work at 89 was not what set the pace.** With the change, property reads fall from 19 to 12% of the samples, and the share of "go to the next instruction" rises from 14 to 23%. The samples gather on the one instruction after the load from the jump table (8 to 14%). This shows where the processor's waiting is counted, not its cause. By reading the machine code, the place in the bytecode stays in a processor register on this way, so the loads of one dispatch should not wait for those of the one before. One visit with each program for the samples.
- **Not looked at:** loads that could not take their data from a store just before them: 2.5 G such events at 89 (1.9 G with the change), about 0.5 for each indirect branch. The registers of the machine live in memory, so this can matter; where they happen was not sampled, and their cost is not known here.

**What kind of change can save time.** At 89, probably one that shortens a chain of work in which each step waits for the last, not one that removes instructions beside it: fewer instructions saved nothing, and the schedulers were full more often. This is a guess, not a result; which chain it is, is not known. At 57, also probably: fewer mispredicted indirect branches and data that stays nearer. A count of instructions does not tell either.

**The cheapest trial of whether the dispatch sets the pace** (made since: [the next section](#what-sets-the-pace-of-the-loop-two-trials-issue-2453-31-december-2026)). Make the chain longer by a known amount: four additions of zero, each on the result of the one before, between the load of the opcode's byte and the load from the jump table (inline assembly, in a throwaway branch only). Build it and the unchanged tree with a profile, replay 89 five times each in turns. At 4.6 G dispatches this is 18 G more cycles, a fifth of all, if the chain sets the pace. The extra instructions alone cost about 3 G (4%) on a core that takes six in a cycle. A rise near a fifth: every cycle taken out of the dispatch is worth about 6% at 89, so try loading the next handler's address early or joining opcodes. A rise near 4% or less: loading the next handler's address early is not worth trying. This says nothing on joined opcodes, which also save the decoding of operands and mispredicted branches; the trial measures neither.

## What sets the pace of the loop: two trials (issue 2453), 31 December 2026

Positions 57 and 89, replays of the recorded visits, an AMD Ryzen 7 5800X. Three programs, each built with its own recorded profile: the tree with the Boa of fork pull request 213 (**before**), and two throwaway changes to that Boa, which are not merged. Every visit is in [loop-trials.tsv](../measurements/boa-speed/loop-trials.tsv). The traces, the samples and the scripts that read them are not in the repository.

- **Longer chain:** the trial described above, four additions of zero between the load of the opcode's byte and the load from the jump table (seen in the machine code).
- **Frame in place:** an ordinary call writes its call frame straight into its place in the list of frames. Before, the frame is put together on the stack and then copied. The engine's tests pass with it.

### Loads that could not take their data from a store

The processor's counter for such loads (event `0x24`, mask `0x02`), script thread, three visits: **2.5 G at 89** and **1.6 G at 57**.

**Where they are.** Samples on this counter were tried first. They fall like samples of cycles (at 89, 57% in the loop, most on the instruction after the load from the jump table), so they seem to be taken some way after the load, and they were not used. Instead, short windows of the script thread were run one instruction at a time, and each load was compared with the stores of the 100 instructions before it. A small program on the same processor showed the rule that was applied: a stored value is handed on only if the load begins where the one store begins and is no wider.

**This finds only a part of what the counter counts:** 3.5 for a thousand instructions at 89, about 0.9 G of the 2.5 G, and 4.4 at 57, about 0.45 G of the 1.6 G. The rest has no known place. The counter may count one load more than once; this was not checked. These traces are of one visit for each position, with an earlier build with a profile.

| Share of the loads found, by function | 57 | 89 |
| --- | ---: | ---: |
| A call (`handle_call`) | 34% | 6% |
| The C library (copies) | 17% | 27% |
| `ordinary_get` | 9% | below 1% |
| The parser, many functions | 4% | 26% |
| The browser's timers and messages | below 1% | 25% |
| The loop itself (`Context::run`) | 2% | 0.7% |

By opcode (the last one dispatched in the window; approximate, since the script that reads the traces also counts a jump through a table on a value's type as a dispatch): at 57 a call 35%, `GetFunction` 12%, `GetPropertyByValue` 10%, none 30%; at 89 none 87% (outside the loop, mostly parsing, timers and messages), a call 6%, `GetFunction` 2%.

| Where | What does not fit |
| --- | --- |
| A call | The frame is stored on the stack in fields of 4 and 8 bytes and then copied with loads of 8 and 16: a value written in two halves and read in one |
| Timers and messages | 8 bytes stored, 16 loaded; 16 stored, 8 loaded from the middle; 16 stored, 16 loaded a few bytes beside |
| C library | 32 bytes stored, 32 loaded 8 to 24 bytes beside |
| Parser | 16 bytes stored, 4 or 8 loaded from inside them |

A value of JavaScript is one word of 8 bytes in this build, and the loop's loads and stores of registers showed almost none of these. Because the samples could not place the events and the traces find only a part, this does not rule the registers out.

**The trial mends a call**, the largest place in the engine at 57. At 89 it is not: the parser, the timers and messages and the C library's copies are each much larger. Traced at 57, the share of `handle_call` falls from 35% to 12% of the loads found, and all loads found from 4.8 to 3.7 for a thousand instructions. The counter falls from 1.57 to 1.34 G at 57 (all three visits lower). At 89 no visible fall was to be expected, since a call's 6% of the 0.9 G found is about 0.05 G. The counter rose there, from 2.49 to 2.82 with the change (2.61 to 3.05); why is not known.

### Results

Cycles of the script thread in G, five rounds in turns, the order rotating, each round begun at a load of 6 or lower. The interval is of the differences within a round (95%).

| | 57 | 89 |
| --- | ---: | ---: |
| Before | 56.4 (51.6 to 59.6) | 88.6 (85.5 to 89.7) |
| Longer chain | 55.5, -1.6% ± 9.9 | 90.2, +1.8% ± 4.5 |
| Frame in place | 52.8, -6.5% ± 7.6 | 86.0, -2.9% ± 6.0 |

**The load was not even.** It was 6 or lower when each round began, but at the end of a visit it was on average higher for the unchanged program in these five rounds: at 57, 8.7 before, 5.2 with the longer chain and 6.2 with the frame in place; at 89, 7.4, 5.8 and 6.0. That favours both changes.

The three visits that counted failed loads also give cycles, with every counter on and at a lower load (1.4 to 4.2 at the end of a visit): the frame in place took -2.3% at 57 and -3.3% at 89, and was lower in 3 of 3 pairs at each.

Times move the same way (the frame in place: -6.7% at 57, -2.8% at 89). The longer chain runs 15.0 G more instructions at 89; the frame in place runs as many as before.

**The frame in place was then run for five more rounds**, against the unchanged program only, the two in turns. Over all ten: -3.1% ± 7.5 at 57 (lower in 8 of 10) and -2.0% ± 4.4 at 89 (lower in 7 of 10). In the last round other work on the machine started after the round had begun (load up to 18, one visit at 73 G cycles). Without that round, chosen after seeing it: -6.2% ± 3.7 at 57 and -3.3% ± 3.7 at 89.

**The dispatch does not set the pace at 89.** The 15.0 G more instructions are four for each of about 3.7 G dispatches. If the dispatch set the pace, the longer chain would have cost about as many cycles, 15 G or 17%. It cost 1.6 G, with an upper end of about 6%. At 57 the trial cannot tell: the same count expects 7% (4.1 G), and the result is -1.6% ± 9.9. By the reading fixed above, loading the next handler's address early is not worth trying. Joined opcodes are not judged by this.

**The frame in place shows no gain beyond the spread** in the rounds as planned. It does what it was made for (fewer failed loads in a call, at 57), and the cycles lean the expected way.

### What is worth building

**Build the call frame in its place, and measure it again; it is a small change with a modest gain to expect: about 2% to 6% of the script's cycles at 57, and 0% to 1% at 89.** The figure for 89 is from the places found: about 0.05 G loads at some 14 cycles each is under 1% of the cycles there. The -2.9% measured at 89 is within the spread. Neither figure is proven: by the rule for a change of speed (cycles fall beyond the spread at a site and rise nowhere), the first five rounds would not land it. The kind of change is a value or a record written once, where it is read, without a copy in between. It should not be expected to help where no calls are made.

**The next suspect at 89** is the way of a value from one opcode to the next through the registers in memory: a store and, a few instructions later, a load that waits for it, also when the value is handed on. This is a guess. The traces do not measure it, since such loads do not fail. A trial would keep the result of one opcode in a processor register for the next in one frequent pair, and read the cycles.
