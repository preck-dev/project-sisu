<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: reads and writes by a computed key, and a short way for appends

- **Issue:** [#2331](https://github.com/preck-dev/project-sisu/issues/2331).
- **State, 30 December 2026:** built, measured, and in the browser with the Boa pin `ef9bd58b` ([our fork, pull request 211](https://github.com/Preckster/boa/pull/211)).

**In short.**

- **Most computed accesses have a short way already.** Counted by their cycles, computed accesses are about 5 % of the script's cycles at position 14, 6 % at 26 and at most 3 % at 100, 28 and 57.
- **The dearest kind without one** was `array[i] = v` right after the last element: 5.1 million times at 26.
- **With a short way for it** there are 4.0 % fewer instructions at position 26. The other four positions do not change beyond the spread of the runs.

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

A write right after the last dense element adds the element without the full write. It is asked for from the registers, before the key is converted, so only for a key that is stored as a whole number. It does so only for an extensible array with the shape of the realm's new arrays, when nothing on the way up its prototypes has the index or answers a write in its own way. Getters and setters, proxies, holes, a changed prototype and a list that shrinks while it is read give the same results as before; the fork's tests hold this.

Writes that the short way does not answer cost a little more than before: 58 instructions each (about 3 %) for an array of a subclass, with another prototype or with a named property, and 178 (about 6 %) with a setter on the prototype (callgrind, instructions per turn of a loop). Writes to an element that the array already has cost the same.

At position 26 the count above had 5.06 million such appends. They took 1.9 of the script's 127 billion `rdtsc` cycles (1.5 %). The table above does not show this kind on its own: it is a part of "whole number, array".

A first version asked later, after the key was converted. It gained 2.1 % at position 26.

## Replays

servoshell, release, Linux, the busiest script thread, before and after in turns. "Before" is the fork at `52c01cd1`, "after" the same with this change. Medians; every run is in [`appends.tsv`](../../measurements/boa-speed/appends.tsv).

| Position | runs each | billion instructions before / after | script time, s |
| --- | ---: | ---: | ---: |
| 26 | 6 | 103.8 / 99.7 (-4.0 %) | 9.00 / 8.50 |
| 14, runs near 190 | 3 and 2 | 190.8 / 189.4 (-0.7 %) | 18.54 / 18.56 |
| 14, runs near 231 | 1 and 2 | 230.8 / 230.6 (-0.1 %) | 22.20 / 21.99 |
| 28 | 2 | 122.0 / 121.6 (-0.4 %) | 14.11 / 14.24 |
| 57, runs near 9.6 | 8 and 7 | 9.6 / 9.6 | 1.525 / 1.55 |
| 57, runs near 10.7 | 4 and 5 | 10.7 / 10.7 | 1.655 / 1.72 |
| 100 | 2 | 89.2 / 89.7 (+0.5 %) | 16.66 / 15.82 |

- At 26 no run after the change has as many instructions as any run before it.
- A visit of 14 or 57 does one of two amounts of work, with and without the change, so the two are compared apart.
- Times are within the spread of the runs. At 57 the medians are 2 to 4 % higher after the change in both kinds of run (near 9.6: 1.40 to 1.59 s before, 1.42 to 1.75 s after; near 10.7: 1.55 to 1.71 s before, 1.60 to 1.73 s after). A loss of a few per cent in time there is not ruled out.
- The computer was busy with other work (load 3 to 9).

Test262 with `-O`, both sides built without the `trace` feature: 45,173 passed, 6,928 failed, 1,477 ignored and no panic on both sides, at the fork's `7d0bee8d` without this change and at `ef9bd58b` with it.

## Not measured

Windows, beyond the checks of the pull request that moved the pin. Replays with the pin `ef9bd58b` itself, which also holds fork pull requests 207 and 210: the figures above are from `52c01cd1` with and without this change.
