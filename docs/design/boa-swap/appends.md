<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: reads and writes by a computed key, and a short way for appends

- **Issue:** [#2331](https://github.com/preck-dev/project-sisu/issues/2331).
- **State, 29 December 2026:** built and measured; the change is in [our fork, pull request 211](https://github.com/Preckster/boa/pull/211), not in the browser yet. It gains less than the 3 % that the issue asks for.

**In short.**

- **Most computed accesses have a short way already.** Counted by their cycles, computed accesses are about 5 % of the script's cycles at position 14, 6 % at 26 and at most 3 % at 100, 28 and 57.
- **The dearest kind without one** was `array[i] = v` right after the last element: 5.1 million times at 26.
- **With a short way for it** there are 2.1 % fewer instructions at 26 and 0.4 % fewer at 14.

## What the keys are

One visit of each recording, one process, with a build that counts accesses and their cycles (`rdtsc`) and has the short ways of the interpreter's loop switched off. So the rows of whole numbers in arrays include accesses that the loop answers in a normal build. "Name" is a text that is not an index.

| Key and object | 14: accesses (M) / G cycles | 26: accesses (M) / G cycles | 100: accesses (M) / G cycles |
| --- | --- | --- | --- |
| whole number, array | 24.69 / 2.98 | 44.23 / 4.05 | 2.37 / 0.44 |
| whole number, typed array | 12.08 / 2.42 | 1.21 / 0.27 | 0.01 / 0.00 |
| whole number, ordinary object | 0.02 / 0.00 | 0.92 / 0.26 | 0.68 / 0.14 |
| whole number, other object | 0.01 / 0.01 | 0.01 / 0.00 | 0.38 / 0.19 |
| name, as at this place the time before | 17.39 / 1.29 | 2.44 / 1.59 | 0.52 / 0.12 |
| name, another one than the time before | 0.41 / 0.21 | 2.99 / 1.15 | 2.06 / 1.22 |
| name, first time at this place | 0.00 / 0.00 | 0.01 / 0.10 | 0.00 / 0.01 |
| other | 0.01 / 0.02 | 1.00 / 0.41 | 0.20 / 0.07 |

## The change

A write right after the last dense element adds the element without the full write. It does so only for an extensible array with the shape of the realm's new arrays, when nothing on the way up its prototypes has the index or answers a write in its own way. Getters and setters, proxies, holes, a changed prototype and a list that shrinks while it is read give the same results as before; the fork's tests hold this.

## Replays

servoshell, release, Linux, the busiest script thread, before and after in turns. Medians; every run is in [`appends.tsv`](../../measurements/boa-speed/appends.tsv).

| Position | runs each | billion instructions before / after | script time, s |
| --- | ---: | ---: | ---: |
| 26 | 6 | 103.5 / 101.3 (-2.1 %) | 8.9 / 8.7 |
| 14 | 4 | 191.1 / 190.3 (-0.4 %) | 18.2 / 17.8 |

The differences in time are within the spread. One run before at 14 (233.8 billion instructions) is far from the others; the median hardly moves without it.

Test262 with `-O`: no panic on either side; 45,173 passed before and 45,174 after. The one difference is a test of threads (`Atomics/notify/bigint/notify-all-on-loc.js`) that failed before.

## Not measured

Positions 28, 57 and 100 with the change: computed accesses are at most 3 % of the script's cycles there. Windows.
