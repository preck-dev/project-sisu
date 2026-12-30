<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The tools and figures of v8-without-compiler.md

They belong to [v8-without-compiler.md](../v8-without-compiler.md) (issue #561). No code of V8 is here. Sites are named by their position in [the list](../../measurements/compatibility-target-sites.csv).

| File | What it does |
| --- | --- |
| `steps.c` | A library that is loaded before either program (`LD_PRELOAD`). It notes the clock and the processor time at each step, and takes samples of the script's thread by frame pointers. Neither program is changed, and it needs no rights |
| `build_samples.sh` | The build of Boa for the samples |
| `take.py` | Runs the scripts of the sites in every program, in turns. The switches of V8 are in it |
| `gather.py` | Makes rows and named stacks of what `steps.c` left |
| `times.py`, `paired.py` | The sums; the ratios round by round |
| `parts.py`, `boa_rules.py` | Divide the samples by the kind of work |
| `inside.py` | What Boa's largest parts consist of |
| `amount.py` | How much text each engine reads in full |
| `which.py` | The option `--steps` of the tables: the counted steps, the others, all, or single ones |
| `one_script.py` | The script that nine sites share, with the stand-in's `atob` and with a real one |

| Result | From |
| --- | --- |
| `results/times.txt`, `times.tsv` | Boa, the build for the samples and V8, five rounds |
| `results/parts.txt`, `inside.txt` | The samples, four rounds, one for each millisecond |
| `results/all-steps.txt` | The same rows and samples, with the 767 steps that throw as well |
| `results/one-script.txt` | The same for the one script alone, and `one_script.py` on another machine (AMD Ryzen 7 5800X, shared), with `bin/pjm-pgo` of the table below |
| `results/switches.txt`, `switches.tsv` | V8 with single features off, three rounds |
| `results/trials.txt`, `trials.tsv` | The four trials in the fork, six rounds, built without a profile |
| `results/amount.txt` | `amount.py`. Boa's counts come from a build with counters that is not kept here |

The rows of single steps and the recorded scripts stay outside the repository.

## The programs

Linux x86-64, 30 December 2026, Intel Xeon Platinum 8581C, 32 threads, Debian 13, shared.

- **V8:** Google's build of `d8`, 16.2.97, as in [v8-blood](../v8-blood/README.md).
- **Boa:** `preck-js-measure` of `dev` at `a65d7c7a2f`, Boa at `ef9bd58b`, built by `etc/pgo/build.py` with the training for `preck-js-measure`.

| Program | SHA-256 |
| --- | --- |
| `bin/pjm-pgo` (`boa`) | `35d5b48a64fcaeafb5c13c46d1013ea59bbfc24f4c7e14c5b59102cd17a8e3b2` |
| `bin/pjm-samples` (`boa-samples`) | `268c2b68371b351d7fd813dd1f77b4ab3531a531d75c87d6dc22b1fbfa051033` |

**A trap with recorded profiles.** A profile finds a function by its name in the program. `CARGO_PROFILE_RELEASE_DEBUG`, `CARGO_PROFILE_RELEASE_STRIP` or another name mangling than in the recording change those names. The build then runs through without a word and is as slow as one without a profile. It happened twice here. So `build_samples.sh` gives everything through `RUSTFLAGS`, in the recording too, and the proof is the time: 1.76 times V8 against 1.71 for the release build, where the two wrong builds were as slow as one without a profile.

## Again

In the lab folder of [v8-blood](../v8-blood/README.md#again), with its `jail.sh` and `drive.js`, these tools and the programs in `bin/`:

```sh
clang -O2 -Wall -shared -fPIC -o steps.so steps.c -ldl -lrt
./jail.sh python3 take.py times 5 6 0 v8,boa,boa-samples
python3 gather.py times times.tsv
python3 times.py times.tsv sums.tsv
python3 paired.py times.tsv v8
./jail.sh python3 take.py samples 4 6 1000 v8,boa-samples
python3 gather.py samples samples.tsv samples.json
python3 parts.py samples.json samples.tsv v8
python3 parts.py samples.json samples.tsv boa-samples
python3 inside.py samples.json samples.tsv
```

With `--steps all` at the end, `times.py`, `paired.py`, `parts.py` and `inside.py` make `all-steps.txt`. With `--steps 047/030.js,125/040.js,143/041.js,171/045.js,173/004.js,174/113.js,182/048.js,184/050.js,187/054.js` they make `one-script.txt`, and its end is from:

```sh
python3 one_script.py bin/pjm-pgo docs/measurements/boa-vs-spidermonkey/shim.js rec/scripts/047/030.js
```
