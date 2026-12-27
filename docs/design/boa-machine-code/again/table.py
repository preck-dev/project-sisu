#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The visits of visits.py and visits_v8.py as one table, and the medians (issue #2110).

Usage: table.py OUT.tsv FOLDER...

Positions 57 and 64 are the human check: the processor time of the first stretch in which a script thread was busy
(pauses of up to 1.5 s belong to it; position 57 often runs the check twice). For the others it is the time of the
script thread that worked most, and that of the workers beside it: at position 89 they look for a number by chance, so
their time differs by tens of seconds between two visits with one engine.

Position 89 shows its check alone ("check"), or the site's page ("site"), nearly always with the same check over it, and
then there is more to run. The picture tells which: that of the check alone is under 100 kB. Chromium, of which there is
no picture, always had the check alone, by the title of the page.
"""

import json
import statistics
import sys
from collections import defaultdict
from pathlib import Path

CHECKS = (57, 64)
# fmt: off
ORDER = [
    "servoshell-all", "sm-nojit", "sm-blinterp", "sm-baseline", "sm-full",
    "v8-jitless", "v8-ignition", "v8-sparkplug", "v8-full",
]
# fmt: on


def is_page(thread: str) -> bool:
    name = thread.split("/", 2)[2]
    return name.startswith("Script") or name == "chromium"


def first_stretch(series: list) -> float:
    """Seconds of the first long stretch of any script thread."""
    runs: dict[str, list] = defaultdict(list)
    for (t0, before), (t1, after) in zip(series, series[1:]):
        for thread, ticks in after.items():
            spent = (ticks - before.get(thread, 0)) / 100
            if not is_page(thread) or spent < 0.3 * (t1 - t0):
                continue
            mine = runs[thread]
            if mine and t0 - mine[-1][1] <= 1.5:
                mine[-1][1] = t1
                mine[-1][2] += spent
            else:
                mine.append([t0, t1, spent])
    every = [run for mine in runs.values() for run in mine]
    # The page around the check is busy for a second at the start, on its own thread; the check is longer than that.
    return min(run for run in every if run[2] >= 0.6 * max(r[2] for r in every))[2]


def threads(series: list) -> tuple[float, float]:
    """Seconds of the busiest script thread, and of all workers."""
    most: dict[str, int] = defaultdict(int)
    for _, snap in series:
        for thread, ticks in snap.items():
            most[thread] = max(most[thread], ticks)
    page = max(ticks for thread, ticks in most.items() if is_page(thread))
    workers = sum(t for thread, t in most.items() if thread.split("/", 2)[2].startswith(("WW:", "DedicatedWorker")))
    return page / 100, workers / 100


rows, cells = [], defaultdict(list)
for folder in sys.argv[2:]:
    for path in sorted(Path(folder).glob("*/*.json")):
        engine, _ = path.stem.rsplit("-", 1)
        position = int(path.parent.name)
        notes = json.loads(path.read_text())
        page, workers = threads(notes["series"])
        if position in CHECKS:
            page = first_stretch(notes["series"])
        ended = "-"
        if position == 89:
            picture = path.with_suffix(".png")
            ended = "site" if picture.exists() and picture.stat().st_size > 100_000 else "check"
        mine = cells[position, ended, engine]
        mine.append(page)
        rows.append((position, ended, engine, len(mine), round(page, 1), round(workers, 1), round(notes["load"][0], 1)))
rows.sort(key=lambda row: (row[0], row[1], ORDER.index(row[2]), row[3]))
with open(sys.argv[1], "w", encoding="utf-8") as handle:
    handle.write("position\tended_at\tengine\tvisit\tpage_cpu_s\tworkers_cpu_s\tload\n")
    handle.writelines("\t".join(map(str, row)) + "\n" for row in rows)
for position, ended in sorted({key[:2] for key in cells}):
    for engine in ORDER:
        if values := cells.get((position, ended, engine)):
            middle = statistics.median(values)
            spread = f"({min(values):.1f} to {max(values):.1f})"
            print(f"{position} {ended:5} {engine:15} {middle:5.1f} {spread} n={len(values)}")
