<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The sites that are much later on Boa, two days later

- **Status:** measured; nothing in the browser changes.
- **Date:** 30 December 2026
- **Issue:** [#561](https://github.com/preck-dev/project-sisu/issues/561). It repeats [late-sites.md](late-sites.md) of 28 December with the pin `52c01cd1`. The pin after it, `7d0bee8d`, landed on the same morning and is **not** in these figures.

**In short.**

- **Before and after:** 12 of the 17 sites can be compared. Until they can be used they need 165.0 s with the Boa of 28 December, **148.2 s with the pin `52c01cd1`**, and 93.6 s with SpiderMonkey, all added up. The gain is 16.8 s, give or take 4.5.
- **Most of it is the running of scripts** (61.0 to 51.9 s). Collections fell from 7.2 to 4.7 s, reading from 11.9 to 10.4, built-ins from 12.7 to 11.1.
- **Next:** first a build with a recorded profile (10 to 16 s, calculated; **measured later the same day: 18.6 ± 4.3 s**), then compiled code kept for the next visit (at most 8 s, on later visits only). The three steps after them are about 1 s each.
- **The largest cause has no step.** The loop and the plain opcodes are 34 of the 148 s, and nothing on the list takes a large part of that away.
- **The goal of #561, 100 times, is not in reach** by any way that is known ([section 3](#3-the-goal-of-561)).

## 1. Before and after

Seconds until the page can be used, **Boa of 28 December / Boa with the pin `52c01cd1` / SpiderMonkey**, means of three visits each. All three were visited in turns on the same quiet machine, so "before" is measured anew and is not the table of 28 December. The parts are those of the page's script thread, as in [late-sites.md](late-sites.md#1-by-site).

| Position | Usable | Reading | Running | Built-ins | Collections | DOM | Style, layout | Waiting |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 14 | 26.6 / 22.4 / 5.7 | 1.5 / 1.4 / 0.9 | 17.9 / 14.7 / 1.1 | 1.4 / 1.3 / 0.1 | 2.0 / 0.8 / 0.2 | 0.8 / 0.8 / 0.3 | 0.5 / 0.5 / 0.3 | 2.6 / 2.9 / 2.5 |
| 28 | 23.8 / 21.7 / 12.5 | 1.4 / 0.9 / 0.7 | 6.4 / 6.1 / 0.9 | 2.8 / 2.0 / 0.1 | 1.0 / 0.8 / 0.1 | 4.9 / 3.4 / 1.9 | 1.4 / 1.5 / 1.5 | 5.7 / 6.8 / 6.9 |
| 95 | 16.2 / 14.1 / 14.8 | 0.6 / 0.6 / 0.4 | 3.2 / 2.9 / 0.8 | 0.7 / 0.7 / 0.0 | 0.4 / 0.3 / 0.2 | 0.7 / 0.6 / 0.9 | 2.4 / 2.0 / 3.6 | 8.1 / 6.8 / 8.6 |
| 100 | 17.0 / 14.9 / 6.2 | 1.1 / 1.2 / 0.7 | 8.9 / 7.6 / 1.3 | 2.5 / 2.2 / 0.1 | 1.2 / 0.8 / 0.2 | 0.5 / 0.5 / 0.4 | 0.4 / 0.4 / 0.5 | 2.3 / 2.1 / 2.9 |
| 63 | 10.1 / 9.5 / 4.1 | 1.0 / 1.0 / 0.5 | 2.4 / 2.0 / 0.3 | 1.1 / 0.9 / 0.0 | 0.4 / 0.4 / 0.0 | 0.4 / 0.4 / 0.3 | 0.5 / 0.5 / 0.4 | 4.3 / 4.1 / 2.6 |
| 22 | 3.1 / 2.9 / 2.9 | 0.4 / 0.4 / 0.4 | 0.7 / 0.5 / 0.4 | 0.1 / 0.1 / 0.0 | 0.1 / 0.1 / 0.1 | 0.1 / 0.1 / 0.1 | 0.1 / 0.1 / 0.1 | 1.6 / 1.5 / 1.7 |
| 80 | 14.1 / 11.3 / 7.1 | 0.7 / 0.7 / 0.4 | 6.4 / 4.3 / 0.7 | 0.8 / 0.7 / 0.1 | 0.3 / 0.2 / 0.1 | 0.4 / 0.4 / 0.3 | 0.3 / 0.3 / 0.3 | 5.2 / 4.7 / 5.2 |
| 77 | 10.7 / 10.2 / 5.0 | 0.4 / 0.4 / 0.3 | 3.7 / 3.3 / 0.9 | 0.7 / 0.7 / 0.0 | 0.2 / 0.2 / 0.1 | 0.1 / 0.1 / 0.1 | 0.1 / 0.2 / 0.2 | 5.4 / 5.3 / 3.4 |
| 99 | 12.8 / 12.6 / 8.7 | 1.8 / 1.7 / 1.2 | 3.7 / 3.4 / 0.9 | 0.9 / 1.0 / 0.1 | 0.9 / 0.5 / 0.2 | 0.8 / 0.9 / 0.8 | 1.3 / 1.6 / 1.6 | 3.4 / 3.5 / 3.8 |
| 84 | 9.5 / 9.2 / 5.8 | 0.9 / 0.8 / 0.7 | 3.5 / 3.0 / 0.5 | 0.7 / 0.6 / 0.1 | 0.3 / 0.2 / 0.1 | 0.6 / 0.6 / 0.6 | 1.1 / 1.1 / 1.2 | 2.3 / 2.7 / 2.5 |
| 94 | 12.0 / 11.1 / 14.6 | 1.4 / 0.6 / 0.4 | 0.7 / 0.6 / 0.2 | 0.1 / 0.1 / 0.0 | 0.1 / 0.1 / 0.0 | 0.2 / 0.2 / 0.2 | 0.1 / 0.1 / 0.2 | 9.3 / 9.4 / 13.4 |
| 56 | 9.2 / 8.6 / 6.2 | 0.7 / 0.7 / 0.5 | 3.5 / 3.5 / 0.6 | 0.9 / 0.8 / 0.1 | 0.4 / 0.3 / 0.1 | 0.2 / 0.1 / 0.1 | 0.3 / 0.2 / 0.3 | 3.1 / 2.8 / 4.4 |
| **All 12** | **165.0 / 148.2 / 93.6** | **11.9 / 10.4 / 7.0** | **61.0 / 51.9 / 8.7** | **12.7 / 11.1 / 0.8** | **7.2 / 4.7 / 1.3** | **9.6 / 8.2 / 6.0** | **8.6 / 8.6 / 10.1** | **53.3 / 52.7 / 58.0** |
| **Change on Boa** | **-16.8 ± 4.5** | **-1.5 ± 0.1** | **-9.1 ± 3.2** | **-1.6 ± 0.2** | **-2.5 ± 0.3** | **-1.4 ± 0.2** | **-0.1 ± 0.6** | **-0.6 ± 1.9** |

"±" is the standard error, worked out from the spread of the visits.

- **Three visits are few.** 14 does one of two amounts of work: 18.0, 24.1 and 25.0 s now, 21.1, 29.3 and 29.4 before. At 80 one of the three visits before took 17.1 s, the other two 12.6 and 12.7; that one visit makes 1.5 of the 16.8 s.
- **Where the running of scripts got shorter:** the opcodes outside the loop (20.9 to 14.4 s), adding properties (3.9 to 2.0) and other writes by name (1.5 to 0.2). The loop itself and the calls did not (19.4 and 19.6 s; 10.7 and 11.0).
- **At 94, 95 and 22 Boa is no later than SpiderMonkey** in these visits. Most of the time at 94 and 95 is waiting, and SpiderMonkey's single visits there took between 9.7 and 19.9 s.

### Five sites are left out of the sums

| Position | Usable: before / now / SpiderMonkey | Why |
| ---: | ---: | --- |
| 78 | 15.1 / 5.1 / 5.5 | Now "usable" comes before the page's long scripts, on 28 December's Boa after them |
| 26 | 9.0 / 1.9 / 1.7 | The same: 0.5 s of running scripts now, 5.6 before |
| 36 | 16.5 / 13.2 / 5.3 | The same in one of three visits now (8.2 s; the others 15.0 and 16.3) |
| 40 | 11.8 / 8.4 / 8.6 | Two kinds of visit on Boa and on SpiderMonkey, about 6 and about 10 to 12 s |
| 89 | 3.9 / 3.6 / 0.8 | Every visit ended on a page of 24 to 27 elements and about 100 letters. This is not the page of 28 December |

A page counts as usable at the first of three quick answers in a row ([`visit.py`](../../measurements/boa-sites/visit.py)), and the visit ends there. That is about what a person notices, but it does not say how much work was done. **With all 17 sites the sums are 221.4 / 180.4 / 115.4 s. Do not quote them as a gain of 41 s:** 24 of these come from the five sites, mostly because less of the page is in the visit. The table of 28 December (219.8 against 105.6 s) holds the same fault at 78 and 26.

### The same work, counted for 40 seconds

So 14, 26, 36 and 78 were also visited for a fixed 40 s, however early they answered ([`window.py`](../../measurements/boa-speed/pages/window.py)). Seconds in which the page's thread computed; the scripts' long work ended before 35 s in every visit. Two visits each:

| Position | Boa, 28 December | Boa now | SpiderMonkey without compilers | SpiderMonkey |
| ---: | ---: | ---: | ---: | ---: |
| 14 | 28.0 | 23.9 | 29.5 | 5.5 |
| 26 | 14.8 | 10.3 | 10.2 | 2.7 |
| 36 | 14.3 (one visit) | 13.8 | 10.6 | 6.5 |
| 78 | 10.1 | 9.5 (one visit) | 6.0 | 6.0 |
| **All four** | **67.2** | **57.5** | **56.3** | **20.7** |

- **The real gain at 26 is 4.5 s and at 78 less than one,** not the 7 and 10 s that "usable" shows.
- **Over these four sites Boa computes as long as SpiderMonkey without its compilers:** less at 14, the same at 26, more at 36 and 78.
- **Two visits are left out:** in one at 36 (old Boa) and one at 78 (now) the page did not load its large scripts. That leaves one visit there, so differences below a second say nothing.

## 2. The next five steps

By expected gain over the 12 sites, out of today's 148.2 s. The gains overlap and must not be added up.

| Order | Step | Expected gain | Who measured what | What it needs |
| ---: | --- | --- | --- | --- |
| **1** | **A build with a recorded profile** ([#751](https://github.com/preck-dev/project-sisu/issues/751)) | **Measured on 30 December with the pin `7d0bee8d`: 18.6 ± 4.3 s,** from 161.0 to 142.5 s, less at each of the 12 sites, three visits each ([loop-and-opcodes.md, section 1](../boa-machine-code/loop-and-opcodes.md#1-spidermonkey-without-its-compilers-at-the-same-12-sites)). Before that 10 to 16 s, calculated: the page's thread computes 95.5 s, 87.0 without style and layout, and those take 1.13 to 1.22 times less. **Only about 5 s** if the browser gains no more than the window does with SpiderMonkey (1.06) | Issue 751: Boa's scripts 1.22 times on Linux with our own training, 1.13 on Windows; the window with SpiderMonkey 1.06 to 1.10 ([boa-speed.md](../boa-speed.md), "The build with a recorded profile"). The whole browser on Boa: the visits named on the left | No change in the engine; the release build does it already |
| **2** | **Compiled code kept for the next visit** | **Later visits only. At most 8 s about an hour later and 5 s a day later:** reading is 10.4 s, times the share of the scripts that are the same, times 0.9. Nothing on a first visit | Same text: 85.2 % of the bytes after about an hour on the 17 sites (this page), 54.8 % after a day on 99 sites ([boa-speed.md](../boa-speed.md)). Taking finished code costs about a tenth of reading it: 191 against 2,246 ms at 78 ([same-text.md](same-text.md)) | See [below](#compiled-code-kept-for-the-next-visit) |
| **3** | **Calls: fewer opcodes for each call,** second round | **About 1 s,** an estimate. Calls and returns are 11.0 s. The first round (fork pull request 199, in the pin `52c01cd1`) took 1.1 % of the instructions at 14, 3.4 % at 26 and 4.5 % at 57, and no gain of time shows for it in these visits | The count of a call opcode by opcode ([spike of issue 2245](https://github.com/Preckster/boa/blob/spike/lean-call-2245/spike-2245/README.md)): about 850 of its 1,100 instructions are the steps around the frame; [after-switch.md, section 5](../boa-machine-code/after-switch.md#5-recommendation) | A new count after the first round, then small changes without `unsafe` |
| **4** | **Four built-ins:** `Array.from`, taking the arguments off the stack, `concat`, the flags of a regular expression | **About 1 s,** an estimate: half of the 2.4 s that they take over all 17 sites (0.8, 0.7, 0.6 and 0.4) | This page. Why each is dear has not been looked at | A look at the causes, then small changes without `unsafe` |
| **5** | **`instanceof`** | **At most 1.1 s, all of it at 28.** It takes 1.3 s over the 12 sites | This page. More than half of it is looking up properties along the prototypes | A short way for the usual case, that nobody has replaced `Symbol.hasInstance` |

**Already done or in work, so not in the list:**

- **The pin `7d0bee8d`,** in the browser since this morning: at 78 a replay takes 6.7 s of script instead of 8.8, and 89 needs 3.7 % and 99 3.2 % fewer instructions ([shorter-step.md](../../measurements/boa-speed/shorter-step.md)).
- **Writes after the last element of an array** ([#2331](https://github.com/preck-dev/project-sisu/issues/2331), fork pull request 211, open): 2.1 % fewer instructions at 26 and 0.4 % at 14.

### The causes that were asked about

Seconds on Boa, before and now. The figures of 28 December are of another run, so "before" is the old Boa in these visits.

| Cause | 17 sites, 28 December | 17 sites, before / now | 12 sites, before / now | What to do |
| --- | ---: | ---: | ---: | --- |
| Other built-ins | 8.9 | 9.3 / 7.0 | 7.4 / 6.1 | Step 4. The rest is spread over more than 30 functions, none above 0.5 s |
| Regular expressions | 3.1 | 3.2 / 2.7 | 2.4 / 2.3 | Nothing but the flags of step 4. Their own search is 0.6 s |
| Young collections | 5.6 | 4.4 / 3.8 | 3.4 / 3.3 | No step of its own. 37 to 39 % of them is dropping the dead ([collector-waits.md](collector-waits.md)), so 1.3 s at most |
| Style and layout at 95 | 5.5 | 2.4 / 2.0 | the same | Nothing: SpiderMonkey's visits need 3.6 s there. The 5.5 s came from a single visit |

The 17-site figures "now" hold less work at 78, 26, 36 and 40 (section 1). Read the 12 sites.

### Compiled code kept for the next visit

- **First in memory only, for as long as a site has a tab open** (idea E in [boa-speed.md, section 7](../boa-speed.md#7-inventions)). Nothing goes to disk, so it leaves no trace of a private window; a private window has a store of its own that ends with it. The gain on the second page of a site is not measured: the 85.2 % are the same address opened again.
- **On disk only after that, and with these rules:** kept apart by top-level site, so that no site can find out from the time a script takes what another site has loaded. Never written and never read by a private window. Deleted together with the site's other data. Checked before use, because the engine trusts its bytecode: today nothing checks bytecode before it runs. That check is not written, its cost is not in the 0.9 above, and it needs a security review.
- **What it does not bring:** the running of scripts, 51.9 s, stays as it is.

### No use any more

| What | Why | Measured in |
| --- | --- | --- |
| Style and layout at 95 | Boa needs no more than SpiderMonkey | Section 1 |
| Fewer full collections | 1.4 s are left of 3.9 at the 12 sites | Section 1, [collector-waits.md](collector-waits.md) |
| A cache for members further up the prototypes | 3 % nowhere, also not at 28, where nearly all reads that no cache answers are of that kind | [boa-speed.md, section 5](../boa-speed.md) (issue 2298) |
| Frames that borrow instead of counting | Calls got 1 to 6 % slower | [after-switch.md, section 5](../boa-machine-code/after-switch.md#5-recommendation) |
| A frame written in place on the value stack | Judged not worth building with the spike above; designed, never built. The whole frame is 250 of the 1,100 instructions of a call, so 2.5 s at the very most, for one large change of every user of the frame and of the collector's rules | [Spike of issue 2245, sections 5 and 6](https://github.com/Preckster/boa/blob/spike/lean-call-2245/spike-2245/README.md) |
| Two opcodes as one; fewer checks by `unsafe` | About 0.5 % at 14 and 26; hardly fewer instructions | [shorter-step.md](../../measurements/boa-speed/shorter-step.md) |
| The syntax check on another thread | The load is about 5 % shorter, the first paint is not | [boa-speed.md](../boa-speed.md), "Tried and not merged" |
| Shipping compiled libraries; a picture of the memory | 1.2 times at most for over 20 MB; 4.8 % of the time on the next day | [boa-speed.md, section 7](../boa-speed.md#7-inventions) |

## 3. The goal of #561

**What is reachable without machine code is the neighbourhood of SpiderMonkey without its compilers, and not 100 times.** The goal is 3.1 s on the frozen benchmark (99 sites, first visit), where the first Boa needed 306.4 s. The pin `52c01cd1` needs 41.5 s, SpiderMonkey 37.9 s without its compilers and 28.4 s with them, all in processor time. So the goal is nine times faster than SpiderMonkey *with* machine code, and no way to it is known, with or without machine code. On the benchmark Boa's distance to SpiderMonkey without compilers fell from 1.15 to 1.10 times since 28 December, about 5 % less time; at the 12 sites the time until usable fell by 10 %. One or two more steps of this size would bring Boa level with SpiderMonkey without its compilers. To reach 3.1 s it would take about 25 steps of 10 %, or 50 of 5 %, if each found as much as the last. They will not: of the five steps above only the first is that large, and it can be taken once.

- **SpiderMonkey without compilers is no hard floor.** V8 without its compilers ran the scripts of whole visits in 7.1 s against Boa's 24.7 at 14, 3.7 against 11.1 at 26 and 8.5 against 13.1 at 57 ([after-switch.md](../boa-machine-code/after-switch.md); an earlier Boa). If Boa came as near, the 12 sites would need about 117 instead of 148 s. That is a calculation from three sites, and the steps to it are not known: the loop and the plain opcodes, 34 s, are the largest part of it.
- **A person would still wait longer than with SpiderMonkey and its compilers,** which needs 94 s at these sites, 58 of them waiting.
- **Recommendation:** keep 100 times as a direction and measure the steps by the seconds until a page can be used, against SpiderMonkey. Whether the goal itself is changed is the owner's decision.
- **Do not read the benchmark's 46.8 s of 28 December against 41.5 as the gain.** SpiderMonkey was 7 % faster in this run as well (30.6 and 28.4 s), so only the ratios are compared.

## 4. How it was measured

- **Machine:** the build machine on Google, Linux x86-64, with no other job on it. The script that makes the visits looked for processes of other jobs before and during each visit, and made a visit again if it saw one (that was one visit, at 28).
- **Five earlier rounds are not in the tables,** because another job ran beside them. They say the same in kind and less in size: 152.3 to 142.1 s at the same 12 sites, a gain of 10.2 ± 3.4 s. The two gains differ by no more than their errors allow. **All engines were 4 to 9 % faster in those rounds,** SpiderMonkey too (84.8 against 93.6 s), so the other job did not slow them down. Why the quiet hour was slower is not known; compare only within one series.
- **Builds:** servoshell, release, without a recorded profile. "Now": `dev` at `e57a170ddf`, Boa `52c01cd1`. "Before": `dev` at `0deb020a60`, Boa `2e919639`; that is the engine of [late-sites.md](late-sites.md), with a slightly later browser around it. SpiderMonkey: `dev` at `e57a170ddf`; without its compilers it is the same program with `js_disable_jit`.
- **So "before and after" holds everything that changed in the browser between the two commits,** not the engine alone.
- **Visits:** live, one at a time, the engines in turns, [`until_usable.py`](../../measurements/boa-speed/pages/until_usable.py). The browser ran as an ordinary user, only the sampler as root.
- **Causes:** [`causes.py`](../../measurements/boa-speed/pages/causes.py), with `--old` for the earlier Boa.
- **Same text:** two recordings of each site about an hour apart, compared by [`same_scripts.py`](../../measurements/boa-speed/pages/same_scripts.py).
- **Figures:** [`until-usable-20261230.tsv`](../../measurements/boa-speed/until-usable-20261230.tsv), every visit of the tables by cause; [`until-usable-20261230-beside.tsv`](../../measurements/boa-speed/until-usable-20261230-beside.tsv), the five rounds beside another job; [`same-scripts-20261230.tsv`](../../measurements/boa-speed/same-scripts-20261230.tsv); [`until-usable-20261230-40s.tsv`](../../measurements/boa-speed/until-usable-20261230-40s.tsv), the visits of 40 s; [`first-visit-20261230.tsv`](../../measurements/boa-speed/first-visit-20261230.tsv), the frozen benchmark, five runs.

**Not done:** Windows; visits with the pin `7d0bee8d`; a build with a recorded profile; memory; SpiderMonkey without its compilers on the quiet machine, but for the visits of 40 s and the benchmark. All but Windows and memory was measured later the same day: [loop-and-opcodes.md, section 1](../boa-machine-code/loop-and-opcodes.md#1-spidermonkey-without-its-compilers-at-the-same-12-sites).
