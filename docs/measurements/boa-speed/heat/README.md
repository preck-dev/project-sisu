<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The loop and the plain opcodes, opcode by opcode

Read in [loop-and-opcodes.md](../../../design/boa-machine-code/loop-and-opcodes.md). Nothing here is used by the browser. Sites are named by their position in [the list](../../compatibility-target-sites.csv).

| File | What it does |
| --- | --- |
| `opcode_time.py` | The time of each opcode from samples, and with a count the calls and the heat of the functions |
| `count_by_function.py` | Puts the counter into a checkout of the fork at `52c01cd1`. For measuring only, never for a merge |
| `compiler_gain.py` | What a compiler could take off the wait at several sites, in seconds, by the groups of the note |
| `engine_sums.py` | Sums of `causes.py --tsv` over the 12 sites for four engines, with their errors, also without position 14 |
| `figures/quiet-visits.tsv` | The 144 quiet visits of 30 December with the pin `7d0bee8d`, by cause: `old` is Boa in an ordinary build, `boa` Boa with a recorded profile, `nojit` SpiderMonkey without its compilers, `sm` SpiderMonkey |
| `step_sums.py` | What each step of SpiderMonkey is worth: its compilers switched on one after the other, with errors, by round, also without position 14 |
| `figures/quiet-steps.tsv` | The 144 quiet visits of the second series of 30 December, by cause: `nojit` is SpiderMonkey without its compilers, `blinterp` with its generated interpreter, `baseline` with its simple compiler too, `sm` with all |
| `figures/visit-12.txt`, `figures/visit-014.txt` | Opcodes in the quiet live visits of 30 December until the page can be used: the 12 sites (**means for one site: times 12 for the sum**), and 14 alone |
| `figures/replay-*.txt` | Opcodes and functions at 14, 57, 89 and 95; `-second` has the second count |
| `iterator_time.py` | The time and the count of array patterns, of `for`-`in` loops and of reads that no cache answers. Read in [v8-blood.md](../../../design/v8-blood.md#counted-afterwards-ideas-1-and-2) |
| `figures/array-patterns.txt` | What it prints for the quiet visits (`old`) and for the counts of 14, 57, 89 and 95 |
| `figures/caches-given-up.txt` | Reads and writes by name at places that saw too many shapes, from replays with the counters of #2404 |
| `figures/compiler-12.txt`, `figures/parts-replays.txt` | What a simple compiler would bring, calculated: the 12 sites, and whole replays |

## Again

```sh
python3 count_by_function.py BOA_CHECKOUT   # then build servoshell with this Boa
OPCOUNT_DIR=counts python3 ../replay/counted_visit.py replay RECORDING URL COUNT.json COUNTING_SERVOSHELL
PROFILE=time python3 ../replay/counted_visit.py replay RECORDING URL OUT.json SERVOSHELL
python3 opcode_time.py SYMBOLS SERVOSHELL BOA_CHECKOUT/core/engine/src OUT.json counts
python3 compiler_gain.py SYMBOLS VISITS boa 14,28,95,100,63,22,80,77,99,84,94,56
python3 engine_sums.py figures/quiet-visits.tsv
python3 step_sums.py figures/quiet-steps.tsv
python3 iterator_time.py SYMBOLS VISITS old 14,28,95,100,63,22,80,77,99,84,94,56
python3 iterator_time.py --counts counts
```

- **The times come from the ordinary build, the counts from the counting one,** which runs 15 to 40 % more instructions.
- **A function's time is an estimate:** every opcode has one price for the whole visit.
- **95 never comes to rest,** so its counting replay is ended after 20 s, and its times are those of the live visits.
- **Two replays ran at once for a short time,** by mistake. That touched the first count of 57, which agrees with the second, and perhaps the second timed replays of 89 and 95. The times at 89 lie within 3 % of each other, and the replay times of 95 are not used.
- What the tools write holds other people's scripts and addresses, but for the counts: keep it outside the repository.
