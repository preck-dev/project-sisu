<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The benchmark of Boa's speed

The tools of [`docs/design/boa-speed.md`](../../design/boa-speed.md) (issue #561), which says what is measured, what the figures mean and what they were.

| File | What it is |
| --- | --- |
| `bench.py` | The benchmark: `freeze`, `run` and `report`. Its first lines say how it works |
| `frozen.tsv` | The frozen list: every script of the 99 heavy sites with its size, its SHA-256 sum, how it ended on each engine, and whether it counts |
| `baseline.tsv` | The baseline, one row for each run, engine, measure and site |
| `frozen-20261222.tsv`, `baseline-20261222.tsv` | The same two for the first recording, which is lost: 108 heavy sites. Steps 1 and 2 were measured on it |
| `step1-ten-sites.tsv`, `step1-ten-sites-counted.tsv` | Step 1, topic by topic, on ten sites: the runs in turns, and one run with the instructions counted on three of the ten. `before` is `a15823b0`; `scope`, `copies`, `lexer`, `binary` and `walk` are one topic each, `all` is the five together |
| `steps-108-sites.tsv` | All 108 sites and the hot loops, in turns: `before`, `four` (step 1 as it was merged) and `next` (steps 1 and 2) |
| `step2-loops.tsv` | Step 2, topic by topic, on the hot loops (and one site): `four` is step 1, `json`, `regexp` and `index` are `four` with one topic, `next` has all three |
| `calls-1961.tsv` | Calls and returns (issue 1961), before and after: instructions of the call kernels (a million turns each, whole process), of the six kernels and of three sites, the calls made on those sites, the instructions of each step of a call, and 30 timed runs of the six kernels |
| `properties-kernels.tsv`, `properties-scripts.tsv`, `properties-visits.tsv`, `properties-load.tsv` | Reads and writes of properties (issue 1983): the hot loops, 30 runs in turns; the scripts of three sites; the same sites in the browser, five rounds, seconds of processor time of the script threads for the whole visit and until loaded. `before`, `further` and `after` as in the design document |
| `step3-all-sites.tsv`, `step3-counted.tsv` | Step 3 on the second recording, in turns: all 99 sites and the hot loops, and one run with the instructions counted on three sites. `before` is `a15823b0`, `off` has steps 1 and 2, `late` has step 3 as well |
| `step4-all-sites.tsv`, `step4-spidermonkey.tsv` | Step 4, the build settings, in turns on all 99 sites and the hot loops: Boa and SpiderMonkey, each built with every setting. `pgo` is with a profile from recorded sites outside the benchmark, `public` with one from public libraries |
| `step4-late-functions.tsv` | Step 4 again with step 3 (late functions) switched on: Boa without and with the settings, and with a profile from recorded sites |
| `step4-profile-sites.tsv` | Step 4, the build with a recorded profile: all 99 sites and the hot loops, five runs in turns, step 3 on. `base` has the settings of the release, `sites` a profile from recorded sites outside the benchmark as well |
| `step4-profile-own.tsv` | The same on another machine with three programs: `base` as released, `profile` with the profile of our own training (`etc/pgo/`), `sites` with the one from recorded sites outside the benchmark |
| `step4-profile-windows-boa.tsv` | Step 4, Boa alone on Windows, `base` as released and `profile` with the profile of our own training: 14 public packages outside the training, eleven runs in turns. `cpu_s` is the processor time of the whole program, `step_s` the time on the clock for the script |
| `step4-profile-window.tsv` | Step 4, the window of today (SpiderMonkey) on Windows, `base` as released and `profile` built with a recorded profile: seven pages, seven runs in turns. The runs of `--check-smooth` are left out: they ended at once, because of a wrong option |
| `step4-profile-trial.tsv` | The window on Windows again, both programs made by the release build's own step, the training as it is now: seven pages and four runs of `--check-smooth` (`smooth`, and `smooth-wgpu` with `ICED_BACKEND=wgpu` on a machine without a graphics card), five runs in turns |
| `step4-profile-scrolling.tsv` | What `--check-smooth` reported in those runs about the ten seconds of scrolling: pictures a second, the time between two, and from an input to its picture. `cpu_s` is the processor time of the whole run |
| `step5-rules.tsv`, `step5-all-sites.tsv`, `step5-kernels.tsv` | The growth rule of the collector, in turns, step 3 on. `step5-rules.tsv`: seven rules, three runs, first visit and hot loops; `today` is the rule before, the other names give the first limit in MiB, the growth and the most garbage in MiB (`c16x3c64`: 16, 3 times, 64; `f`: no bound; `x14`: 1.4 times). `step5-all-sites.tsv`: three runs, `before` and `after` the chosen rule with memory outside the heap reported; its hot-loop rows were taken on a shared machine and are not used. `step5-kernels.tsv`: the hot loops, seven runs one at a time, measured before named properties, environments and short strings were reported; `cpu` is the processor time of the whole file, the JSON loop has no line of its own |
| `step5-ten-sites.tsv`, `step5-counted.tsv` | The first part of step 5, on the second recording and without step 3: eight of the ten sites and the hot loops in turns, and one run with the instructions counted on three sites. `base` is the fork without the topics, `env` has `open-environments`, `names` has `name-access` as well, `all` has all four |
| `step5-late-ten-sites.tsv`, `step5-late-counted.tsv` | The same with step 3 as well, eight of the ten sites: `base` is the fork without the topics, `all` has all four, `late` is `all` with step 3 switched on |
| `step5-text-ten-sites.tsv`, `step5-text-counted.tsv` | The copies of the text, with step 3 on, the same sites: `base` and `late` as above, `text` is `late` with `text-copies`, `names` has the first version of `check-names` as well |
| `step5-topics-counted.tsv` | Four more topics of step 5, instructions counted once, step 3 on. The first column, `job`, says which builds belong together: `handlers` (`more` before, `lean` with `lean-handlers`, `both` with `binding-list` as well), `names` (`both` before, `both-names` with `check-names`) and `lexer` (`allold` before, `allnew` with `lean-lexer`). Compare only within one job |
| `step5-release-counted.tsv` | The open topics of step 5 built with the settings of the release, instructions counted once on nine sites, step 3 on. `dev` is before them, `base` has `lean-handlers`, `binding-list` and `lean-lexer`, `v1` has `simple-opcodes` without captured variables as well, `v2` with them, `calls` is `v2` with `lean-calls` |
| `step5-reading-counted.tsv` | Two small topics for reading scripts, counted in the same way on a newer state of the fork: `dev` is before them, `recheck` has `regexp-check`, `names` has `name-lists`, `two` has both |
| `step5-reads-counted.tsv` | Reads without a property descriptor, counted in the same way on a newer state of the fork: `dev` is before it, `plain` has `plain-get`, `all` has `plain-get` and `lean-calls` |
| `distance-20261224.tsv` | Where the goal stood on 24 December 2026: all 99 sites and the hot loops, three runs in turns. `before` is `a15823b0`, `late` has steps 1 to 3, `now` has all finished topics and the settings of the release |
| `distance-20261224-counted.tsv` | The instructions of a first visit with the same three builds, one run |
| `check-elsewhere-clock.tsv`, `clock.py` | The check of the syntax on another thread, in milliseconds on the clock, and the program that adds the file up. `config`: `off` is without it, `on` with it, `on-50k` with it for scripts from 50,000 bytes. The program that loaded the pages needs the recording and is not here |
| `step5-copies-counted.tsv` | `less-copying`: the instructions of a first visit to all 99 sites. `base` is before it, `copies` has it |
| `step5-define-counted.tsv` | `plain-define`, counted in the same way: `dev` is before it, `define` has it, `defpass` has `fewer-passes` as well |
| `step5-borrowed-counted.tsv` | `borrowed-keys`, counted in the same way: `define` is before it, `borrowed` has it |
| `allocator-times.tsv`, `allocator-counted.tsv` | The same program with jemalloc (`jemalloc`) and with the C library's allocator (`system`): all 99 sites, three runs in turns, and the instructions of nine sites |
| `allocator-peaks.tsv` | The peak of memory of each run of `allocator-times.tsv`: allocator, site, exit code, KiB |
| `allocator-windows.tsv` | Eleven public packages and a loop on Windows with four allocators, nine runs in turns: `system`, `segment` (the newer heap of Windows), `front` (free lists for each thread in Rust), `mimalloc`. Milliseconds on the clock. The rows `prelude` are not in the sums of the document. The program that wrote the file is not here |
| `allocator-windows-lists.tsv` | A second run of the same program on another machine: `system`, `pool` (free lists only for the collector and the texts), `front` (for the whole program). The rows `peak MiB` are the largest working set so far, not times |
| `allocator-windows-few.tsv` | A third run of the same program: `base` (the fork with `borrowed-keys`) and `few` (with `few-arguments`), each also with free lists for the whole program (`-lists`) |
| `allocator-windows-bounded.tsv` | A fourth run on another machine: `few` (`few-arguments`), `fewer` (with `fewer-blocks`), and the latter with simple free lists for the whole program (`fewer-lists`) and with bounded ones of 256 (`fewer-cache`) and 4,096 blocks of a size (`fewer-cache-big`) |
| `allocator-download.tsv`, `allocator_sums.py` | Replays of positions 57 and 89 with jemalloc and with glibc's allocator, ten rounds, both engines at 89 (issue 2561), and the program that makes the differences from them |
| `allocator-download-windows.tsv`, `windows_times.py` | Our own test page on Windows' process heap, Boa and SpiderMonkey, ten runs in turns, and the program that runs it |
| `step5-fewer-blocks-counted.tsv` | Instructions of a first visit to the 99 sites, one counted run: `borrowed` (`borrowed-keys`), `fewargs` (with `few-arguments`), `fewblocks` (with `fewer-blocks` too) |
| `profile.py` | Adds up Callgrind's files: by phase, by kind of work, by function |
| `overlap.py` | How much script is the same file on several sites, on another day, or in a public package |
| `function-overlap/` | The same for single functions, with and without the names a minifier chose. `--library` takes the functions that every second site shares and looks for them on the other heavy sites. `--skim` holds a search for the ends of functions without a grammar (`skim.rs`) against the parser. `--check` does it with a check of the whole syntax that makes no tree (`check.rs`), on the scripts as they are and with one token changed, and `--test262` runs that check on Test262. It has a workspace of its own, so the browser's build does not see it |
| `reads.js`, `reads.py` | Which scripts read something that can change between two visits: the time, a random number, storage, the size of the window |
| `path.js`, `path.py` | Whether a start-up runs the same instructions with another clock and other random numbers. Needs a Boa from the fork's branch `probe/path-hash`, which is for measuring only |
| `visit.js`, `visits.py`, `visits.tsv` | The same for the next visit: with what the visit before stored, another size of the window, and all together. In the table 1 stands for the same path with that change. Measured with the branch `probe/path-hash-2`, the same probe on a newer Boa |
| `next_day.py` | How much of the time comes before the first script whose text changed between the two recordings, from the two frozen lists and `visits.tsv` |
| `pixels.js` | Four loops over the pixels of a picture, printed like the six kernels of `../../design/boa-swap/probe/bench/kernels.js` and apart from their total |
| `sites-1991.js` | The causes on four sites that are much later on Boa (issue 1991): a style sheet compiled at run time, two `switch` statements, many short-lived objects and a search in a growing list (script `consent`) |
| `walk.html` | A walk over the whole tree in script, then its parts one by one (issue 2257, [below](#a-handler-of-several-seconds-issue-2257)) |
| `replay/` | A visit recorded once and repeated without a network, with the processor's counters: instructions within 0.2 % at position 57 ([its README](replay/README.md)) |
| `first-usable/` | What holds a page up until it can be used: the tasks of the script thread and the wait of each notch of the wheel at positions 53 and 100 ([its README](first-usable/README.md)) |
| `calls/` | What a call of a script function costs, step by step, beside V8 without its compilers, and a trial that does only the needed steps, on small loops and at positions 57, 89 and 100 ([its README](calls/README.md)) |
| `beside-calls/` | Where the time goes beside calls at positions 89, 100 and 14, and a trial with one opcode for turned bits ([its README](beside-calls/README.md)) |
| `hot-functions/` | Hot functions of scripts as WebAssembly: a hash in Pulley and as machine code, and how much of 14 positions has that shape ([its README](hot-functions/README.md)) |
| `pages/` | Where the script threads' time goes on a real page in the browser (Linux, x86-64, needs root for the kernel's perf events). `pages.py` loads sites and uses them for a minute, `sampler.py` takes the samples, `report.py` adds them up by kind of work and by function. `until_usable.py` visits sites with both engines only until they can be used, and `causes.py` splits that time by cause, with the waiting. `window.py` does the same visits for a fixed 40 seconds, `sample_root.py` takes the samples when only root may and the browser is not root, and `same_scripts.py` compares the script text of two recordings |
| `heat/` | The time of the loop and the plain opcodes, opcode by opcode, how hot the functions are that run them, and what a simple compiler could take off ([its README](heat/README.md)) |
| `pages-20261226.tsv` | What they gave on 26 December 2026: milliseconds of processor time by engine, site, phase and kind of work, one visit each. On SpiderMonkey the kind `bindings` holds the whole engine |
| `collector-visits.tsv` | The collector that looks at new objects first (issue 1942), one row for each visit to a real page: seconds of processor time of the script threads and of the collector in it (from samples), full and young collections, the longest of them on the clock, what the young ones looked at and what survived, and the peak memory of the largest content process. `pages`, `memory` and `pauses` are the three runs of the design document; an empty field was not measured in that run |
| `collector-scripts.tsv` | The same collector on 14 scripts that make garbage of different kinds, 11 rounds in turns: seconds of processor time, peak memory in MiB, full and young collections, seconds in them, the longest in milliseconds, MiB that the young ones looked at and MiB that survived. `before again` is the same program as `before` |
| `collector-scripts-plain.tsv` | The same 14 scripts and commits on 27 December 2026, with the engine in a small program built without the feature `trace`, as in the browser: seconds of processor time and peak memory in MiB. `with 162` has `gc-unwind-and-revival` too |
| `until-usable-20261228.tsv` | What `until_usable.py` and `causes.py` gave on 28 December 2026 for the 17 sites that were over 3 seconds later on Boa (issue 2237): seconds by position, engine and round. `nojit` is SpiderMonkey with `js_disable_jit`. Read in [late-sites.md](../../design/boa-swap/late-sites.md) |
| `until-usable-20261230.tsv` | The same 17 sites on 30 December 2026, three rounds with no other job on the machine: `boa` is the pin `52c01cd1`, `old` the pin `2e919639` of 28 December, `sm` SpiderMonkey. Read in [late-sites-again.md](../../design/boa-swap/late-sites-again.md) |
| `until-usable-20261230-beside.tsv` | Five rounds of the same (more at 40) a few hours earlier, with another job on the machine; `nojit` in the first three only. Not in the tables of the document. Read in [late-sites-again.md](../../design/boa-swap/late-sites-again.md) |
| `until-usable-20261230-40s.tsv` | Four of the sites for a fixed 40 seconds (`pages/window.py`), two rounds: `usable` is always 40 there. In `old` 2 at 36 and `boa` 1 at 78 the page did not load its large scripts. Read in [late-sites-again.md](../../design/boa-swap/late-sites-again.md) |
| `first-visit-20261230.tsv` | The frozen benchmark on 30 December 2026, Boa at `52c01cd1`, first visit, five runs, written by `bench.py`. Read in [late-sites-again.md](../../design/boa-swap/late-sites-again.md) |
| `same-scripts-20261230.tsv` | How much of the script text of the 17 sites was the same about an hour later, by `pages/same_scripts.py`. Read in [late-sites-again.md](../../design/boa-swap/late-sites-again.md) |
| `collector-limits.tsv` | Replays with the limits that start a full collection as they are (1) and four times as high (4), on the same day: script time, instructions, full collections, their seconds and the longest |
| `late-modules-visits.tsv` | The same measurement at five sites on the evening of that day, with the fork before and after the functions of modules wait (issue 2249): seconds by position, build and round. At position 26 all visits, and at 78 the first with `before`, ended on a page with hardly any script |
| `collector-waits.tsv` | Replays with the rule that lets the next full collection wait (issue 2250), 28 and 29 December 2026, in three series: processor time and instructions of the page's thread, full and young collections and their milliseconds (full ones with their slices), the longest stop, and the peak memory. Builds: `before`, `topic` (the rule, and strings that count until they are freed), `strings only`, `1.5` (the topic with 1.5 times instead of twice) and `unheld first`. Read in [collector-waits.md](../../design/boa-swap/collector-waits.md) |
| `late-prototype.tsv` | Replays with a function's `prototype` object made when it is first asked for (issue 2284), 29 December 2026, three rounds: processor time (`s`) and instructions of the page's thread, young collections and their milliseconds, the milliseconds of all collections, the longest stop, the peak memory and the load of the machine. `before again` is the same program as `before`. Read in [late-prototype.md](../../design/boa-swap/late-prototype.md) |
| `same-text.tsv` | Replays with the code of a function copied for another with the same text (issue 2140), 29 December 2026: processor time (`s`), instructions and cycles of the page's thread, the peak memory and the load of the machine. Series 1 is three to twelve rounds on a busy machine; series 2, on a quieter one, has the old build twice (`before again`); series 3 is the final state, with a bound on the sources that are kept, on a newer fork. Read in [same-text.md](../../design/boa-swap/same-text.md) |
| `added-properties-late-sites.tsv` | Replays with the cache for added properties and with the one for members further up the prototypes, each against the fork without it (issue 2298), 29 December 2026: processor time (`s`) and instructions of the script threads, and the load of the machine. Read in [boa-speed.md](../../design/boa-speed.md) |
| `cached-reads-visits.tsv` | Replays with the caches of reads and writes by name answered within the loop, alone and with two other topics of the fork (issue 2404), 30 December 2026, also at position 28; the tree that would land against the build before it; and on 31 December the two built with a recorded profile: script time, instructions, cycles and indirect branches of the script thread. Read in [boa-speed.md](../../design/boa-speed.md) |
| `loop-trials.tsv` | Two trials on what sets the pace of the loop (issue 2453), 31 December 2026, at positions 57 and 89, every program built with a recorded profile: each visit of the unchanged tree, of a dispatch with a longer chain and of an ordinary call that writes its frame in place; and visits that count loads that could not take their data from a store. Read in [boa-speed.md](../../design/boa-speed.md) |
| `appends.tsv` | Replays with the short way for `array[i] = v` right after the last element, against the fork without it (issue 2331), 30 December 2026: script time (`s`), instructions and cycles of the busiest script thread. Read in [appends.md](../../design/boa-swap/appends.md) |
| `outer-variables.tsv` | Replays with an opcode that reads a variable of an outer function at its fixed place, against the fork without it (issue 2403), 30 December 2026: script time (`s`), instructions and cycles of the busiest script thread, the instructions of all threads and the end of the visit. Not taken into the browser. Read in [outer-variables.md](../../design/boa-swap/outer-variables.md) |
| `obfuscated.py` | Writes three small functions the way an obfuscator leaves them, and the same with plain numbers (issue 2019): `python3 obfuscated.py > bench.js`, then `boa -O bench.js`. Without `-O` Boa's command line leaves the optimiser off, which the browser has on |
| `human-check-bench.tsv` | Its times on 27 December 2026, five rounds in turn, in milliseconds: `before`, `fold` (with `fold-parentheses`), `sm` (SpiderMonkey's shell) and `sm-interpreter` (the shell without its compilers). Boa was the engine in a small program without the feature `trace`, not the command line, which leaves out the short loop that the browser runs |
| `human-check-visits.tsv` | Visits to positions 38, 57, 64 and 82 on 27 December 2026, five with each build in turn: `before`, `both` (`fold-parentheses` and `switch-table`) and `sm` (SpiderMonkey). Seconds from the start of the load to the first picture and to the first one after which no picture stalled, seconds until the consent dialogue was answered, the longest of the questions asked after the picture and how many of them failed. `-`: not within the visit |
| `human-check-visits-2.tsv` | More visits to positions 38, 57 and 64 on that day (issue 2079). Runs: `quiet` on the machine of `human-check-visits.tsv` with little else on it; `shared-0` to `shared-2` on another, shared one. Builds: `dev-0650` is `dev` at `6903570f2`, `dev-0820` at `ced7bf9d4`; `known` has the fork's `known-constants` on top of the first, `text` a change to how the browser reads texts on top of the second, `both` that with `known-constants` and `straight-into-variables`. Seconds to the first picture and to the first one after which none stalled, and seconds of processor time of the content process that ran the first check (for `sm` of the busiest one). `-`: not within the visit, or not measured |
| `opcodes-2297.md` | The opcodes at positions 14, 100, 26, 36 and 89 (issue 2297): how often each runs, its instructions, the pairs that follow each other, and replays before and after [operators that hold a written whole number](opcodes-2297.md#what-the-built-change-does) |
| `shorter-step.md` | The way from one opcode to the next (issue 2330): what a step does instruction by instruction, the designs tried, and replays at positions 14, 26, 57, 89 and 100 before and after |
| `cheap-builtins.py` | The instructions of one turn of small loops around built-ins and `instanceof` (issue 2382), for two or more builds of the engine |
| `cheap-builtins.md`, `cheap-builtins-turns.tsv`, `cheap-builtins-replays.tsv` | What it gave before and after a change for that issue that is not in the browser (30 December 2026), and the replays at positions 14, 26, 28, 89 and 100 ([cheap-builtins.md](cheap-builtins.md)) |
| `for-in-short.md` | What a `for`-`in` loop cost, and the short way for ordinary objects (issue 2435): instructions per loop before and after, and replays at positions 14, 77 and 100 |
| `promise-jobs.md` | What a promise job costs on Boa in four small loops and where the time goes, and how many jobs five recorded pages run (issue 2487): under 1 % of the time until usable, so nothing was changed |
| `method-new-global.md` | Short ways for a method read on a string, for `new` and for a cached global name (issue 2779): instructions of small loops, replays at positions 57, 89 and 100, and the count of megamorphic caches. Measured, not taken |
| `smaller-cache-entries.md`, `smaller-cache-entries.tsv` | What smaller entries of the inline caches would save and cost (issue 2681): counted bytes, and whole visits at position 89; not taken ([smaller-cache-entries.md](smaller-cache-entries.md)) |

A site is named by its position in [`compatibility-target-sites.csv`](../compatibility-target-sites.csv).

## The recording

The scripts belong to the sites. They are kept outside the repository and never committed; `frozen.tsv` holds only sizes and sums.

`../boa-vs-spidermonkey/record_sites.py` makes a recording. Sites change every day, so **a new recording is another benchmark**: `bench.py run` refuses scripts that are not those of `frozen.tsv`. If the recording is lost, record again, run `bench.py freeze`, and measure the baseline again with the Boa of the baseline (the fork's commit `a15823b0`) before anything is compared.

That has happened once: the recording of 22 December 2026 is lost, except for positions 21, 53 and 135.

## Run it

Two builds of `preck-js-measure`, one for each engine:

```sh
cargo build --release -p preck-js-measure --no-default-features --features boa
cp target/release/preck-js-measure /tmp/pjm-boa
cargo build --release -p preck-js-measure --no-default-features --features spidermonkey
cp target/release/preck-js-measure /tmp/pjm-spidermonkey
```

All three measures, five runs, against the baseline (`REC` is the recording's folder):

```sh
export PJM_BOA=/tmp/pjm-boa PJM_SPIDERMONKEY=/tmp/pjm-spidermonkey
python3 docs/measurements/boa-speed/bench.py run REC docs/measurements/compatibility-target-sites.csv \
    --label today --runs 5
python3 docs/measurements/boa-speed/bench.py report docs/measurements/boa-speed/results/today.tsv \
    docs/measurements/boa-speed/baseline.tsv
```

Two builds of Boa in turns, on the ten sites that the document calls the ten heaviest:

```sh
python3 docs/measurements/boa-speed/bench.py run REC docs/measurements/compatibility-target-sites.csv \
    --label step --runs 5 --first-only --builds before=/tmp/pjm-before,after=/tmp/pjm-after \
    --sites 053,119,129,131,135,167,171,173,175,184
```

Instructions are counted with Callgrind (`VALGRIND` names the program). That takes 50 to 60 times as long as a plain run, so `--count-runs` is best used with a few `--sites`. With `--keep-profiles DIR`, `profile.py DIR/*` says where they went.

## Before you believe a figure

- `bench.py` fails, and prints `CHANGED`, if a step that counts ends in another way than when the list was frozen. A program that stops early looks fast.
- Compare builds that ran in turns, in one command. The same build can differ by 7% from one run to the next, and by more from one hour to the next.
- Compare processor time. The clock also counts what other programs did.

## A handler of several seconds (issue 2257)

At position 28 one task stood out: the page's `DOMContentLoaded` handler, 9 s on Boa and 2.1 s on SpiderMonkey with its compilers in the visits of issue 2255. It is a script of the page that walks the whole tree, shadow roots included, in a `querySelectorAll` of its own, once for each kind of component. No layout is asked for.

**Where the time goes**, from samples of one replay (`replay/`) on 28 December 2026, as shares of 8 s within the task, callees included:

| What | Share |
| --- | --- |
| `Array.from(element.children)` | 24 % |
| `element.matches` | 11 % |
| Young collections | 10 % |
| `String.prototype.split` | 9 % |
| `instanceof` | 7 % |
| `Array(n)` | 7 % |

By function, own time: the machine's loop (`Context::run`) 8 %, the lookup of a property in a shape's table 6 %, `native_function_call` 3 %. Within `Array.from`, 54 % of the samples (13 % of the task) are reads of `length` and of the items from the `HTMLCollection`, each through the general `get` of an object of the DOM.

**The small script** is [`walk.html`](walk.html): such a walk over a tree of 1,365 elements, then its parts one by one.

```sh
python3 replay/counted_visit.py live - "file://$PWD/walk.html" walk.json .../servoshell
grep "part " walk.json.log
```

Milliseconds. Before and after are the median of five runs in turns of `dev` with the pin at `263aa912` (before) and with the fork's topic `array-of-length` on it (after). SpiderMonkey is the median of three runs with its compilers and of three, made later, without them (`--pref=js_disable_jit=true`, load about 5). All on 28 December 2026:

| Part | Boa before | Boa after | SpiderMonkey with compilers | SpiderMonkey without compilers |
| --- | --- | --- | --- | --- |
| whole walk | 169 | 151 | 27 | 193 |
| `Array.from(children)` | 41 | 40 | 8 | 98 |
| `children`, by index | 29 | 28 | 6 | 37 |
| `Array.from` of an array of 4 | 112 | 114 | 7 | 688 |
| `matches` | 66 | 63 | 19 | 127 |
| `instanceof` | 56 | 54 | 24 | 132 |
| `shadowRoot` | 39 | 38 | 2 | 120 |
| `split` | 76 | 76 | 6 | 174 |
| `push.apply` of an empty array | 33 | 34 | 4 | 122 |
| copy of an empty array with `Array(n)` | 111 | 64 | 2 | 140 |

**What the topic does:** `Array(n)` made an empty array, looked up `Array.prototype` and then wrote `length`; now the array is made with its length.

**The task before and after**, seven replays each in turns, from the first to the last sample of the task, on a machine with other work (load 4 to 9 on 16 cores): median 7.45 s before (7.05 to 9.86) and 7.35 s after (6.84 to 8.13). The clock does not tell them apart. The share of the `Array` constructor in the task did fall, from 7.9 % to 1.8 % (medians of the seven). The instructions of the busiest script thread over the whole visit fell from 135.5 to 129.7 thousand million (4 %).

**Without compilers:** the same task, replayed twice with SpiderMonkey and `js_disable_jit`, under the same load, took 6.52 and 7.14 s, against 7.35 s on Boa with the topic. So nothing in the task is unusually expensive on Boa: it is about as fast here as SpiderMonkey without its compilers, and the far shorter 2.1 s come from the compilers.

**Still open:** reading `length` and the items of a list of the DOM without the general `get`. It can gain at most the 13 % of the task named above.
