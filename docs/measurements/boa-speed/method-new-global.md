<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Three short ways, measured and not taken (#2779)

Three changes to the Boa fork were built, tested and measured. Each saves instructions in a small loop. None showed a
gain on recorded sites that holds, so **none is in the fork's `preck-0.22` or in the browser**.

| change | what it does | fork branch |
| --- | --- | --- |
| `string` | A method read on a string (`"..".charCodeAt`) is answered within the loop of the machine | `topic/string-method` |
| `prototype` | `new` finds `prototype` through a cache, not by name, and copies no lists for a class without private methods and fields | `topic/cached-prototype` |
| `global` | A read of a global name that the inline cache answers is done within the loop of the machine | `topic/cached-global` |

All start at the fork's commit `59601a33`. Each passed Clippy and the engine's tests, and Test262 did not change
(45,308 passed before and after), alone and with the three together. The draft pull requests in the fork are 255 to
257. `string` and `global` conflict in `vm/opcode/get/property.rs`; the branch `job/2779-combined` holds the resolution.

## Instructions of small loops

Change against `59601a33`. A dash: no change to speak of.

| loop | `string` | `prototype` | `global` | all three |
| --- | ---: | ---: | ---: | ---: |
| decodes text | -6.3 % | - | -3.0 % | -9.4 % |
| makes objects with `new` | - | -4.7 % | - | -4.6 % |
| walks a string | -18.3 % | - | - | -18.1 % |

## Recorded visits

Seven browsers, each built with its own recorded profile: `base`, the three changes alone, `combined` (all three), and
`base2` and `combined2`, which are `base` and `combined` with one more function that nothing calls, so that the code
lies elsewhere. Replayed visits of positions 57, 89 and 100 of
[the list](../compatibility-target-sites.csv), the seven in turns: four rounds at 57 and 89, three at 100. These are
whole visits at 57 and 89. **At 100 every visit was cut off at 120 s, so that column compares no fixed piece of work and
decides nothing.** The recordings were replayed with [`counted_visit.py`](replay/counted_visit.py), the preferences
`dom_intersection_observer_enabled`, `dom_web_animations_enabled` and `dom_fontface_enabled`, and
`REPLAY_NAME='/(?:rch|rcv)/([^/]+)/'`. The recording of position 57 is one of 27 December 2026, not the newer one of
29 December, and the clock was not set back, so by the [replay's notes](replay/README.md) its human check most likely
stops early. User CPU cycles and instructions of the script threads. The computer was shared and loaded (load 4 to 10),
which is more than a figure for cycles should be taken at.

Change against the base in the same turn, mean of the rounds, with the standard error:

| pair | 57 cycles | 89 cycles | 100 cycles | 57 instr. | 89 instr. | 100 instr. |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `combined` / `base` | -3.4 ± 4.7 % | -5.2 ± 2.9 % | +4.9 ± 2.3 % | +0.7 % | -1.0 % | -0.3 % |
| `combined2` / `base2` | -2.6 ± 4.2 % | -2.5 ± 2.0 % | +5.3 ± 4.2 % | +3.4 % | -1.0 % | -1.8 % |
| `string` / `base` | -0.5 ± 5.3 % | -4.2 ± 4.2 % | +5.7 ± 3.3 % | -0.8 % | +1.5 % | +0.9 % |
| `prototype` / `base` | +1.7 ± 4.5 % | -0.9 ± 1.7 % | +6.1 ± 2.3 % | +0.0 % | -0.1 % | +0.9 % |
| `global` / `base` | -3.7 ± 3.2 % | -9.2 ± 1.0 % | +1.9 ± 4.0 % | -0.4 % | +0.7 % | +0.6 % |

**The two bases differ as much as the changes do.** Cycles of `base2` against `base`, round by round, the same code
built twice:

| position | rounds |
| ---: | --- |
| 57 | +1.5, +12.1, -3.3, +3.2 % |
| 89 | -2.9, -4.8, -6.5, -8.5 % |
| 100 | +8.9, +7.0, +5.0 % |

So these cycles decide nothing:

- `global` at 89 is lower in every round, but so is `base2`. Against `base2`, `global` is still -3.9, -6.0, -3.4 and
  -1.7 % (mean -3.8 %), lower in every round. That still decides nothing: there is one single build of `global`, the two
  bases differ by 2.9 to 8.5 %, and `global` runs more instructions there, not fewer (0.7 % more than `base`).
- The cycles and instructions at 100 say nothing either way. All 21 visits were stopped by the limit of 120 s
  (120.0 to 120.5 s), and they had done different amounts of work by then (248 to 313 requests answered).
- The only fall of instructions that shows in every round and in both pairs is 1.0 % of `combined` at 89. A gain of that
  size is too small to show in cycles, and the rule for a change of speed is a fall in cycles beyond the spread.
- At 89, `string` alone runs 1.5 % more instructions and `global` alone 0.7 % more, in every round. The loops do not
  explain this, and it was not looked into.
- Instructions at 57 scatter by several percent from visit to visit (standard error 2 to 4 %).

## Megamorphic places

The same issue asked how many inline caches of reads and writes by name give up (go megamorphic) on recorded sites,
and how often they are reached afterwards. Counted with a build that is not merged, two visits at each position:

| position | places that cached | megamorphic | share of all looks into the caches |
| ---: | ---: | ---: | ---: |
| 14 | 107,000 | about 445 | 0.3 to 0.4 % |
| 26 | 54,000 | about 300 | 0.4 % |
| 57 | 28,000 | 118 | 0.4 % |
| 78 | 354,000 | about 940 | 1.4 % |

They are not many, so nothing was built to start them again.
