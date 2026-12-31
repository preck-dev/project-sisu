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
| `steps.py` | Runs one round of a loop instruction by instruction and lists the functions in their order |
| `cycles_at.py` | Precise samples of a loop: which address the cycles belong to |
| `steps_table.py` | Both together, by step of a call, the empty loop taken off |
| `call_share.py` | How much of the script thread's samples are steps of a call and return outside the loop, from the profiles of the replays |
| `rounds_table.py` | Two builds on replayed sites, visit by visit in turns: the paired change with its 95 % range |

| Figures | |
| --- | --- |
| `loops.tsv` | Every run of the small loops, 31 December 2026. `base` is the fork at `dab28f42d`; the four `bare` forms are the branch `spike/bare-call-561`: the call as a function or put into the loop (`inline`), and with an opcode that takes its values from registers (`registers`); `v8` is Node 22.23.3 with `--jitless` |
| `parts.tsv` | The crude call taken apart, two series of five rounds. `bare` borrows the frame's pointers and makes `this` when it is read; `counted` counts the pointers, `this` makes `this` at each call, `counted-this` does both, so that only the way through the loop is new |
| `replays.tsv` | The ten rounds at positions 57, 89 and 100, 31 December 2026 to 1 January 2027. Good pairs only: a pair with a visit that began or ended above load 9 was repeated and is not in the file |

```sh
cd docs/measurements/boa-speed/calls
python3 kernels.py
python3 counts.py 5 loops.tsv all base=.../call_run bare=.../call_run-bare v8=/usr/bin/node,--jitless
python3 steps.py one 20 .../call_run --lines
python3 cycles_at.py one .../call_run at-one.txt
nm -n --defined-only -C .../servoshell > SYMBOLS && python3 call_share.py SYMBOLS VISIT.json...
python3 rounds_table.py ROUNDS.log base bare replays.tsv
```

`call_run` is an example of `boa_engine` on the branch that runs one script file, built with `annex-b,float16,intl_bundled,xsum`, `lto=fat`, one codegen unit and line tables. The replays use [`../replay/`](../replay/README.md); recordings hold other people's scripts and stay outside the repository.
