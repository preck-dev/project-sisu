<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The figures behind after-switch.md

Nothing here is used by the browser. Sites are named by their position in [the list](../../../measurements/compatibility-target-sites.csv). What the tools write holds other people's scripts and addresses: keep it outside the repository.

| File | What it does |
| --- | --- |
| `until_usable.py` | Live visits with several engines in turn: the time until the page can be used, and the processor time of every script thread; with `PROFILE=1` samples too |
| `table.py` | Its visits as [`results/visits.tsv`](results/visits.tsv), and the medians |
| `distance.py` | The distance to SpiderMonkey, step by step: [`results/distance.txt`](results/distance.txt) |
| `for_parts.py` | A profile of [`counted_visit.py`](../../../measurements/boa-speed/replay/counted_visit.py) in the form that [`parts.py`](../again/parts.py) reads |
| `loop-trial.py` | The trial of the first step: a change of the fork at `2e919639`, only to measure |

| Figures | |
| --- | --- |
| `results/quiet-run.tsv` | Seconds until usable in the quiet run of 28 December, medians of three visits: the eleven sites with the longest delay on Boa, and the human checks at 89 and 57. How it was done, and the classes of all 100 sites: [gate.md, section 2.1](../../boa-swap/gate.md#21-line-3-the-differences-on-the-target-sites) |
| `results/parts.txt` | The profiles by the groups of the note, and the bounds |
| `results/at-78.txt` | Two shares at 78 that the groups do not show: functions compiled at their first call, and young collections, each with all that it calls |
| `results/by-kind.txt` | The replays by kind of work, Boa and V8 ([`by_kind.py`](../../../measurements/boa-speed/replay/by_kind.py)) |
| `results/opcodes.txt` | The share of each opcode with everything it calls ([`by_opcode.py`](../../../measurements/boa-speed/replay/by_opcode.py), without counts) |
| `results/calls.md` | The counted replays of topic 2, calls ([after-switch.md](../after-switch.md), section 5), with the same tools |
| `results/replays.tsv` | The counted replays of the visits' build (`boa`) and of the trial (`boa-base`, `boa-numbers`, `boa-names`). Those of topic 2 are in `results/calls.md` |

## The programs

Linux x86-64, 28 December 2026, AMD Ryzen 7 5800X, 16 threads, shared: its load is in both tables.

- **`boa`:** servoshell, release build of `dev` at `0190f6b0e7` with the fork at `2e919639` (the pin of pull request 2228). It does not have the long collections in slices (fork pull request 195).
- **`sm-full`:** servoshell with SpiderMonkey, release build of `dev` at `498513202f`. The other three are the same program with the preferences of [`again/`](../again/README.md#the-programs): `sm-nojit`, `sm-blinterp`, `sm-baseline`.
- **`v8-*`:** Chromium 156.0.8078.159 with `--jitless`; `--no-sparkplug --no-maglev --no-turbofan` (`v8-ignition`); `--no-maglev --no-turbofan --always-sparkplug` (`v8-baseline`); nothing (`v8-full`).
- **The trial:** servoshell of `dev` at `c0878293cf` with the fork at `2e919639`, as it is and with the two forms of `loop-trial.py`, built in one job on GitHub's machines (run 52320504754).

The ten sites are ten of the eleven with the longest delay on Boa in the quiet run of the 100 sites on 28 December (issue #2209, Boa pin `554f5a71`): the median of three visits, Boa less SpiderMonkey. They were chosen before 28 to 46 were visited again; with those visits 40 is tenth and 80 eleventh. 40 was not measured here.

## Again

```sh
cd docs/design/boa-machine-code/after-switch
export PRECK_HEADLESS=.../preck-headless
PROFILE=1 python3 until_usable.py profiled 14,28,95,100,36,78,63,22,26,80 1 PROGRAMS servoshell-boa
python3 until_usable.py visits 14,28,95,100,36,78,63,22,26,80 3 PROGRAMS servoshell-boa,sm-nojit,sm-blinterp,sm-baseline,sm-full
python3 table.py visits results/visits.tsv
python3 distance.py results/visits.tsv results/replays.tsv > results/distance.txt
python3 ../again/parts.py ../../../measurements/boa-speed/pages SYMBOLS profiled/*/servoshell-boa-1.json.gz
```

- `PROGRAMS` holds the programs, and `preck-wasm-compiler` beside them. `parts.py` finds the program by `servoshell` in its name. `table.py` and `distance.py` call Boa's `boa`.
- The replays are made as in [`replay/`](../../../measurements/boa-speed/replay/README.md#again). Position 14 is recorded with the settings of the window, 57 with the clock set back to its recording.
- **Not every site can be replayed.** 36 stops early without a network; 28, 63 and 80 keep working until the visit is cut off after 120 s, so the whole visit says nothing there. They are in the live visits only, and so is 95, which was not recorded.
