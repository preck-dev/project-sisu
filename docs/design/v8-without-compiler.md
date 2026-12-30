<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Why V8 without its compiler loads the sites' scripts faster than Boa

- **Status:** research with three proposals. Nothing in the browser changes.
- **Date:** 30 December 2026
- **Issue:** [#561](https://github.com/preck-dev/project-sisu/issues/561). It takes apart the table of [v8-blood.md](v8-blood.md#the-scripts-of-the-target-sites).
- **Tools and every figure:** [`v8-without-compiler/`](v8-without-compiler/README.md)
- **What was measured:** Boa at `ef9bd58b`, the pin of `dev` on 30 December before #2393, **with** a recorded profile as in a release; V8 16.2.97 with `--jitless`

**In short.**

- **With its profile Boa needs 1.71 times V8's processor time** for the steps that end without an error (1.66 to 1.83 in five rounds, 98 sites), **and 1.85 times for all steps** (1.79 to 2.01).
- **One script makes the difference between the two.** It is the same at nine sites, stops with an error only because of our stand-in for the page, and takes a quarter of Boa's time for all steps. Nearly all of that is one loop over its own text ([section 2](#the-one-script)).
- **Without that script, half of the gap is reading in full:** scanning and parsing what is compiled at once, and functions at their first call. 30 % is the interpreter, a tenth the scopes. **With it, the interpreter is half of the gap** and reading in full 36 %.
- **V8 does not leave more for later.** Its largest trick is to only check a function until it is called. Boa does that too since #2140 and #2249, for about the same share of the text. But Boa checks the whole text first and then reads a fifth of it a second time; V8 reads each character once while a script loads.
- **What V8 does better is the price of each character it reads in full:** 30 ns against 80 while a script loads. For the scanning alone it is 8 against 39. Boa's own check scans at 6.
- **Three proposals:** smaller nodes in the syntax tree (1 to 2 % measured, 1 to 4 % expected), the check's scanner for the parser too (4 to 7 % expected, 8 at the most), the scopes in one walk (2 to 3 % expected). Together they would bring 1.71 to about 1.5 to 1.6, not to 1.
- **For the interpreter there is no new proposal, but an order:** the cheaper call that is already proposed elsewhere should come before the third of these.
- **The opcode for array patterns is not among them.** All opcodes of iteration together are 1.1 % here, and most of that is `for`-`in`. The [count of #2426](v8-blood.md#counted-afterwards-ideas-1-and-2) in whole visits says the same.

## 1. The gap

Processor time of the script's own thread, because the machine was shared (a load of 20 to 25). The programs ran in turns, five rounds. Position 90 is left out, as before.

**Two sums.** 5,626 of 6,393 steps ended well everywhere; they are the counted steps, as in the older table. The other 767 throw an error in both engines in every round. The stand-in for the page may be what stops them, so leaving them out is fair, but they are not small: 36 % of Boa's time.

| Milliseconds, median | 98 sites | 14 | 22 | 36 | 78 | 95 | 100 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Boa, recorded profile | 30,997 | 649 | 222 | 741 | 113 | 330 | 419 |
| V8 `--jitless` | 18,144 | 360 | 157 | 331 | 66 | 149 | 299 |
| *Boa, all steps* | *48,535* | *654* | *263* | *741* | *168* | *506* | *493* |
| *V8, all steps* | *26,207* | *363* | *199* | *331* | *94* | *294* | *344* |

| Steps | Boa | V8 | Ratio |
| --- | ---: | ---: | ---: |
| Counted | 30,997 | 18,144 | 1.71 |
| Those that throw | 17,548 | 8,072 | 2.17 |
| *of these: one script at nine sites* | *12,464* | *4,820* | *2.59* |
| All | 48,535 | 26,207 | 1.85 |
| All without the one script | 36,071 | 21,387 | 1.69 |

- **The ratio is firm, the seconds are not.** The load moves both sums by up to a sixth from round to round, and the ratio of a round much less. So compare the ratios with the older table, not the seconds.
- **V8's start is not in its time,** nor is Boa's. Both are counted from the moment the program is ready for the first script. So V8's start snapshot explains nothing here.
- **V8's helper threads explain nothing either:** all its threads together need 5 % more than the script's thread, and with `--single-threaded` it is 2.5 % slower.

## 2. Where the time goes

One sample for each millisecond of processor time, four rounds. Each sample goes to one kind of work, by the names of the functions on the stack. Sampling makes both a little slower, so the sums are higher than above.

| Milliseconds, 98 sites, counted steps | Boa | V8 | Difference | Share of the gap | Share with all steps |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Reading in full, while loading** | 7,001 | 2,212 | 4,789 | 30 % | 20 % |
| **Reading in full, at first calls** | 4,725 | 1,443 | 3,282 | 21 % | 15 % |
| *of these two: scanning* | *5,689* | *1,222* | *4,467* | *28 %* | *20 %* |
| **Interpreter** | 7,661 | 2,703 | 4,958 | 31 % | **49 %** |
| **Scopes** | 2,088 | 317 | 1,771 | 11 % | 8 % |
| Built-ins | 2,100 | 1,194 | 906 | 6 % | 5 % |
| Collections | 940 | 318 | 622 | 4 % | 4 % |
| Compiling to bytecode | 3,570 | 3,229 | 341 | 2 % | 2 % |
| Literals and closures | 659 | 447 | 212 | 1 % | 2 % |
| Properties that no cache answers | 781 | 721 | 60 | 0 % | 0 % |
| Quick check of functions | 5,581 | 6,362 | -781 | -5 % | -4 % |
| Text of the script, the shell, no rule | 650 | 1,001 | -351 | -2 % | -1 % |
| **All** | **35,753** | **19,948** | **15,805** | **100 %** | **100 %** |

With all steps the gap is 27,682 ms (56,492 against 28,810). The interpreter has 13,627 of it (21,509 against 7,882), reading in full 9,877 (14,330 against 4,453).

### The one script

498,285 bytes, SHA-256 `51e38db2a1cb...`, the same text at the positions 47, 125, 143, 171, 173, 174, 182, 184 and 187. In the samples it takes 14,965 ms on Boa and 5,403 on V8; 13,119 and 4,925 of that are the interpreter.

- **What it looks like: a check for bots.** Its names and texts are scrambled, it holds an interpreter of its own with a program in base64, and it computes a hash of its own text, so that it notices when somebody changed it. It does not name its maker.
- **Where the time goes: into that hash.** The loop goes round 528,703 times, once for each character, and takes about 95 % of the script's time on Boa. Each round is a chain of twelve functions that do one small step each, and two more small functions, an array literal of three numbers and two built-ins.
- **Why it throws: because of our stand-in.** The stand-in's `atob` gives its text back as it is. The script's own interpreter then gets a wrong program and calls something that is no function. With a real `atob` the script ends without an error, in the same time (1,271 against 1,263 ms on another machine, five runs each).
- **So the time is real.** In a real page `atob` is real too, and the loop comes before that place anyway. What the script does afterwards in a real page, I cannot tell: the stand-in answers every question about the page with nothing.
- **When it runs:** at 173 it holds up the page's own reading, at the eight others it is deferred or `async`.

**Without this script all other steps say the same as the counted ones:** 53 % of the gap is reading in full, 30 % the interpreter, 12 % the scopes.

### By site, and by character

| Milliseconds, Boa / V8, counted steps | 14 | 22 | 36 | 78 | 95 | 100 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Reading in full | 190 / 58 | 73 / 37 | 228 / 64 | 29 / 12 | 67 / 23 | 176 / 64 |
| Interpreter | 194 / 90 | 54 / 17 | 132 / 55 | 7 / 3 | 230 / 88 | 57 / 14 |
| Scopes | 19 / 5 | 14 / 6 | 35 / 3 | 9 / 0 | 14 / 0 | 30 / 5 |
| Built-ins | 53 / 19 | 11 / 11 | 76 / 36 | 5 / 3 | 64 / 21 | 16 / 4 |
| Collections | 16 / 5 | 4 / 3 | 24 / 8 | 0 / 1 | 11 / 0 | 10 / 3 |
| Compiling to bytecode | 57 / 75 | 24 / 29 | 59 / 70 | 5 / 9 | 15 / 18 | 49 / 48 |
| Quick check of functions | 96 / 122 | 35 / 45 | 63 / 82 | 37 / 43 | 22 / 31 | 122 / 128 |
| All | 669 / 405 | 231 / 152 | 656 / 383 | 95 / 82 | 439 / 201 | 498 / 309 |

- **At 95 it is the interpreter,** at 36 and 100 reading in full, at 14 both.
- **Single sites have few samples,** 78 only some 350 for each engine. Differences of a few milliseconds mean nothing.
- **The interpreter's time sits in few sites:** eight of the 98 have 38 % of it in the counted steps.

**How much is read.** Of 551 million characters V8 reads 88.0 million in full while the scripts load and checks the other 462.9 million. Boa reads 103.1 million in full, but its check goes over the whole text before that, so these 103.1 million are read twice.

| Nanoseconds for each character, while loading, all steps | Boa | V8 |
| --- | ---: | ---: |
| Read in full, scanning included | 80 | 30 |
| Only the scanning of that | 39 | 8 |
| Scanning in the quick check | 6 | 8 |

**The second reading costs about 1.2 s of Boa's 56.5 (2 %),** by its share of the text. To save it, the parser would have to start the check at each function that it leaves for later, as V8 does, in place of taking a finished table. That is a change of how the two work together, for 2 % at the most, so it is no proposal of its own. It belongs after proposal 2, when both use one scanner.

## 3. Which of V8's ways make the difference

V8 with one thing switched off at a time, three rounds, against V8 `--jitless` in the same round, counted steps:

| Switched off or changed | Time | Has Boa got it? |
| --- | ---: | --- |
| Functions are compiled only when called (`--no-lazy`) | 1.86 | Yes, for about as much of the text |
| Inline caches (`--no-use-ic`) | 1.34 | Yes; two topics under way answer more from them |
| Lazy feedback for the caches | 1.04 | Not looked at |
| Lazy table of source positions | 1.02 | Not looked at |
| Helper threads | 1.03 | Does nearly all on the script's thread |
| The cache of compiled texts | 1.00 | Yes (#2140); scripts here run once |
| Five savings in the shape of the bytecode, together | 0.99 | Does not matter here |
| Space for young objects of 1 MB, and of 64 MB | 1.01, 1.00 | Does not matter here |

So the two ways that matter are in Boa already. What is left is how cheaply the same work is done. V8's source at 16.2.97 (commit `8b5447b745`, BSD-3-Clause) shows where; these are ideas with their places, no code was taken:

| V8's way | Where | In Boa today |
| --- | --- | --- |
| The scanner writes into four fixed places for tokens, and the parser reads them there | `src/parsing/scanner.h`, `token_storage_` | A token is a value of 56 bytes inside a `Result`, handed through several functions |
| A name is scanned in one run with a table of 128 entries; most are known not to be keywords from their letters | `src/parsing/scanner-inl.h`, `ScanIdentifierOrKeywordInner` | The check does something like it, the parser's lexer goes through a cursor |
| Nodes of the tree lie in a zone, are passed as pointers and thrown away at once | `src/zone/zone.h` | An `Expression` is 200 bytes, a `Statement` 480, moved from level to level; giving the tree back is 1.2 % |
| Lists are collected in one buffer that is used again | `src/utils/scoped-list.h` | Each list grows by itself |
| The parser notes every use of a name in its scope; one walk over the scopes, not the tree, settles them | `src/ast/scopes.cc`, `ResolveVariablesRecursively` | Four walks over the finished tree |

V8's own article on its scanner calls it the cornerstone of the parser's speed and reports 1.2 to 2.1 times from work of this kind ([v8.dev/blog/scanner](https://v8.dev/blog/scanner)).

## 4. What was tried

Four small changes in copies of the fork, to have measured figures under the forecast. They were built **without** a profile, six rounds in turns, and passed no tests: they are not for a merge.

| Change | Median of the rounds | Fastest round of each site | The middle site | By round |
| --- | ---: | ---: | ---: | --- |
| Boxes round the six kinds of function expressions and the methods of literals | **0.981** | **0.991** | **0.991** | 0.971 to 0.998 |
| A table for names of one and two letters; keywords only looked up if they can be one | 0.998 | 1.008 | 0.992 | 0.975 to 1.003 |
| No search through a finished tree for words that the lexer never saw | 0.997 | 1.011 | 1.001 | 0.994 to 1.021 |
| Lists of the bytecode compiler used again | 1.000 | 1.013 | 1.012 | 0.992 to 1.031 |
| All four | **0.956** | **0.960** | **0.954** | 0.942 to 0.976 |

All are the time to the base in the same round; the counted steps.

- **Only the first shows by itself, with 1 to 2 %.** All four together gain more than their sum; whether that is real or the luck of a build, I do not know.
- **Three plausible ideas are worth nothing alone,** although 71 % of all names have one or two letters. They are not worth a pull request of their own.

## 5. The three proposals, in the order of gain for effort

Shares are of Boa's time on the counted steps. With all steps each is about a quarter smaller, because the one script hardly reads anything: the three together would bring 1.85 to about 1.65 to 1.75. Each fits into one pull request in the fork.

### 1. Smaller nodes in the syntax tree

**Expected: 1 to 4 %. Effort: small.** Parsing without the scanning is 16.9 % of Boa's time, and 29 % of that is copying in the C library, mostly nodes moved between functions. That is 4.9 %, the most there is to gain.

- Box the large kinds of `Expression` and `PropertyDefinition` first; that is the trial with 1 to 2 %. Then those of `Statement` and `FormalParameter` (480 and 248 bytes).
- A test that holds the sizes keeps them from growing back.

### 2. The check's scanner for the parser too

**Expected: 4 to 7 %, an estimate; 8 % at the most. Effort: the largest of the three.** Scanning for the full parse is 15.9 % of Boa's time, about 148 ns for each token. The scanner in `core/parser/src/check.rs` reads the same scripts at a seventh of the price for each character.

- **Where the 8 % come from:** the interner is 5.0 of the 15.9 % and stays, because the parser needs the symbol of each name. The rest at the check's price would still be 2 to 3 %. The parser also needs what the check does not: values of numbers and strings, positions, and a second reading of `/` and `}`. So less than 8 is to be expected.
- **Begin with names, punctuators and spaces,** which are most tokens, and leave the rest to today's lexer: 3 to 5 % expected, 7 at the most. If that does not give 3 %, stop.
- The comparison of every token of the recorded scripts from both lexers is the test.

### 3. The scopes in one walk

**Expected: 2 to 3 %, an estimate. Effort: medium.** Scopes and the optimiser are 5.8 % of Boa's time in four walks over the finished tree: names to scopes, names that escape, the index of the scopes, the optimiser. V8 needs 1.6 % of its time.

- Put the optimiser's work into the bytecode compiler, which visits each node anyway (1.4 % without the walking itself).
- Then join the first two walks. Whether the third can join them is the first thing to find out; I did not.

### What is not proposed, and why

- **The interpreter,** although it is a third of the gap, and half of it with all steps. I weighed it again with the one script and keep the three proposals, for these reasons:
  - Of the interpreter's 21.5 s with all steps, 13.1 are that one script. The three proposals help at all sites, a faster loop of the hash at nine.
  - Its known items have owners: reads of outer variables (#2403), more answers from the caches in the loop (fork pull request 214), cheaper built-ins (212). Writes by name, which 214 is about, are 8 % of the one script.
  - What nobody has is the price of a call and a return: 7 % of the counted steps, 12 % of all, 28 % of the one script. A first round is in (fork pull request 199), and [late-sites-again.md](boa-swap/late-sites-again.md) proposes the second. **That one should come before proposal 3,** since it has the larger share to win from. How much it wins I did not estimate.
  - Half of the one script is the loop of the interpreter itself. The samples do not say which opcodes; that needs a count.
  - **At those nine sites it is the largest single item:** more than a second of each visit. So measure 212, 214 and the second round of calls with this script too. The loop alone, written again as a small kernel, would do.
- **An opcode for array patterns.** It was the first idea in [v8-blood.md](v8-blood.md), from a loop, and is counted out there since #2426. On the counted steps all opcodes of iteration are 1.07 % of Boa's time, and the steps of `for`-`in` are 0.74 %; with all steps it is less.
- **Larger or smaller space for young objects.** V8 does not react to it.

## 6. What this does not say

- **The scripts run without a page,** with a stand-in, and 767 steps throw there. I looked into one script of them, the largest; why the others throw, and how they would go on in a real page, I do not know. Layout, the DOM and what a page does later are not in it.
- **The profile was trained on our own training script,** as in the release workflow, not on these sites.
- **Kinds of work are cut by names of functions.** The compiler puts small functions into others, and at the edges (scanning against parsing, interpreter against caches) the cut is a matter of the rules in `parts.py` and `boa_rules.py`.
- **How much V8 reads in full at first calls** was not compared, only what it reads while loading.
- **The forecasts 2 and 3 are arithmetic from shares,** not trials. The three gains overlap a little.
