#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Seconds by cause, summed over the 12 sites, for four engines, with the standard error of each sum.

Usage: engine_sums.py CAUSES_TSV...   (what ../pages/causes.py --tsv wrote)

The error is that of independent means: the root of the sum of variance / visits over the sites.
"""

import collections
import csv
import math
import statistics as st
import sys

B = ["regular expressions", "text functions", "JSON", "sorting", "other built-ins"]
W = ["waiting, another thread busy", "waiting, nothing busy", "ready, no processor"]
P = {
    "usable": ["usable"],
    "reading": ["reading scripts"],
    "running": ["running scripts"],
    "built-ins": B,
    "run+built": ["running scripts"] + B,
    "collections": ["collections"],
    "code made": ["machine code made"],
    "script all": ["reading scripts", "running scripts", "collections", "machine code made"] + B,
    "DOM": ["DOM and bindings"],
    "style": ["style and layout"],
    "wait": W,
}
R = collections.defaultdict(list)
for f in sys.argv[1:]:
    with open(f, encoding="utf-8") as handle:
        for r in csv.DictReader(handle, delimiter="\t"):
            if r["usable"] != "-":
                R[int(r["position"]), r["engine"]].append(r)
S = [14, 28, 95, 100, 63, 22, 80, 77, 99, 84, 94, 56]
E = ["old", "boa", "nojit", "sm"]


def v(s: int, e: str, c: list[str]) -> list[float]:
    return [sum(float(r[k]) for k in c) for r in R[s, e]]


for name, sites in (("12", S), ("without 14", S[1:])):
    print("==", name)
    for p, c in P.items():
        o = []
        for e in E:
            m = sum(st.mean(v(s, e, c)) for s in sites)
            se = math.sqrt(sum(st.variance(v(s, e, c)) / len(v(s, e, c)) for s in sites))
            o.append(f"{e} {m:6.1f} ± {se:4.1f}")
        print(f"{p:12}", "  ".join(o))
    for a in ("old", "boa"):
        for p in ("running", "run+built", "script all", "usable"):
            c = P[p]
            d = sum(st.mean(v(s, a, c)) - st.mean(v(s, "nojit", c)) for s in sites)
            se = math.sqrt(sum(st.variance(v(s, e, c)) / len(v(s, e, c)) for s in sites for e in (a, "nojit")))
            print(f"{a} - nojit, {p}: {d:+.1f} ± {se:.1f}")
for p in ("running", "script all", "usable"):
    print("--", p)
    for s in S:
        print(s, "  ".join(e + " " + "/".join(f"{x:.1f}" for x in v(s, e, P[p])) for e in E))
