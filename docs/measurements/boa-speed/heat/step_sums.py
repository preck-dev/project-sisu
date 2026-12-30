#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What each step of SpiderMonkey is worth at the 12 sites: its compilers switched on one after the other.

Usage: step_sums.py CAUSES_TSV   (what ../pages/causes.py --tsv wrote for nojit, blinterp, baseline and sm)

Prints the sums over the sites, with and without position 14, each step as a difference with its standard error
(that of independent means), the same for each round alone, and every visit.
"""

import collections
import csv
import math
import statistics as st
import sys

BUILT_INS = ["regular expressions", "text functions", "JSON", "sorting", "other built-ins"]
PARTS = {
    "usable": ["usable"],
    "reading": ["reading scripts"],
    "running": ["running scripts"],
    "built-ins": BUILT_INS,
    "collections": ["collections"],
    "code made": ["machine code made"],
    "script all": ["reading scripts", "running scripts", "collections", "machine code made", *BUILT_INS],
}
SITES = [14, 28, 95, 100, 63, 22, 80, 77, 99, 84, 94, 56]
ENGINES = ["nojit", "blinterp", "baseline", "sm"]
STEPS = [("nojit", "blinterp"), ("blinterp", "baseline"), ("baseline", "sm"), ("blinterp", "sm"), ("nojit", "sm")]

rows = collections.defaultdict(dict)
with open(sys.argv[1], encoding="utf-8") as handle:
    for row in csv.DictReader(handle, delimiter="\t"):
        if row["usable"] != "-":
            rows[int(row["position"]), row["engine"]][int(row["round"])] = row


def values(site: int, engine: str, part: str) -> list[float]:
    return [sum(float(row[c]) for c in PARTS[part]) for _, row in sorted(rows[site, engine].items())]


def total(sites: list[int], engine: str, part: str) -> tuple[float, float]:
    found = [values(s, engine, part) for s in sites]
    return sum(st.mean(v) for v in found), math.sqrt(sum(st.variance(v) / len(v) for v in found))


for name, sites in (("12 sites", SITES), ("without 14", SITES[1:])):
    print("==", name)
    for part in PARTS:
        sums = [total(sites, e, part) for e in ENGINES]
        print(f"{part:12}", "  ".join(f"{e} {m:6.1f} ± {s:4.1f}" for e, (m, s) in zip(ENGINES, sums, strict=True)))
    for part in ("script all", "running", "usable"):
        whole = total(sites, "nojit", part)[0] - total(sites, "sm", part)[0]
        for a, b in STEPS:
            (first, error_a), (second, error_b) = total(sites, a, part), total(sites, b, part)
            gain = first - second
            by_round = [
                sum(values(s, a, part)[r] - values(s, b, part)[r] for s in sites)
                for r in range(min(len(rows[s, e]) for s in sites for e in (a, b)))
            ]
            print(
                f"{part}, {a} to {b}: {gain:5.1f} ± {math.hypot(error_a, error_b):.1f}, {gain / whole:4.0%} of the way;"
                f" by round {' '.join(f'{x:.1f}' for x in by_round)}"
            )
for part in ("script all", "usable"):
    print("-- every visit,", part)
    for s in SITES:
        print(s, "  ".join(f"{e} " + "/".join(f"{x:.1f}" for x in values(s, e, part)) for e in ENGINES))
