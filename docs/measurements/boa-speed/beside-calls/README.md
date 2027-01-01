<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Where the time goes beside calls

The tools and figures of [beside-calls.md](../../../design/boa-swap/beside-calls.md). Linux, x86-64, root for the processor's counters, nothing to install. The figures are from an AMD Ryzen 7 5800X shared with other work.

| File | What it does |
| --- | --- |
| `hot_functions.py` | The functions that ran the most opcodes in a counting replay, each with its most frequent opcodes |
| `mean_kinds.py` | `../replay/by_kind.py` over many visits: the mean share of each kind of work and of each function, and what runs below the loop, by handler |
| `kernels.py` | Writes the small loops for `../calls/counts.py` |
| `turned_bits.py` | Counts the places in a recording's scripts that turn the bits of a number |
| `turned-kinds.js` | Turned bits of 23 kinds of value, each against the same steps with the numbers in variables. Prints `wrong 0` when all are alike |

| Figures | |
| --- | --- |
| `kinds-boa.txt` | What `mean_kinds.py` gave for Boa, the fork at `dab28f42d`: 20 visits at 89, four each at 100 and 14, 31 December 2026 and 1 January 2027 |
| `kinds-v8.txt` | The same for Chromium with `--jitless`: two visits at 89, one each at 100 and 14; functions of its C++ are left out |
| `loops.tsv` | Every run of the small loops, seven rounds in turns, 1 January 2027. `base` is the fork at `b28dcdbd`, `rotate` the same with the trial (branch `spike/rotate-561`), `v8` is Node 20.19.2 with `--jitless` |
| `turned-bits.tsv` | What `turned_bits.py` gave for the recording of 23 December 2026: places for each position |
| `replays.tsv` | The replays of both browsers in turns, for `../calls/rounds_table.py`. Good pairs only: a pair with a visit that began above load 6 or ended above load 10 was repeated and is not in the file |

```sh
cd docs/measurements/boa-speed/beside-calls
python3 kernels.py
python3 ../calls/counts.py 7 loops.tsv empty,closure,fill,hash,join,many-shapes,one-shape,sum-of-four,turn,turn-assigned \
    base=.../call_run-base rotate=.../call_run-rotate v8=/usr/bin/node,--jitless
nm -n --defined-only -C .../servoshell > SYMBOLS
python3 mean_kinds.py boa 0.6 SYMBOLS .../servoshell .../core/engine/src VISIT.json...
python3 turned_bits.py REC.tar.zst turned-bits.tsv
python3 ../calls/rounds_table.py replays.tsv base rotate
```

`counts.py` prints each loop for a million rounds. Three loops have fewer: `hash` 8,000 blocks, `fill` and `join` 20,000 texts. Multiply by 125 and by 50 for the cost of one.

`hot_functions.py` needs the table of a browser that counts opcodes by function ([`../heat/`](../heat/README.md)). Recordings and the scripts in them are other people's and stay outside the repository.
