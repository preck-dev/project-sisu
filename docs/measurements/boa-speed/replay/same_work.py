#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Whether two engines did the same work: the calls of each function, matched by its length and first letters.

Usage: same_work.py V8_CALLS.json BOA.log [size]

V8_CALLS.json is that of v8_calls.py, BOA.log the output of the counting browser (README.md). With `size` only the
length of the text is compared, for scripts whose text V8 did not give.
"""

import collections
import json
import re
import sys

SIZE_ONLY = len(sys.argv) > 3  # where V8 gave no source text
v8 = max(json.load(open(sys.argv[1])), key=lambda r: r["calls"])
a = collections.Counter()
for n, name, url, size, start in v8["functions"]:
    a[size, re.sub(r"\s", " ", start[:size])[:50] if not SIZE_ONLY else ""] += n
b, all_calls = {}, 0
rows, best = collections.Counter(), 0
for line in open(sys.argv[2], errors="replace"):
    if line.startswith("CALLED"):
        total = int(line.split("all=")[1].split()[0])
        if total >= best:
            best, rows, taking = total, collections.Counter(), True
        else:
            taking = False
    elif line.startswith("CALL ") and taking:
        words = line.rstrip("\n").split(" ", 3)
        parts = words[3].split("|")
        size = next((i for i, p in enumerate(parts) if i >= 2 and p.isdigit()), None)
        if size:
            rows[int(parts[size]), "|".join(parts[size + 1 :])[:50] if not SIZE_ONLY else ""] += int(words[2])
print("V8", sum(a.values()), "Boa's last table", best, "its first 1500", sum(rows.values()))
same = sum(min(rows[k], a[k]) for k in rows)
print("calls in both", same, "functions in both", sum(1 for k in rows if k in a), "of", len(rows))
print("largest differences (V8, Boa, length):")
for k in sorted(set(a) | set(rows), key=lambda k: -abs(a[k] - rows[k]))[:12]:
    print(f"{a[k]:10} {rows[k]:10} {k[0]:7} {k[1][:12]!r}")
