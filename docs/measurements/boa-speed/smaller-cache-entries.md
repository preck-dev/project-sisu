<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: smaller entries of the inline caches (2 January 2027)

Issue [#2681](https://github.com/preck-dev/project-sisu/issues/2681). **Not taken.** The change is [fork pull request 248](https://github.com/Preckster/boa/pull/248), closed and not merged; its branch `topic/smaller-cache-entries` stays.

**In short:** it saves 13 to 14 MiB at ten tabs and costs 1.2 % and 2.5 % more instructions at position 89 in two pairs of builds. That memory does not pay for it: speed on script-heavy sites is Boa's bigger gap.

## Bytes

A place in the code that reads or writes a property by name gets a box of entries. The box takes 80 bytes instead of 96 and an entry 64 instead of 72. Counted in the browser, boxes only, with jemalloc:

| | Before | After |
| --- | ---: | ---: |
| Position 78 (353,000 boxes) | 32.3 MiB | 26.9 MiB |
| Ten tabs (838,000 to 855,000 boxes) | 76.7 to 78.3 MiB | 63.9 MiB |

Of the boxes at ten tabs 97 % hold one entry. Of the entries 73 % are for an own property, 11 % for one of the prototype and 16 % for a write that adds.

## Position 89

Two pairs of builds with a recorded profile (the second with code moved that changes nothing), counted over the whole visit, five rounds in turns at load 3 to 6. The runs were made with `cycles89.py`, from which [`whole_visits.py`](replay/whole_visits.py) was made, and with the preferences `dom_intersection_observer_enabled`, `dom_web_animations_enabled` and `dom_fontface_enabled`. Every run is in [`smaller-cache-entries.tsv`](smaller-cache-entries.tsv). New against base:

| Pair | Cycles, per round | Median | Instructions, median |
| --- | --- | ---: | ---: |
| `plain` | -4.2 +1.3 -2.4 -2.3 -8.6 % | -2.4 % | +2.5 % |
| `layout` | +6.2 +3.3 +1.5 -0.5 +1.5 % | +1.5 % | +1.2 % |

Cycles do not rise in both pairs, and a cost of 1 to 2 % cannot be ruled out. Instructions are up in every round.

**The extra instructions most likely come from code generation, not from more work.** The calls of the uncached read and of setting an entry, and the collections, are as many in all four builds, and small loops show no rise. This is an inference, not a proof.

**Not counted:** cycles at positions 57 and 100. Their instructions show no rise.

## Count the whole visit

The page at position 89 keeps its script thread busy for 45 to 50 s. A script that stops the count 10 s after the load counts only a part: about a third of the cycles on a quiet machine, a tenth to a quarter of the instructions on a busy one. Whatever the program does in the rest is not seen, so such a count says nothing about the visit. `counted_visit.py` ends a visit when the browser is idle; `whole_visits.py` runs it for pairs of programs in turns:

```sh
cd docs/measurements/boa-speed/replay
ARGUMENTS="--pref=dom_intersection_observer_enabled --pref=dom_web_animations_enabled --pref=dom_fontface_enabled" \
    python3 whole_visits.py RECORDING runs.jsonl base=.../base/servoshell new=.../new/servoshell
```
