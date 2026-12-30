<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The tools and figures of v8-blood.md

They belong to [v8-blood.md](../v8-blood.md) (issue #2415). No code of v8-blood or V8 is here. Sites are named by their position in [the list](../../measurements/compatibility-target-sites.csv).

**v8-blood and Blood are unreviewed.** Run them only on a machine without keys or tokens, and only through `jail.sh`. Keep the recorded scripts, and what the tools write about single steps, outside the repository.

| File | What it does |
| --- | --- |
| `jail.sh` | Runs a command that sees only the lab folder and the system, without a network |
| `run_engines.py` | Runs the scripts of the sites, of recorded visits or our loops on every engine in turns |
| `drive.js` | Does in V8's shell what `preck-js-measure` does with Boa and SpiderMonkey |
| `console.js`, `pause.js` | `console.log` for the loops that use it; the longest stop of the collector |
| `limits.py` | The ban on new machine code, endless scripts, full memory, `Intl`, `WebAssembly` |
| `libraries_jitless.py` | The 12 libraries of v8-blood's own test with both interpreters |
| `count_unsafe.py` | The functions of v8-blood that may use raw memory. Run it in v8-blood's folder |
| `tables.py` | Makes the tables from the rows of `run_engines.py` |

| Result | From |
| --- | --- |
| `results/loops.tsv`, `loops.txt` | Our loops, five rounds: the rows and the table |
| `results/sites.txt`, `sites-sums.tsv` | The scripts of the sites, five rounds: the table, and the sums of each round. The rows of the single steps are not here |
| `results/limits.tsv` | `limits.py` |
| `results/small-programs.txt` | v8-blood's `tools/bench/run.py`, second run. Columns: v8-blood, v8-blood `--jitless`, V8 `--jitless`, V8, Node `--jitless`, Node |
| `results/libraries.txt`, `libraries-jitless.txt` | v8-blood's `tools/libraries/run.py`, and `libraries_jitless.py` |
| `results/copied-loops.txt`, `copied-sites.txt` | Boa with the way to the next opcode copied (`boa-copied`), section 7 |

## The programs

Linux x86-64, 30 December 2026, Intel Xeon Platinum 8581C, 32 threads, Debian 13, shared.

- **v8-blood:** commit `4ea6687dbed81d2da41e94b1e7ba8101ec476811`, Blood 0.0.22, LLVM 23.1.8, `python3 tools/build/release.py --pgo -o out/d8`.
- **V8:** Google's build of `d8`, 16.2.97. **Node:** 26.15.1.
- **Boa and SpiderMonkey:** `preck-js-measure` of `dev` at `f14ae9b4c0`, release build, Boa at `ef9bd58b`, `mozjs` 0.29.2. `boa-copied` has `-Cllvm-args=-tail-dup-pred-size=1000 -Cllvm-args=-tail-dup-succ-size=1000` as well.

| Download | SHA-256 |
| --- | --- |
| `blood-0.0.22-linux-x86_64.tar.gz` | `f2189452575967f00d754e8a9c67dc6a915f9d8e8110b65514dcf52547e20b7b` |
| `LLVM-23.1.8-Linux-X64.tar.zst` | `d14d3b1a4aa77813d489e79ea27c9dd8f9d560f6be416ece307dffaf8e3a4c0b` |
| `node-v26.15.1-linux-x64.tar.xz` | `382e7f8a496c242fcfa2063d23d7904cb5b0629a6cb059e26548f047511e41ae` |
| `d8.zip` | `2a7715fe98c9361dbfca96d6b06ca17c7ac36b4371988f6748114ee5901f8303` |

## Again

The lab folder holds `jail.sh`, the tools, `d8-blood` (the built shell), `d8/`, `node/`, `blood/`, `llvm/`, `v8-blood/`, and:

- `bin/pjm-boa` and `bin/pjm-sm`: `preck-js-measure` with each engine
- `rec/`: the unpacked recording of the sites ([`boa-speed/`](../../measurements/boa-speed/README.md))
- `docs/`: this repository's `docs/`
- `loops/`: `kernels.js`, `pixels.js`, `sites-1991.js`, the output of `obfuscated.py`, `small-arrays.js` with a last part that takes the best of five rounds with `Date.now()`, `pause.js`, and `prelude/console.js`

```sh
./jail.sh python3 limits.py ./d8-blood d8/d8 > limits.tsv
./jail.sh python3 run_engines.py loops.tsv 5 1 loops
./jail.sh python3 run_engines.py sites.tsv 5 4 sites
python3 tables.py loops loops.tsv
python3 tables.py sites sites.tsv sites-sums.tsv
```

LLVM's archive needs `zstd -d --long=30`.
