<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A translator for functions that only calculate

The tools and figures of [hot-functions-translator.md](../../../../design/boa-swap/hot-functions-translator.md). Linux, x86-64, root for the processor's counters. The figures are from an AMD Ryzen 7 5800X shared with other work, January 2027.

| File | What it does |
| --- | --- |
| `kernels.py`, `steps.js` | Writes the small scripts for `../../calls/counts.py`. `steps.js` is a small interpreter of our own in the manner of the group at position 14, in three forms |
| `table.py` | How many times as fast as Boa each program is, from the tables of `counts.py` |
| `steps.py` | What the translator says to the three forms of `steps.js`, and whether Boa, the translator and Node agree |
| `group14.py` | What the ten hottest functions of position 14 could save at most, from `position-14.tsv` and `copies.tsv` |

| Figures | |
| --- | --- |
| `final-BUILD-COPY.tsv` | Every run of the hash, five rounds in turns: two builds of the programs, three fresh copies of each, one file for each copy |
| `copies.tsv` | The way into a module and back with arrays of several sizes, five rounds |
| `steps.tsv` | The three forms of `steps.js`, three rounds |
| `slow-programs.tsv` | The five random programs that took over 20 seconds, three rounds each: Boa alone, with the translator, and with the test's own checks as well |
| `position-14.tsv` | Three visits to the recorded page: the steps of the site's own interpreter, what they write to its registers, and how many come before the first call of a page's function |

The translator is on the branch `spike/translator-2678` of the fork: `core/engine/src/translate/`, its tests in `core/engine/tests/translate.rs`, and two programs in `core/engine/examples/`, `translate_run.rs` for measuring and `translate_compare.rs` for random programs.

```sh
cd docs/measurements/boa-speed/hot-functions/translator
python3 ../kernels.py ../../calls/kernels && python3 kernels.py ../../calls/kernels
python3 ../../calls/counts.py 5 final-0-1.tsv empty,start,long,short,block,chars today=.../translate_run \
    pulley='/bin/sh,-c,exec "$0" "$1" pulley,.../translate_run'
python3 table.py today final-*.tsv
python3 group14.py position-14.tsv copies.tsv
.../translate_compare run FIRST_SEED SECONDS THREADS
.../translate_compare times SEED
```

The recording of position 14 and the tool that counted in it hold other people's script and stay outside the repository.
