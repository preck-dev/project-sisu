#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The functions that ran the most opcodes in a counting replay, each with its most frequent opcodes.

Usage: hot_functions.py COUNTS.tsv N

COUNTS.tsv is what a browser with ../heat/count_by_function.py wrote for one thread. It holds no text and no name.
"""

import collections
import sys

rows, names = [], {}
with open(sys.argv[1], encoding="utf-8") as table:
    for word in table.readline().rstrip("\n").split("\t")[1:]:
        number, name, *_ = word.split(":")
        names[int(number)] = name
    for line in table:
        calls, backs, size, *steps = line.rstrip("\n").split("\t")
        ran = collections.Counter()
        for step in steps:
            for word in step.split(","):
                if ":" in word:
                    number, count = word.split(":")
                    ran[int(number)] += int(count)
        rows.append((sum(ran.values()), int(calls), int(backs), int(size), ran))
rows.sort(key=lambda row: -row[0])
total = sum(row[0] for row in rows)
print(f"{total / 1e6:.1f} M opcodes, {len(rows)} functions")
for count, calls, backs, size, ran in rows[: int(sys.argv[2])]:
    often = ", ".join(f"{names[i]} {100 * n / count:.1f}" for i, n in ran.most_common(18))
    print(f"{100 * count / total:5.1f} %  calls {calls}  jumps back {backs}  bytes {size}: {often}")
