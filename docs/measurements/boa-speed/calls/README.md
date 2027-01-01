<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What a call costs, step by step

The tools and figures of [call-steps.md](../../../design/boa-swap/call-steps.md). Linux, x86-64, root for the processor's counters, nothing to install. The precise samples (`cycles_at.py`) need an AMD processor.

| File | What it does |
| --- | --- |
| `kernels.py` | Writes the small loops to `kernels/`: each a million rounds, so millions are figures for one round |
| `counts.py` | Runs programs in turns on the loops and reads cycles, instructions, missed branches and failed store forwards. Boa and `node --jitless` alike |
| `counts_rounds.py` | One round of `counts.py` over all loops, the programs in a new random order for each loop; for many programs and a lock that is given back between rounds |
| `split_table.py` | Section 7: the table of `split.tsv`, by loop and as a mean over the calls with a frame; the mean with the empty loop taken off and without, because the empty loop runs at 61 or 76 cycles by the link |
| `steps.py` | Runs one round of a loop instruction by instruction and lists the functions in their order |
| `cycles_at.py` | Precise samples of a loop: which address the cycles belong to |
| `steps_table.py` | Both together, by step of a call, the empty loop taken off |
| `call_share.py` | How much of the script thread's samples are steps of a call and return outside the loop, from the profiles of the replays |
| `rounds_table.py` | Two builds on replayed sites, visit by visit in turns: the paired change with its 95 % range |

| Figures | |
| --- | --- |
| `loops.tsv` | Every run of the small loops, 31 December 2026. `base` is the fork at `dab28f42d`; the four `bare` forms are the branch `spike/bare-call-561`: the call as a function or put into the loop (`inline`), and with an opcode that takes its values from registers (`registers`); `v8` is Node 22.23.3 with `--jitless` |
| `parts.tsv` | The crude call taken apart, two series of five rounds. `bare` borrows the frame's pointers and makes `this` when it is read; `counted` counts the pointers, `this` makes `this` at each call, `counted-this` does both: the short way through the loop (frame in place, moved arguments, one flag, the result handed straight over) without these two |
| `frame.tsv` | Today's call (`base`), the same with only the frame written in place (`frame`, fork commit `9c6f07792`, issue 2476) and `counted-this`: two series of six rounds, 1 January 2027, rounds 0 to 5 and 6 to 11 |
| `replays.tsv` | The ten rounds at positions 57, 89 and 100, 31 December 2026 to 1 January 2027. Good pairs only: a pair with a visit that began or ended above load 9 was repeated and is not in the file |
| `short-way-counts.tsv` | Section 6, 1 January 2027: instructions (callgrind) of a whole run of each loop. Columns: form (`base`: today's; `loop`, `run`, `handler`: the short way in the loop of simple opcodes, between it and the handlers, in the handler of `Call`; `args`: only the arguments, copied by `function_call`), `yes` for a build with a profile recorded on these loops, fork commit, loop, instructions, what the loop printed. `handler` is there twice, once for each commit |
| `short-way-cycles.tsv` | Section 6: user cycles of a whole run, nine rounds in turns, programs with a profile, no header. Columns: round, loop, form (`base` of `e173b4ea8`; `handler` and `run` of `99eedf0a4`), cycles, load |
| `split.tsv` | Section 7, 1 January 2027: every run of the short way with single parts left out, twelve rounds. `FORM.LINK`: link 0 as the linker lays it out, 1 and 2 with `--shuffle-sections=.text*=1` and `=2`. `base` is the fork at `e173b4ea8`, the others the branch `spike/bare-parts-561` (`740c232f`) |

The forms of `split.tsv` are switches of the compiler (`RUSTFLAGS`), all with `--cfg bare_counted --cfg bare_this`:

| Form | Switches beside these |
| --- | --- |
| `whole` | none |
| `no-operator`, `no-return`, `no-place`, `no-find` | `bare_no_operator`, `bare_no_return`, `bare_no_place`, `bare_no_find` |
| `none` | these four together |
| `safe`, `safe-outside` | `bare_safe`; `bare_safe` and `bare_outside` |
| `tuned`, `tuned-outside` | `bare_safe` and `bare_tuned`; these and `bare_outside` |

Its loops are `empty`, `nothing`, `one`, `strict`, `three`, `method`, `operator`, `kept` and `scope` of `kernels.py`, and `array` and `builtin`.

The loops of the two `short-way` files have the same frame as those of `kernels.py`. `empty`, `nothing`, `one`, `strict`, `three`, `method`, `operator` and `kept` are the same, and so are `array` and `builtin`; the other two are not in `kernels.py`. These four run `s = (s + a[i & 3]) & 65535` with `var a = [1, 2, 3, 4]` (`array`), `s = (s + Math.abs(i)) & 65535` (`builtin`), `{ o.k = i; s = (s + o.k) & 65535; }` with `var o = { k: 1 }` (`property`) and `{ var t = i / 2; s = (s + (t % 7 | 0) + (typeof t).length) & 65535; }` (`handlers`).

```sh
cd docs/measurements/boa-speed/calls
python3 kernels.py
python3 counts.py 5 loops.tsv all base=.../call_run bare=.../call_run-bare v8=/usr/bin/node,--jitless
python3 steps.py one 20 .../call_run --lines
nm -n --defined-only -C .../servoshell > SYMBOLS && python3 call_share.py SYMBOLS VISIT.json...
python3 rounds_table.py replays.tsv base bare
for round in $(seq 12); do python3 counts_rounds.py $round split.tsv base.0=.../base-0 base.1=.../base-1 ...; done
python3 split_table.py split.tsv
```

The table of the steps, from addresses and samples of the loop with the call and of the empty one. The two last numbers are the cycles of one round of each, the medians of `base` in `loops.tsv`:

```sh
for kernel in one empty; do
    ADDRESSES=ins-$kernel.txt python3 steps.py $kernel 20 .../call_run
    ROUNDS=150000000 python3 cycles_at.py $kernel .../call_run at-$kernel.txt
done
python3 steps_table.py .../call_run one 379.4 81.2
```

With fewer `ROUNDS` the empty loop has ended before the sampling begins, half a second after the start.

**`steps_table.py` fits the fork at `dab28f42d` and no other commit:** it finds the steps by line numbers of the source. With another commit it gives a wrong table and no error.

`call_run` is an example of `boa_engine` on the branch that runs one script file, built with `annex-b,float16,intl_bundled,xsum`, `lto=fat`, one codegen unit and line tables. The replays use [`../replay/`](../replay/README.md); recordings hold other people's scripts and stay outside the repository.
