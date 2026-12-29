#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Calls by the form of the function's text. Usage: small_functions.py BOA.log [EXAMPLES]

BOA.log is the output of the counting browser (README.md). The examples are other people's script: keep them private.
"""

import collections
import re
import sys

lines, best, taking, rows = open(sys.argv[1], errors="replace"), 0, False, []
for line in lines:
    if line.startswith("CALLED"):
        total = int(line.split("all=")[1].split()[0])
        taking = total >= best
        if taking:
            best, rows = total, []
    elif line.startswith("CALL ") and taking:
        words = line.rstrip("\n").split(" ", 3)
        parts = words[3].split("|")
        at = next((i for i, p in enumerate(parts) if i >= 2 and p.isdigit()), None)
        if at:
            rows.append((int(words[2]), int(parts[at]), "|".join(parts[at + 1 :])))
N = r"[\w$]+"
HEAD = rf"^(?:function ?(?:{N})?)?\((?:{N}(?:,{N})*)?\)(?:=>)?\{{"
OP = r"(?:[-+*/%&|^]|<<|>>>?|[<>]=?|[!=]==?| in | instanceof )"
forms = [
    ("one operator on its two values", rf"{HEAD}return {N} ?{OP} ?{N};?\}}$"),
    ("passes its values on", rf"{HEAD}return {N}\((?:{N}(?:,{N})*)?\);?\}}$"),
    ("gives an outer value or nothing", rf"{HEAD}(?:return {N};?)?\}}$"),
    (
        "a switch over its first value, an operator in each case",
        r"^function\((\w+),(\w+),(\w+)\)\{switch\(\1\)\{case \d+:return ",
    ),
]
sums, texts = collections.Counter(), collections.defaultdict(collections.Counter)
for n, size, text in rows:
    # The table holds 60 letters: a longer text is only known by its start.
    form = next((name for name, p in forms if re.search(p, text)), "others under 60 letters" if size < 60 else "others")
    sums[form] += n
    texts[form][text[:58]] += n
for form, n in sums.most_common():
    print(f"{n / 1e6:8.2f} M {100 * n / best:5.1f} %  {form}")
    if form.startswith("others"):
        for text, m in texts[form].most_common(int(sys.argv[2]) if len(sys.argv) > 2 else 8):
            print(f"            {m / 1e6:6.2f}  {text}")
