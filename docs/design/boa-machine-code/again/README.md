<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The figures behind weighed-again.md

Nothing here is used by the browser. Sites are named by their position in [the list](../../../measurements/compatibility-target-sites.csv).

| File | What it does |
| --- | --- |
| `visits.py`, `visits_v8.py` | Visits with several engines in turn, processor time of every thread each half second |
| `table.py` | [`results/visits.tsv`](results/visits.tsv) and the medians of section 1 |
| `parts.py` | A profile of the script threads by the groups of the note, and the bounds of section 1. Its output: [`results/parts.txt`](results/parts.txt) |
| `shapes.js`, `shapes.sh` | The seven loops of section 2 on every engine: [`results/shapes.tsv`](results/shapes.tsv) |
| `functions.js`, `shared.py` | Functions with the same text on several sites, section 3: [`results/shared.txt`](results/shared.txt) |
| `same_texts.js` | Functions that two visits, or two releases of a library, have in common |

## The programs

Linux, 27 December 2026. `visits.py` and `shapes.sh` take a folder with these names:

- `servoshell-all`: the build "with both topics" of [boa-speed.md](../../boa-speed.md) (issue 2079): `dev` at `ced7bf9d4` with fork pull requests 179 and 180, and with the change to texts before an `eval` that showed no gain there.
- The others start one servoshell with SpiderMonkey, with preferences:

| Name | Preferences |
| --- | --- |
| `sm-nojit` | `js_disable_jit=true` |
| `sm-blinterp` | `js_baseline_jit_enabled=false`, `js_ion_enabled=false` |
| `sm-baseline` | `js_ion_enabled=false` |
| `sm-full` | none |

Such a program is two lines: `#!/bin/sh` and `exec .../servoshell --pref js_ion_enabled=false "$@"`.

V8 is Chromium 156.0.8078.159 for the visits and Node 22.23.3 for the loops, two versions of V8. `v8-ignition` in the table is `--no-sparkplug --no-maglev --no-turbofan`; it is close to `--jitless` everywhere, so the note leaves it out.

## Again

```sh
cd docs/design/boa-machine-code/again
PRECK_HEADLESS=.../preck-headless python3 visits.py out 57,64,26,89 5 PROGRAMS sm-nojit,sm-blinterp,sm-baseline,sm-full,servoshell-all
python3 visits_v8.py out-v8 57,26,89 5
python3 table.py results/visits.tsv out out-v8
bash shapes.sh PROGRAMS 5 > results/shapes.tsv
python3 shared.py ../../../.. RECORDING out-shared
python3 parts.py ../../../measurements/boa-speed/pages SYMBOLS PROFILE.json.gz...
```

- `RECORDING` is the one that [`bench.py`](../../../measurements/boa-speed/bench.py) wants. The scripts of the sites belong to others and are not in the repository.
- The profiles are those of [`pages.py`](../../../measurements/boa-speed/pages/pages.py), and `SYMBOLS` is `nm -n --defined-only PROGRAM | c++filt`.
- The profiles of 26 and 89 were made with a build of `dev` at `6903570f2`.
- The visits with V8 ran beside those with the others for part of the time. The load of each visit is in the table. Four more visits each to 89 with `servoshell-all` and `sm-nojit` came at the end, because most of theirs got past the check.
- One visit to 89 (`sm-blinterp`, 2.1 s, "site") got in without a check. It is in the table and in no figure of the note.
- The scripts of the human check were kept from two visits to position 57 with Boa. The library of section 3 is `recaptcha__en.js`, from the recording and from its public address on 27 December.
