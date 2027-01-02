#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What the ten hottest functions of position 14 could save in Pulley, from the counts of their interpreter's steps.

Usage: group14.py position-14.tsv copies.tsv

A module works on copies and starts again in Boa if something is not as it was taken to be. So it can go on only until
the first step that calls a function of the page, and it pays the way in and the copying each time.
"""

import csv
import statistics
import sys
from collections import defaultdict

GHZ = 4.6  # as in ../groups.py
SECONDS = (11, 12)  # all opcodes at 14, by the prices of ../shapes.py
SHARE = (0.352, 0.386)  # the ten hottest functions, two visits
FASTER = 3.5  # a plain opcode in Pulley, as in ../groups.py
WAY = 750  # cycles into Pulley and back

with open(sys.argv[1], encoding="utf-8") as table:
    visits = list(csv.DictReader(table, delimiter="\t"))
runs_of = defaultdict(list)
with open(sys.argv[2], encoding="utf-8") as table:
    for line in table:
        script, program, _, cycles, *_ = line.split("\t")
        runs_of[script, program].append(int(cycles))
middle = {key: statistics.median(values) for key, values in runs_of.items()}


def copying(script: str, calls: int) -> float:
    """Cycles that a call costs more in the module than in Boa."""
    return (middle[script, "pulley"] - middle[script, "today"]) / calls


nothing = copying("in-none", 20000)
print("cycles for a way in and out, more than the same call in Boa")
for script, calls, what in (
    ("in-none", 20000, "no array"),
    ("in-16", 20000, "16 whole numbers"),
    ("in-1687", 20000, "1,687 whole numbers"),
    ("in-1687-doubles", 20000, "1,687 doubles"),
    ("in-115566", 2000, "115,566 whole numbers"),
):
    print(f"  {what:24} {copying(script, calls):9,.0f}   for the array {copying(script, calls) - nothing:9,.0f}")
code = copying("in-115566", 2000) - nothing

for visit in visits:
    number = {key: int(value) for key, value in visit.items() if key != "visit"}
    steps = number["steps"]
    written = sum(number[k] for k in ("plain", "texts", "objects"))
    print(f"visit {visit['visit']}: {steps:,} steps in {number['runs']:,} runs, {steps / number['runs']:.0f} for each")
    print(
        "  written to registers: "
        + ", ".join(f"{k} {100 * number[k] / written:.0f} %" for k in ("plain", "texts", "objects"))
    )
    if not number["calculate"]:
        continue
    print("  steps: " + ", ".join(f"{k} {100 * number[k] / steps:.0f} %" for k in ("calculate", "read", "call")))
    before = number["before_a_call"]
    print(f"  before the first call of a run: {100 * before / steps:.0f} %, {before / number['runs']:.1f} for each run")
    for seconds, share in zip(SECONDS, SHARE):
        step = seconds * share / steps * 1e9 * GHZ
        saved = before * step * (1 - 1 / FASTER)
        whole = seconds * 1e9 * GHZ
        free = saved - number["runs"] * WAY
        paid = free - number["runs"] * code
        print(
            f"  a step costs {step:,.0f} cycles; saved at most {100 * free / whole:.1f} % of all opcodes, {100 * paid / whole:.1f} % if the code is copied each time"
        )
