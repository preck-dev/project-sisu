#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""How much of what sites run is in functions whose text is the same on several of them (issue #2110).

Usage: shared.py REPO RECORDING OUT

Runs functions.js on every heavy site of the recording. Code made when the browser is built could only be used for
functions whose text is known then; the most generous case is that every function on two or more sites is known.
"""

import collections
import concurrent.futures
import csv
import json
import os
import statistics
import subprocess
import sys

repo, recording, out = sys.argv[1:]
here = os.path.dirname(os.path.abspath(__file__))
os.makedirs(out, exist_ok=True)
sites = {}
with open(f"{recording}/record-001-200.jsonl", encoding="utf-8") as handle:
    for line in handle:
        row = json.loads(line)
        sites[row["position"]] = row["site"]
steps = collections.defaultdict(list)
with open(f"{repo}/docs/measurements/boa-speed/frozen.tsv", encoding="utf-8") as handle:
    for row in csv.DictReader(handle, delimiter="\t"):
        # The scripts of position 090 go on without end over the stand-in for the page.
        if row["counted"] == "1" and row["step"].endswith(".js") and row["position"] != "090":
            steps[row["position"]].append(row["step"])


def one(position: str) -> tuple[str, dict | None]:
    target = f"{out}/{position}.json"
    if not os.path.exists(target):
        command = ["nice", "node", "--max-old-space-size=3000", f"{here}/functions.js",
                   f"{repo}/docs/measurements/boa-vs-spidermonkey/shim.js", f"{recording}/scripts/{position}",
                   sites[position], target, *steps[position]]  # fmt: skip
        try:
            subprocess.run(command, timeout=240, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except subprocess.TimeoutExpired:
            pass
    if not os.path.exists(target):
        return position, None
    with open(target, encoding="utf-8") as handle:
        return position, json.load(handle)


with concurrent.futures.ThreadPoolExecutor(2) as pool:
    results = dict(pool.map(one, sorted(steps)))
SECOND = ("co", "com", "org", "gov", "ac", "ne", "or")


def owner(position: str) -> str:
    """`google` for google.com and google.co.jp: one company's pages in several countries count once."""
    parts = sites[position].split(".")[:-1]
    if len(parts) > 1 and parts[-1] in SECOND:
        parts.pop()
    return parts[-1]


good = {p: r for p, r in results.items() if r and r["all"]}
print(len(good), "of", len(results), "sites")
on = collections.defaultdict(set)
for p, r in good.items():
    for key in r["functions"]:
        on[key].add(owner(p))
total = sum(r["all"] for r in good.values())
print("functions that ran, different texts:", len(on))
groups = collections.Counter()
for key, where in on.items():
    if len(where) >= 2:
        having = [p for p, r in good.items() if key in r["functions"]]
        groups[" ".join(having)] += sum(good[p]["functions"][key] for p in having)
having, work = groups.most_common(1)[0]
print(f"most work in functions that the same sites share: {100 * work / total:.1f}%, positions {having}")
for least in (2, 3, 5, 10):
    texts = [k for k, where in on.items() if len(where) >= least]
    # Each site counts what it runs of functions that at least `least` sites have, itself among them.
    shares = [sum(w for k, w in r["functions"].items() if len(on[k]) >= least) / r["all"] for r in good.values()]
    whole = sum(w for r in good.values() for k, w in r["functions"].items() if len(on[k]) >= least)
    print(f"on {least} or more sites: {len(texts)} texts, {sum(int(k.split(':')[1]) for k in texts):,} characters; share of the work: "
          f"sum {100 * whole / total:.1f}%, mean of the sites {100 * statistics.mean(shares):.1f}%, "
          f"middle site {100 * statistics.median(shares):.1f}%, highest {100 * max(shares):.0f}%")  # fmt: skip
