#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Where the distance between Boa and SpiderMonkey with all its compilers comes from, step by step.

Usage: distance.py visits.tsv replays.tsv

Four steps, each the difference of two medians: Boa to SpiderMonkey's interpreter in C++; from there to its generated
interpreter with inline caches; to its simple compiler; to all compilers. For the visits the figures are the time
until the page can be used and the processor time of the busiest script thread until then, for the replays that
thread's time over the whole visit. A step may be negative: medians of three or fewer visits.
"""

import collections
import csv
import statistics
import sys

ENGINES = ["boa", "sm-nojit", "sm-blinterp", "sm-baseline", "sm-full"]
STEPS = ["Boa's own", "generated interpreter", "simple compiler", "the other compilers"]


def table(title: str, found: dict, positions: list[int]) -> None:
    print(f"\n{title}\nposition  " + "".join(f"{e:>13}" for e in ENGINES) + "   | " + "  ".join(STEPS))
    sums = [0.0] * 5
    for position in positions:
        middle = [statistics.median(found[position, e]) for e in ENGINES]
        steps = [a - b for a, b in zip(middle, middle[1:])]
        sums = [s + m for s, m in zip(sums, middle)]
        print(
            f"{position:<10}" + "".join(f"{m:13.1f}" for m in middle) + "   | " + "  ".join(f"{s:5.1f}" for s in steps)
        )
    whole = sums[0] - sums[-1]
    print("sum       " + "".join(f"{s:13.1f}" for s in sums) + "   | "
          + "  ".join(f"{a - b:5.1f} ({100 * (a - b) / whole:.0f} %)" for a, b in zip(sums, sums[1:])))  # fmt: skip


visits, script, replays = (collections.defaultdict(list) for _ in range(3))
with open(sys.argv[1], encoding="utf-8") as handle:
    for row in csv.DictReader(handle, delimiter="\t"):
        if row["usable"] != "-":
            visits[int(row["position"]), row["engine"]].append(float(row["usable"]))
            script[int(row["position"]), row["engine"]].append(float(row["script"]))
with open(sys.argv[2], encoding="utf-8") as handle:
    for row in csv.DictReader(handle, delimiter="\t"):
        replays[int(row["position"]), row["program"]].append(float(row["seconds"]))
everywhere = sorted({p for p, _ in visits})
table("Seconds until the page can be used", visits, everywhere)
# At 26 SpiderMonkey with its compilers counts as usable on a page that still loads (boa-sites.md, section 7).
table("The same without 26", visits, [p for p in everywhere if p != 26])
table("Script thread until then, seconds, without 26", script, [p for p in everywhere if p != 26])
whole = sorted({p for p, _ in replays if all((p, e) in replays for e in ENGINES)})
table("Replays: the script thread over the whole visit, seconds", replays, whole)
