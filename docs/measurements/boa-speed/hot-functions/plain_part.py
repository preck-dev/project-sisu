#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The part of the opcodes' time in plain opcodes (numbers, tests, jumps, moves) of hot functions, in %.

Usage: plain_part.py NAME=COUNTS_FOLDER...

Long functions without calls, long functions with calls, all hot functions; then the calls for each 100 opcodes of the
long functions with calls. Words as in shapes.py.
"""

import sys

ARGUMENTS, sys.argv = (
    sys.argv[1:],
    sys.argv[:1],
)  # shapes.py is a program too: without arguments it prints its head only
import shapes as s  # noqa: E402

print(
    "site",
    "plain in long, no calls",
    "plain in long, calls",
    "plain in all hot",
    "calls per long function's 100 opcodes",
    sep="\t",
)
for word in ARGUMENTS:
    name, folder = word.split("=", 1)
    whole = a = b = c = calls = ops = 0
    for heat, long, ran in s.read(folder):
        cost = sum(n * s.PRICE.get(o, s.OTHER) for o, n in ran.items())
        plain = sum(ran[o] * s.PRICE[o] for o in s.NUMBERS)
        whole += cost
        if heat <= 100:
            continue
        c += plain
        kind = s.shape(ran)
        if long and kind in ("numbers", "by name"):
            a += plain
        elif long and kind == "calls":
            b += plain
            calls += ran["Call"]
            ops += sum(ran.values())
    print(name, *(f"{100 * x / whole:.1f}" for x in (a, b, c)), f"{100 * calls / max(1, ops):.1f}", sep="\t")
