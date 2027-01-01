#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""by_kind.py of ../replay over many visits: the mean share of each kind of work and of each function.

Usage: mean_kinds.py boa SMALLEST SYMBOLS PROGRAM ENGINE_SRC VISIT.json...
       mean_kinds.py v8 SMALLEST SYMBOLS MAPS - VISIT.json...

Functions below SMALLEST percent are left out. SITE and ROUND in MAPS stand for the two ends of a visit's name,
SITE-PROGRAM-ROUND.json. For Boa it also prints what runs below the loop, by the handler that the loop called, with
everything that it calls.
"""

import collections
import gzip
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "replay"))
import by_kind  # noqa: E402


def handlers(taken: dict, tid: int, symbols: by_kind.Symbols) -> collections.Counter:
    found: collections.Counter = collections.Counter()
    for _, of, _, _, frames in taken["samples"]:
        if of != tid:
            continue
        names = [symbols.name(a - (1 if i else 0)) if "servoshell" in m else "" for i, (m, a) in enumerate(frames)]
        at = next((i for i, n in enumerate(names) if by_kind.BOA_RUN.search(n)), None)
        if at:
            handler = next((m for n in reversed(names[:at]) if (m := by_kind.BOA_HANDLER.search(n))), None)
            found[(handler[1] or handler[2]) if handler else names[at - 1]] += 1
    return found


engine, smallest, symbols_path, program, source = sys.argv[1], float(sys.argv[2]), *sys.argv[3:6]
files = sys.argv[6:]
symbols = by_kind.Symbols(symbols_path)
if engine == "boa":
    made = by_kind.Loop(symbols, program, source)
    by_kind.Loop = lambda *_: made
kinds, names, below = collections.defaultdict(list), collections.Counter(), collections.Counter()
measures = collections.defaultdict(list)
for file in files:
    note = json.loads(Path(file).read_text())
    taken = json.load(gzip.open(file + ".prof.gz", "rt"))
    site, _, number = Path(file).stem.split("-")
    if engine == "boa":
        tid, of_kind, of_name = by_kind.boa(note, taken, symbols, "", "")
    else:
        tid, of_kind, of_name = by_kind.v8(note, taken, symbols, program.replace("SITE", site).replace("ROUND", number))
    thread = next(t for t in note["threads"] if t["tid"] == tid)
    total = sum(of_kind.values())
    measures["s"].append(thread["ms"] / 1000)
    measures["G instructions"].append(thread["instructions"] / 1e9)
    measures["G cycles"].append(thread["cycles"] / 1e9)
    for kind in by_kind.KINDS:
        kinds[kind].append(100 * of_kind[kind] / total)
    for key, count in of_name.items():
        names[key] += 100 * count / total / len(files)
    if engine == "boa":
        for key, count in handlers(taken, tid, symbols).items():
            below[key] += 100 * count / total / len(files)
mean = {name: sum(values) / len(values) for name, values in measures.items()}
print(f"{engine}, {len(files)} visits: " + ", ".join(f"{value:.1f} {name}" for name, value in mean.items()))
for kind in by_kind.KINDS:
    values = kinds[kind]
    share = sum(values) / len(values)
    print(
        f"{kind:34} {share:5.1f} % ({min(values):.1f} to {max(values):.1f}) {share * mean['G cycles'] / 100:6.2f} G cycles"
    )
    for (of, name), part in names.most_common():
        if of == kind and part >= smallest:
            print(f"      {part:5.2f}  {name[:150]}")
if below:
    print("below the loop, by handler, with all that it calls")
    for name, part in below.most_common():
        if part >= max(smallest, 0.3):
            print(f"      {part:5.2f}  {name[:150]}")
