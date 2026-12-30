<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Why V8 without its compiler loads the sites' scripts faster than Boa

- **Status:** research with three proposals. Nothing in the browser changes.
- **Date:** 30 December 2026
- **Issue:** [#561](https://github.com/preck-dev/project-sisu/issues/561). It takes apart the table of [v8-blood.md](v8-blood.md#the-scripts-of-the-target-sites).
- **Tools and every figure:** [`v8-without-compiler/`](v8-without-compiler/README.md)
- **What was measured:** Boa at the pin of `dev`, `ef9bd58b`, **with** a recorded profile as in a release; V8 16.2.97 with `--jitless`

**In short.**

- **With its profile Boa needs 1.71 times V8's processor time,** not twice (1.66 to 1.83 in five rounds, 98 sites).
- **Half of the gap is reading in full:** scanning and parsing what is compiled at once, and functions at their first call. A third is the interpreter, a tenth the scopes.
- **It is not that V8 reads less.** V8's largest trick is to only check a function until it is called. Boa does that too since #2140 and #2249, for about the same share of the text, and its check is slightly faster than V8's.
- **What V8 does better is the price of each character it reads in full:** 25 ns against 68 while a script loads. For the scanning alone it is 6 against 34. Boa's own check scans at 5.
- **Three proposals:** smaller nodes in the syntax tree (2 % measured, 2 to 4 % expected), the check's scanner for the parser too (6 to 10 % expected), the scopes in one walk (2 to 3 % expected). Together they would bring 1.71 to about 1.4 to 1.55, not to 1.
- **The opcode for array patterns is not among them.** All opcodes of iteration together are 1.1 % here, and most of that is `for`-`in`. The [count of #2426](v8-blood.md#counted-afterwards-ideas-1-and-2) in whole visits says the same.

## 1. The gap

Processor time of the script's own thread, because the machine was shared (a load of 20 to 25). The programs ran in turns, five rounds. Position 90 is left out, as before; 5,626 of 6,393 steps ended well everywhere and count.

| Milliseconds, median | 98 sites | 14 | 22 | 36 | 78 | 95 | 100 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Boa, recorded profile | 30,997 | 649 | 222 | 741 | 113 | 330 | 419 |
| V8 `--jitless` | 18,144 | 360 | 157 | 331 | 66 | 149 | 299 |

- **The ratio is firm, the seconds are not.** The load moves both sums by up to a sixth from round to round, and the ratio of a round much less. So compare the ratios with the older table, not the seconds.
- **V8's start is not in its time,** nor is Boa's. Both are counted from the moment the program is ready for the first script. So V8's start snapshot explains nothing here.
- **V8's helper threads explain nothing either:** all its threads together need 5 % more than the script's thread, and with `--single-threaded` it is 2.5 % slower.

## 2. Where the time goes

One sample for each millisecond of processor time, four rounds. Each sample goes to one kind of work, by the names of the functions on the stack. Sampling makes both a little slower, so the sums are higher than above.

| Milliseconds, 98 sites | Boa | V8 | Difference | Share of the gap |
| --- | ---: | ---: | ---: | ---: |
| **Reading in full, while loading** | 7,001 | 2,212 | 4,789 | 30 % |
| **Reading in full, at first calls** | 4,725 | 1,443 | 3,282 | 21 % |
| *of these two: scanning* | *5,689* | *1,222* | *4,467* | *28 %* |
| **Interpreter** | 7,661 | 2,703 | 4,958 | 31 % |
| **Scopes** | 2,088 | 317 | 1,771 | 11 % |
| Built-ins | 2,100 | 1,194 | 906 | 6 % |
| Collections | 940 | 318 | 622 | 4 % |
| Compiling to bytecode | 3,570 | 3,229 | 341 | 2 % |
| Literals and closures | 659 | 447 | 212 | 1 % |
| Properties that no cache answers | 781 | 721 | 60 | 0 % |
| Quick check of functions | 5,581 | 6,362 | -781 | -5 % |
| Text of the script, the shell, no rule | 650 | 1,001 | -351 | -2 % |
| **All** | **35,753** | **19,948** | **15,805** | **100 %** |

| Milliseconds, Boa / V8 | 14 | 22 | 36 | 78 | 95 | 100 |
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
- **The interpreter's time sits in few sites:** eight of the 98 have 38 % of it.

**How much is read.** Of 551 million characters V8 reads 88.0 million in full while the scripts load, Boa 103.2 million. The rest is only checked.

| Nanoseconds for each character, while loading | Boa | V8 |
| --- | ---: | ---: |
| Read in full, scanning included | 68 | 25 |
| Only the scanning of that | 34 | 6 |
| Scanning in the quick check | 5 | 5 |

## 3. Which of V8's ways make the difference

V8 with one thing switched off at a time, three rounds, against V8 `--jitless` in the same round:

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

| Change | Time to the base, median of the rounds | By round |
| --- | ---: | --- |
| Boxes round the six kinds of function expressions and the methods of literals | **0.981** | 0.971 to 0.998 |
| A table for names of one and two letters; keywords only looked up if they can be one | 0.998 | 0.975 to 1.003 |
| No search through a finished tree for words that the lexer never saw | 0.997 | 0.994 to 1.021 |
| Lists of the bytecode compiler used again | 1.000 | 0.992 to 1.031 |
| All four | **0.956** | 0.942 to 0.976 |

- **Only the first shows by itself.** All four together gain more than their sum; whether that is real or the luck of a build, I do not know.
- **Three plausible ideas are worth nothing alone,** although 71 % of all names have one or two letters. They are not worth a pull request of their own.

## 5. The three proposals, in the order of gain for effort

Shares are of Boa's whole time on these scripts. Each fits into one pull request in the fork.

### 1. Smaller nodes in the syntax tree

**Expected: 2 to 4 %. Effort: small.** Parsing without the scanning is 16.9 % of Boa's time, and 29 % of that is copying in the C library, mostly nodes moved between functions. That is 4.9 %, the most there is to gain.

- Box the large kinds of `Expression` and `PropertyDefinition` first; that is the trial with 1.9 %. Then those of `Statement` and `FormalParameter` (480 and 248 bytes).
- A test that holds the sizes keeps them from growing back.

### 2. The check's scanner for the parser too

**Expected: 6 to 10 %, an estimate. Effort: the largest of the three.** Scanning for the full parse is 15.9 % of Boa's time, 122 ns for each token. The scanner in `core/parser/src/check.rs` reads the same scripts at a seventh of the price for each character.

- The parser needs more than the check: the symbol of each name (the interner is a third of the scanning and stays), values of numbers and strings, positions, and a second reading of `/` and `}`. So a seventh is out of reach. At V8's price it would be 12 %.
- Begin with names, punctuators and spaces, which are most tokens, and leave the rest to today's lexer. If that does not give 3 %, stop.
- The comparison of every token of the recorded scripts from both lexers is the test.

### 3. The scopes in one walk

**Expected: 2 to 3 %, an estimate. Effort: medium.** Scopes and the optimiser are 5.8 % of Boa's time in four walks over the finished tree: names to scopes, names that escape, the index of the scopes, the optimiser. V8 needs 1.6 % of its time.

- Put the optimiser's work into the bytecode compiler, which visits each node anyway (1.4 % without the walking itself).
- Then join the first two walks. Whether the third can join them is the first thing to find out; I did not.

### What is not proposed, and why

- **The interpreter,** although it is a third of the gap. Its known items have owners: reads of outer variables (#2403), more answers from the caches in the loop (fork pull request 214), cheaper built-ins (212). What nobody has is the price of a call and a return, about 7 %; a first round is in (fork pull request 199), and [late-sites-again.md](boa-swap/late-sites-again.md) proposes the second. Measure again when 212 and 214 are in.
- **An opcode for array patterns.** It was the first idea in [v8-blood.md](v8-blood.md), from a loop, and is counted out there since #2426. On these scripts all opcodes of iteration are 1.07 % of Boa's time, and the steps of `for`-`in` are 0.74 %.
- **Larger or smaller space for young objects.** V8 does not react to it.

## 6. What this does not say

- **The scripts run without a page,** with a stand-in. Layout, the DOM and what a page does later are not in it.
- **The profile was trained on our own training script,** as in the release workflow, not on these sites.
- **Kinds of work are cut by names of functions.** The compiler puts small functions into others, and at the edges (scanning against parsing, interpreter against caches) the cut is a matter of the rules in `parts.py` and `boa_rules.py`.
- **How much V8 reads in full at first calls** was not compared, only what it reads while loading.
- **The forecasts 2 and 3 are arithmetic from shares,** not trials. The three gains overlap a little.
