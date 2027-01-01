#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The cost of a block of the hash and of a short text in each form, from the tables of ../calls/counts.py.

Usage: block_table.py LOOPS.tsv...

Each table is one link of the program. `start` is taken off, the same script with one short text: with it go the start of
the program, the reading of the script, and compiling the module. Medians; more than one table gives each of them.
"""

import collections
import statistics
import sys

BLOCKS, TEXTS = 13 * 610, 5000
tables = []
for path in sys.argv[1:]:
    runs = collections.defaultdict(list)
    with open(path, encoding="utf-8") as lines:
        for line in lines:
            script, form, _, cycles, instructions, *_ = line.split("\t")
            runs[script, form].append((int(cycles), int(instructions)))
    tables.append({key: [statistics.median(column) for column in zip(*rows)] for key, rows in runs.items()})
print("form", "cycles for a block", "times", "instructions for a block", "cycles for a short text", "times", sep="\t")
forms = list(dict.fromkeys(form for _, form in tables[0]))
for form in forms:
    cells = []
    for script, count, columns in (("long", BLOCKS, (0, 1)), ("short", TEXTS, (0,))):
        for column in columns:
            here = [(t[script, form][column] - t["start", form][column]) / count for t in tables if (script, form) in t]
            first = [
                (t[script, forms[0]][column] - t["start", forms[0]][column]) / count
                for t in tables
                if (script, form) in t
            ]
            cells.append(" ".join(f"{value:,.0f}" for value in here))
            if column == 0:
                cells.append(" ".join(f"{b / a:.2f}" for a, b in zip(here, first)))
    print(form, *cells, sep="\t")
