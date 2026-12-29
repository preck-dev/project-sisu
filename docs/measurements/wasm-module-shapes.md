<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The slow and large shapes of WebAssembly modules, on Linux and Windows

What `every_shape_ends_within_the_limits` (`preck/wasm-compiler/tests/process.rs`) printed for each of its 67 shapes (issue #2121), in the first run of the workflow [`Release checks`](../../.github/workflows/release-checks.yml), 27 December 2026 (run 52099520327): a release build, one run on each of GitHub's runners `ubuntu-24.04` and `windows-2022`. Each shape was compiled in a compiler process of its own, under the limits that the browser's compilers have ([milestone 8](../design/boa-swap/milestone-8.md), section 7).

- **Every shape ended within the limits on both systems:** in the first run, 51 were compiled and 16 ended at a limit, the same ones on both. The test does not say which limit.
- **How one shape ends differs from run to run:** "24 functions of 267 calls of 1,000 values" lies at the limit of 60 s of processor time. In the second run (52103280436, the same day) Linux compiled it, in 60.3 s with 172870 KiB of code, so 52 were compiled and 15 ended at a limit there. Windows ended it at a limit in both runs (62.2 s and 65.3 s). Either ending passes.
- The longest took 60.1 s on Linux and 67.0 s on Windows; the test gives up after 180 s.
- The test itself took 376 s on Linux and 410 s on Windows. With the build, the job took 11 minutes on Linux and 18 on Windows.

The times are of one run on shared runners, so they will differ from run to run, and with them how a shape at a limit ends. Each run of the workflow prints the same lines in its log.

"Ended at a limit" means that the compiler was gone, or had not sent its code: the page would get a `RangeError`.

| Shape | Linux | Windows | How it ended (the same on both in this run) |
| --- | ---: | ---: | --- |
| 12 functions of 267 calls of 1,000 values | 35.4 s | 40.2 s | compiled, 86468 KiB of code |
| 24 functions of 267 calls of 1,000 values | 60.1 s | 62.2 s | ended at a limit (at the limit: see above) |
| 20,000 exported functions of one call of 100 values | 6.32 s | 6.61 s | compiled, 41246 KiB of code |
| 48,000 exported functions of one call of 100 values | 14.9 s | 15.5 s | compiled, 99136 KiB of code |
| one long body | 0.47 s | 0.47 s | compiled, 65 KiB of code |
| 49,999 locals live at once | 0.04 s | 0.05 s | compiled, 65 KiB of code |
| 100,000 nested blocks | 0.44 s | 0.40 s | compiled, 833 KiB of code |
| many functions | 0.86 s | 1.03 s | compiled, 97 KiB of code |
| a br_table of 700 targets across 700 locals | 1.12 s | 1.12 s | compiled, 1729 KiB of code |
| a br_table of 4,000 targets across 250 locals | 0.36 s | 0.40 s | compiled, 513 KiB of code |
| 8,000 nested loops across 250 locals | 1.65 s | 1.57 s | compiled, 513 KiB of code |
| four functions near the limit | 4.11 s | 4.35 s | compiled, 6913 KiB of code |
| a br_table of 50,000 targets | 20.9 s | 23.1 s | compiled, 2497 KiB of code |
| a br_table across 10,000 live locals | 3.78 s | 4.01 s | compiled, 4417 KiB of code |
| many br_tables of 50,000 targets | 60.1 s | 67.0 s | ended at a limit |
| a br_table of 1,000 targets across 1,000 locals | 3.04 s | 3.62 s | compiled, 4417 KiB of code |
| 4,000 nested loops across 1,000 locals | 2.84 s | 3.39 s | compiled, 257 KiB of code |
| a br_table of 50,000 targets in a later function | 20.9 s | 24.4 s | compiled, 2497 KiB of code |
| six functions near the limit | 5.96 s | 6.34 s | compiled, 10305 KiB of code |
| 200 calls of 1,000 values | 2.18 s | 2.24 s | compiled, 5507 KiB of code |
| 3,000 calls of 1,000 values | 1.77 s | 2.08 s | ended at a limit |
| 300 blocks of 1,000 values | 0.26 s | 0.35 s | compiled, 67 KiB of code |
| 1,000 blocks of 1,000 values | 1.25 s | 0.82 s | ended at a limit |
| 100 loops of 1,000 values | 0.37 s | 0.35 s | compiled, 67 KiB of code |
| 300 loops of 1,000 values | 1.64 s | 1.22 s | ended at a limit |
| 150,000 loads | 1.03 s | 1.01 s | compiled, 3265 KiB of code |
| 500,000 loads | 3.53 s | 3.04 s | ended at a limit |
| 900,000 tests for zero | 0.63 s | 0.58 s | compiled, 65 KiB of code |
| 7,000,000 tests for zero | 1.89 s | 1.74 s | ended at a limit |
| 40,000 conversions | 0.10 s | 0.11 s | compiled, 577 KiB of code |
| 3,500,000 conversions | 5.53 s | 6.01 s | ended at a limit |
| 3,000 copies of memory | 0.22 s | 0.25 s | compiled, 513 KiB of code |
| 500 functions of 50,000 locals | 1.34 s | 1.90 s | compiled, 194 KiB of code |
| 10,000 functions of 50,000 locals | 28.3 s | 36.7 s | compiled, 2964 KiB of code |
| 50,001 empty functions | 2.29 s | 2.35 s | compiled, 5824 KiB of code |
| small br_tables up to the cap | 19.1 s | 19.6 s | compiled, 35294 KiB of code |
| 140 ifs of 1,000 values | 0.12 s | 0.13 s | compiled, 67 KiB of code |
| 200 indirect calls of 1,000 values | 2.06 s | 2.15 s | compiled, 5507 KiB of code |
| 600 types of 2,000 values | 5.41 s | 5.57 s | compiled, 33610 KiB of code |
| 700 types of 2,000 values | 6.22 s | 6.58 s | compiled, 39191 KiB of code |
| 600 named functions of 2,000 values | 5.70 s | 5.66 s | compiled, 32653 KiB of code |
| 700 named functions of 2,000 values | 6.48 s | 6.93 s | compiled, 38042 KiB of code |
| 40,000 exported functions | 4.24 s | 4.56 s | compiled, 11890 KiB of code |
| 50,000 elements at an offset from a global | 1.17 s | 1.41 s | compiled, 3009 KiB of code |
| 55,000 elements at an offset from a global | 1.29 s | 1.52 s | compiled, 3329 KiB of code |
| 200,000 elements at a constant offset | 0.01 s | 0.01 s | compiled, 260 KiB of code |
| 100,000 passive elements | 0.95 s | 1.22 s | compiled, 1601 KiB of code |
| 110,000 passive elements | 1.02 s | 1.36 s | compiled, 1729 KiB of code |
| 14,000 data segments at an offset from a global | 1.47 s | 1.78 s | compiled, 2820 KiB of code |
| 16,000 data segments at an offset from a global | 1.71 s | 2.03 s | compiled, 3223 KiB of code |
| 99,000 data segments at a constant offset | 0.04 s | 0.04 s | compiled, 129 KiB of code |
| images of 7 memories of 16 MiB | 0.83 s | 0.63 s | compiled, 114753 KiB of code |
| images of 9 memories of 16 MiB | 1.10 s | 0.90 s | compiled, 147521 KiB of code |
| 16 tables of a million elements | 0.74 s | 0.63 s | compiled, 78190 KiB of code |
| 100 tables of a million elements | 1.54 s | 1.10 s | ended at a limit |
| a constant expression of 700,000 terms | 2.31 s | 2.64 s | ended at a limit |
| 99,000 data segments spread over 16 MiB | 2.50 s | 3.12 s | ended at a limit |
| a large image beside 50 sparse memories | 0.66 s | 0.40 s | ended at a limit |
| 10,000 externrefs alive across 20,000 calls | 0.21 s | 0.28 s | compiled, 833 KiB of code |
| 999 externrefs under a number across 60,000 calls | 4.06 s | 4.40 s | compiled, 16580 KiB of code |
| 1,000 externrefs never written across 12,500 calls | 0.12 s | 0.17 s | compiled, 513 KiB of code |
| 1,000 externrefs alive at 40,000 of elem.drop | 0.33 s | 0.46 s | compiled, 449 KiB of code |
| 1,000 externrefs alive at 27,000 of ref.func | 0.24 s | 0.31 s | compiled, 321 KiB of code |
| 2,000 catches of 1,000 externrefs in one try_table | 1.62 s | 1.42 s | ended at a limit |
| 2,000 try_tables that catch 1,000 externrefs | 1.65 s | 1.40 s | ended at a limit |
| 2,000 catches of 1,000 v128 in one try_table | 1.96 s | 1.86 s | ended at a limit |
| 1,000 throws of 1,000 externrefs | 2.17 s | 1.90 s | ended at a limit |
