<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Hot functions through the compiler that WebAssembly already has

The tools and figures of [hot-functions.md](../../../design/boa-swap/hot-functions.md). Linux, x86-64, root for the processor's counters. The figures are from an AMD Ryzen 7 5800X shared with other work, 1 January 2027.

| File | What it does |
| --- | --- |
| `kernels.py`, `sha256.js` | Writes the small scripts for `../calls/counts.py`. `sha256.js` is the hash in the form of js-sha256, whose licence is in it |
| `block_table.py` | The cost of a block of the hash and of a short text, from the tables of `counts.py` |
| `shapes.py` | Which share of a visit's opcodes runs in functions that only calculate, from the tables of a browser that counts opcodes by function ([`../heat/`](../heat/README.md)) |
| `count_calls.py` | Lets that browser count who calls whom too, and which calls come through a built-in function. For measuring only, never for a merge |
| `groups.py` | What handing over functions could save at most, each by itself and in groups that call each other, from those counts |
| `plain_part.py` | Which part of that time is in plain opcodes: the last column of the table in the design page, from the first visit of each position |

| Figures | |
| --- | --- |
| `loops-0.tsv`, `loops-1.tsv`, `loops-2.tsv` | Every run of the hash in each form, five rounds in turns, one file for each link of the programs |
| `pulley-0.tsv`, `pulley-1.tsv`, `pulley-2.tsv` | A second series: Pulley's two loops (`hot` is the loop of today, `tail` the other), each without and with the compiler's optimisations (`none`, `speed`) |
| `ways-0.tsv`, `ways-1.tsv`, `ways-2.tsv` | A million ways into the module and back (`enter` less `nothing`), and a million questions to the engine (`out` less `out-none`) |
| `shapes.tsv` | What `shapes.py` gave for 14 positions, two visits each |
| `shapes-second.tsv`, `groups.tsv`, `groups-callbacks.tsv` | Two more visits of each position, with the counts of who calls whom: what `shapes.py`, `groups.py` and `groups.py --callbacks` gave |
| `replays.tsv` | The replays of position 89, for `../calls/rounds_table.py`. The number in a program's name is the link; with a `t` before it the browser has Pulley's tail loop. `pulley` has the compiler's optimisations in both; `block` and `both` are machine code without them. A round with a visit that began above load 6 or ended above load 10 was repeated and is not in the file |

The forms: `today` is the fork at `e173b4ea`, `rotate` the same with the opcode for turned bits. `block` replaces the function for a block only, `both` the function that reads the text too, `out` is `both` with a question to the engine for each character. `checked` looks at the kind of every value, all others take the kinds as known. Only the forms with `speed` in the name, and `pulley-tail` in `loops-*.tsv`, have the compiler's optimisations. `v8` is Node 22.23.3.

The module and the code around it are on the branch `spike/wasm-hot-561` of the fork: `core/engine/src/hot_trial/`, the small program in `core/engine/examples/call_run.rs`, and the trial under the ban on new machine code in `core/engine/examples/arena.rs`.

```sh
cd docs/measurements/boa-speed/hot-functions
python3 kernels.py KERNELS
python3 ../calls/counts.py 5 loops-0.tsv start,long,short today=.../call_run \
    native-both=/usr/bin/env,HOT_TRIAL=native:typed:both:5a80b339eaeb2a42:8b7b4ce78e76d9ad,.../call_run
python3 block_table.py loops-0.tsv loops-1.tsv loops-2.tsv
python3 shapes.py 89=COUNTS_FOLDER
python3 count_calls.py BOA_CHECKOUT   # after ../heat/count_by_function.py, then build servoshell with this Boa
python3 groups.py --parts 89=COUNTS_FOLDER
python3 ../calls/rounds_table.py replays.tsv today0 both0
```

`HOT_PRINT=1` prints the two numbers that `HOT_TRIAL` needs for a script's own functions. `counts.py` looks for its scripts in `../calls/kernels`. `../heat/count_by_function.py` is made for the fork at `52c01cd1`; at `e173b4ea` some of the places it edits had moved and were changed by hand. Recordings and the scripts in them are other people's and stay outside the repository.
