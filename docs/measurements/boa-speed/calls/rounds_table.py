#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""rounds_table.py replays.tsv|LOG BEFORE AFTER [OUT.tsv]: the busiest script thread of each replay, from the table here or
from a log with one line for each visit, which OUT.tsv turns into such a table.

Prints the mean of both programs at each position and the mean of the paired change with its 95 % range (Student's t).
Only the last try of a visit counts.
"""

import re
import statistics
import sys

T95 = {2: 12.706, 3: 4.303, 4: 3.182, 5: 2.776, 6: 2.571, 7: 2.447, 8: 2.365, 9: 2.306, 10: 2.262}
LINE = re.compile(
    r"\S+ (\d+)-(\w+)-(\d+) try (\d) began ([\d.]+) ended ([\d.]+) served (\d+) missing (\d+) .*?Script\S*\s+([\d.]+) s\s+"
    r"([\d.]+) G instructions\s+([\d.]+) G cycles\s+([\d.]+) G indirect\s+([\d.]+) G missed"
)
COLUMNS = "position program round try load_began load_ended served missing seconds g_instructions g_cycles g_indirect g_missed"

log, before, after = sys.argv[1:4]
rows = {}
for line in open(log, encoding="utf-8"):
    fields = line.rstrip("\n").split("\t")
    if len(fields) == len(COLUMNS.split()) and fields[0].isdigit():
        rows[int(fields[0]), fields[1], int(fields[2])] = fields[3:]
    elif found := LINE.match(line):
        site, name, number, *rest = found.groups()
        rows[int(site), name, int(number)] = rest
if len(sys.argv) > 4:
    with open(sys.argv[4], "w", encoding="utf-8") as out:
        print(*COLUMNS.split(), sep="\t", file=out)
        for (site, name, number), rest in sorted(rows.items()):
            print(site, name, number, *rest, sep="\t", file=out)
for site in sorted({key[0] for key in rows}):
    rounds = sorted(n for s, name, n in rows if s == site and name == before and (site, after, n) in rows)
    if len(rounds) < 2:
        continue
    for label, column in (("cycles", 7), ("seconds", 5), ("instructions", 6), ("jumps missed", 9)):
        old, new = ([float(rows[site, name, n][column]) for n in rounds] for name in (before, after))
        change = [b - a for a, b in zip(old, new)]
        mean = statistics.mean(old)
        half = T95[len(change)] * statistics.stdev(change) / len(change) ** 0.5
        print(
            f"{site:4} {label:13} {mean:8.2f} -> {statistics.mean(new):8.2f}  {100 * statistics.mean(change) / mean:+6.1f} % "
            f"+- {100 * half / mean:.1f}  rounds {' '.join(f'{100 * c / a:+.1f}' for a, c in zip(old, change))}"
        )
