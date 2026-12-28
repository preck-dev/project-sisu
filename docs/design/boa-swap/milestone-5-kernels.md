<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Milestone 5: the six kernels and the collection pause in the browser

- **Issue:** [#636](https://github.com/Preckster/project-sisu/issues/636), issue 15 of [milestone 5](milestone-5.md)
- **Compares with:** [the baseline](baseline/README.md#the-six-kernels) (kernels) and [milestone 4's real `Node`](milestone-4-real-node.md) (pause)
- **Date:** 23 December 2026, `dev` at `a209a292`, Boa at the fork's commit `2f6a217e`
- **Not this page's subject:** how fast Boa is on websites. The frozen benchmark of [`boa-speed.md`](../boa-speed.md) (#561) measures that.

## In brief

| Question | Answer |
| --- | --- |
| Do the six kernels run in `servoshell` on Boa? | **Yes,** with the same checksums as on SpiderMonkey. They take **5,439 ms**, against 7,290 ms recorded for Boa alone in milestone 1. |
| Does the browser slow Boa down? | **No.** The same commit of Boa without a browser takes 5,607 ms. |
| How far behind SpiderMonkey is it? | 5.6 times its interpreter and 52 times its compilers (recorded: 7.8 and 67). |
| How long does script stop for one collection? | **22.5 ms with a tree of 100,000 nodes, 298 ms with 1,000,000.** SpiderMonkey's interpreter build takes 17.0 and 182 ms for the same page. |
| Is that worse than was recorded? | At 1,000,000 nodes the browser takes 1.25 times as long as milestone 4's program, which has no document (239 ms today, 236 ms recorded). |
| What does it mean for risk R3 (50 ms)? | A page of 100,000 nodes stays below 50 ms, one of 1,000,000 takes six times that. **Real sites are not measured here**, so R3 stays open. |

## 1. What was measured

- **Builds:** `servoshell` in release mode, once with `--features boa` and once as it is by default. `sm-nojit` is the default build with `--pref js_disable_jit=true`.
- **Machine:** the one of the recorded figures, an AMD Ryzen 7 5800X, in the same guest system, which now has 12 processors. Other work ran on it. The builds took turns, run by run, so that a busy minute falls on all of them.
- **Runs:** seven of each. Tables give the median, and in brackets the least and the greatest run.
- **Raw lines:** [`milestone-5-kernels.txt`](milestone-5-kernels.txt).

An earlier job of the same day is not used: other work made runs of one and the same build differ by a factor of two. Its medians for `servoshell` on Boa were 6,399 ms for the kernels, and 28.3 and 315 ms for the pause.

## 2. The kernels

Milliseconds, by the page's clock. "Boa alone" is the probe's `bench` program without a browser, which has the C library's allocator and not the browser's jemalloc.

| Kernel | Recorded: Boa 0.22.0 alone | Boa 0.22.0 alone | Boa alone, the browser's commit | **`servoshell` on Boa** | `servoshell`, `sm-nojit` | `servoshell`, SpiderMonkey |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `fib(27)` | 96 | 98 (96 to 107) | 100 (99 to 158) | **103** (99 to 125) | 55 (53 to 63) | 2 (2 to 5) |
| Sieve | 871 | 887 (870 to 1,338) | 893 (873 to 1,312) | **883** (869 to 1,468) | 351 (343 to 573) | 9 (8 to 12) |
| Objects | 968 | 1,033 (974 to 1,844) | 1,021 (950 to 1,085) | **964** (931 to 1,754) | 307 (296 to 576) | 5 (5 to 8) |
| Arrays | 446 | 457 (448 to 741) | 465 (454 to 510) | **459** (453 to 703) | 127 (121 to 227) | 10 (9 to 12) |
| Strings | 3,089 | 1,719 (1,680 to 2,443) | 1,679 (1,668 to 1,951) | **1,714** (1,656 to 2,277) | 55 (55 to 103) | 12 (11 to 15) |
| JSON | 1,833 | 1,904 (1,841 to 2,790) | 1,401 (1,359 to 1,570) | **1,341** (1,285 to 1,455) | 79 (76 to 160) | 67 (56 to 104) |
| **Total** | **7,290** | **6,119** (5,958 to 9,261) | **5,607** (5,420 to 6,143) | **5,439** (5,318 to 7,764) | **973** (948 to 1,702) | **105** (96 to 155) |

The total is the median of the runs' totals, not the sum of the column.

- **Most of the gain over the recorded total is not our work.** The strings kernel takes either about 1.7 s or about 3 s, depending on the build and not on the code ([the baseline](baseline/README.md#the-six-kernels) and [`boa-speed.md`](../boa-speed.md) describe it; the cause is not known). The same Boa 0.22.0 was on the slow side then and is on the fast side now. A later build can fall back.
- **JSON is faster:** 1,401 ms on the browser's commit and features of Boa against 1,904 ms on 0.22.0 as pinned in milestone 1, side by side. Which change did it was not looked into.
- **The other four kernels are as recorded,** within 7%.

## 3. The collection pause

[`probe/bench/gc-pause.html`](probe/bench/gc-pause.html) makes a tree of `div` elements by script, up to eight children for each parent, with a property set on one node in ten. That is the shape of milestone 4's program (`element`, `eager`). The tree is not in the document, so no style or layout is in the times. The page then calls `TestUtils.gc()` five times with the tree alive and once after letting it go. The page counts the tree after the five collections, so a tree that was lost cannot pass for a fast collection.

Milliseconds.

| Nodes | Build | One collection that frees nothing | The collection that frees the tree | Making the tree | Longest stop while making it |
| ---: | --- | ---: | ---: | ---: | ---: |
| 0 | `servoshell` on Boa | 0.4 (0.4 to 0.5) | 0.3 (0.3 to 0.4) | | |
| 0 | `servoshell`, `sm-nojit` | 0.2 (0.2 to 0.2) | 0.1 (0.1 to 0.2) | | |
| 0 | `servoshell`, SpiderMonkey | 0.2 (0.2 to 0.2) | 0.1 (0.1 to 0.2) | | |
| 100,000 | **`servoshell` on Boa** | **22.5** (21.8 to 25.5) | 16.6 (15.7 to 17.8) | 526 (517 to 550) | 29.5 (28.8 to 30.7) |
| 100,000 | Milestone 4's program, today | 17.6 (15.3 to 21.8) | 15.6 (14.5 to 16.4) | 72 | |
| 100,000 | Milestone 4's program, recorded | 18.3 (16.3 to 22.8) | 19.1 (16.8 to 21.4) | 74 | |
| 100,000 | `servoshell`, `sm-nojit` | 17.0 (16.4 to 18.4) | 4.6 (4.5 to 4.7) | 174 (169 to 180) | 2.1 (1.8 to 2.8) |
| 100,000 | `servoshell`, SpiderMonkey | 16.9 (16.6 to 18.5) | 4.6 (4.5 to 4.7) | 109 (108 to 115) | 1.4 (1.4 to 2.3) |
| 1,000,000 | **`servoshell` on Boa** | **298.3** (295.1 to 306.5) | 205.0 (195.6 to 210.2) | 5,335 (5,285 to 5,357) | 262.5 (259.9 to 271.9) |
| 1,000,000 | Milestone 4's program, today | 238.6 (232.3 to 268.5) | 206.5 (203.1 to 213.0) | 1,135 | |
| 1,000,000 | Milestone 4's program, recorded | 236.3 (230.5 to 294.5) | 212.3 (207.4 to 213.7) | 1,122 | |
| 1,000,000 | `servoshell`, `sm-nojit` | 182.1 (181.2 to 183.6) | 44.4 (44.2 to 46.6) | 1,857 (1,842 to 1,885) | 108.2 (106.8 to 110.5) |
| 1,000,000 | `servoshell`, SpiderMonkey | 183.6 (181.9 to 184.4) | 44.2 (44.1 to 44.4) | 1,230 (1,207 to 1,242) | 108.1 (106.8 to 111.2) |

"Longest stop" is the longest time that 1,000 nodes in a row took to make. A pause in the browser holds the way through the event loop too; the rows for 0 nodes show that this and the page's own heap are under half a millisecond.

- **The machine is comparable with the recorded one:** milestone 4's program gives its recorded pauses again, within 4%.
- **The browser adds 25% to the pause at 1,000,000 nodes.** The cause was not looked into. A `div` of the browser is a larger struct than the program's bare `Element` (368 bytes against 352), and its nodes belong to a document.
- **SpiderMonkey also stops for long** in a full collection that a test asks for: 182 ms against Boa's 298. The larger differences are elsewhere. Freeing the tree takes Boa 4.6 times as long, and making it 2.9 times as long as SpiderMonkey's interpreter.
- **A page meets these stops without asking for a collection.** While the tree of 1,000,000 nodes grew, script on Boa once stood still for about 260 ms, against 108 ms on SpiderMonkey.

## 4. What this does not say

- **Nothing about real sites.** Risk R3 of [the plan](../boa-swap.md#7-open-risks) sets its limit of 50 ms, and section 8 there its limit of 100 ms, for the target sites. That needs those sites to run on this build. A real page also has style, layout data, listeners and script objects of its own.
- **Not where between 100,000 and 1,000,000 nodes the pause passes 50 ms.**
- **Linux only,** one machine.

## 5. How to repeat it

From the root of a checkout, with the tools of [building.md](../../building.md). Each build replaces the last one, so copy the program away:

```sh
./mach build --release --features boa && cp target/release/servoshell /tmp/servoshell-boa
./mach build --release --features spidermonkey && cp target/release/servoshell /tmp/servoshell-sm

M=docs/design/boa-swap/measure
export RUNS=1
for turn in 1 2 3 4 5 6 7; do
  $M/run_kernels.sh /tmp/servoshell-boa boa-servoshell
  $M/bench_boa.sh fork      # Boa alone, at the commit that the browser has
  $M/bench_boa.sh pin       # Boa alone, 0.22.0 as in the baseline
  $M/run_kernels.sh /tmp/servoshell-sm sm-nojit --pref js_disable_jit=true
  $M/run_kernels.sh /tmp/servoshell-sm sm
done > kernels.txt
python3 $M/kernel_table.py < kernels.txt

python3 $M/gc_pause.py --runs 7 boa=/tmp/servoshell-boa \
    sm-nojit=/tmp/servoshell-sm,--pref,js_disable_jit=true sm=/tmp/servoshell-sm

cargo run --release -p script_tests --no-default-features --features boa,dom-live-count \
    --example dom_nodes_real -- --kinds element --modes eager --sizes 100000,1000000 --runs 7
```

`kernel_table.py` fails if two runs disagree on a checksum. `gc_pause.py` fails if a run ends early or leaves out a size.
