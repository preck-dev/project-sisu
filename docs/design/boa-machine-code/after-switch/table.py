#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What until_usable.py wrote, as a table: each visit, then the medians.

Usage: table.py OUT [VISITS.tsv]

`script` is the processor time of the busiest script thread until the page can be used.
"""

import collections
import json
import statistics
import sys
from pathlib import Path

ENGINES = ["boa", "sm-nojit", "sm-blinterp", "sm-baseline", "sm-full"]
rows = []
for path in sorted(Path(sys.argv[1]).glob("*/*-?.json")):
    note = json.loads(path.read_text())
    times = note.get("times") or {}
    usable = times.get("usable")
    script = None
    if usable is not None:
        before = [threads for at, threads in note["series"] if at <= usable + note["offset"] + 0.5]
        script = max(before[-1].values(), default=0) if before else 0
    rows.append((note["position"], note["engine"], note["round"], usable, times.get("load"), script, note["load"]))
if len(sys.argv) > 2:
    with open(sys.argv[2], "w", encoding="utf-8") as handle:
        handle.write("position\tengine\tround\tusable\tload\tscript\tload of the machine\n")
        for row in sorted(rows, key=lambda r: (r[0], ENGINES.index(r[1]), r[2])):
            handle.write(
                "\t".join("-" if v is None else f"{v:.1f}" if isinstance(v, float) else str(v) for v in row) + "\n"
            )
found = collections.defaultdict(list)
for position, engine, _, usable, _, script, _ in rows:
    found[position, engine].append((usable, script))
print(
    "position | "
    + " | ".join(ENGINES)
    + "   (usable, s / script thread until then, s; median of the visits that got there)"
)
for position in sorted({p for p, _ in found}):
    cells = []
    for engine in ENGINES:
        there = [v for v in found.get((position, engine), []) if v[0] is not None]
        if not there:
            cells.append("-")
            continue
        cells.append("/".join(f"{statistics.median(v[i] for v in there):.1f}" for i in (0, 1)) + f" ({len(there)})")
    print(position, "|", " | ".join(cells))
