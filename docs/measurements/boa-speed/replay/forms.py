#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""In how many calls a function makes an array that it only takes apart by constants.

Usage: forms.py SOURCES.json

SOURCES.json is what v8_calls.py writes to the file that SOURCES names. By regular expressions, so about right.
The examples in the output are other people's script: keep them private.
"""

import collections
import json
import re
import sys

rows = json.load(open(sys.argv[1]))
total = sum(n for n, _ in rows)
sums = collections.Counter()
examples = collections.defaultdict(list)
CONST = re.compile(r"^[\d^|&()+~*<> -]+$|^[\w$]+(\^[\d()^|&+~*<> -]+)+$|^[\d^()|&+~*<> -]+\^[\w$]+\)*$")


def index_after(text: str, at: int) -> tuple[str, int]:
    depth, i = 0, at
    while i < len(text):
        c = text[i]
        if c in "[(":
            depth += 1
        elif c in ")]":
            depth -= 1
            if depth == 0:
                return text[at + 1 : i], i + 1
        i += 1
    return "", i


ticks = keyed = 0
for n, text in rows:
    # Without the functions inside, roughly: only the text of small ones is looked at for arrays.
    ticks += n * len(re.findall(r"`[^`$]*`", text)) if text.count("function") <= 1 else 0
    keyed += n * len(re.findall(r"\[`[^`$]*`\]", text)) if text.count("function") <= 1 else 0
    for name in set(re.findall(r"(?<![\w$.])([A-Za-z_$][\w$]*)=\[(?=[^\]])", text)):
        uses = [m.start() for m in re.finditer(rf"(?<![\w$.]){re.escape(name)}(?![\w$])", text)]
        made = local = constant = other = 0
        for at in uses:
            rest = text[at + len(name) :]
            if rest.startswith("=[") and not rest.startswith("=[]"):
                made += 1
            elif re.search(r"(var |let |const |,)$", text[:at]) and re.match(r"[;,]", rest):
                local += 1
            elif rest.startswith("["):
                inside, end = index_after(rest, 0)
                if CONST.match(inside) and not re.match(r"=(?!=)|[-+*/|&^]=|\+\+|--|\(", rest[end:]):
                    constant += 1
                else:
                    other += 1
            else:
                other += 1
        kind = "taken apart by constants only" if made == 1 and not other and constant else "used in another way"
        sums[kind] += n
        examples[kind].append((n, name, text[:150], made, local, constant, other))
print(
    f"{total / 1e6:.2f} M calls in {len(rows)} functions; `texts` without a value inside, upper bound: {ticks / 1e6:.1f} M, as a key {keyed / 1e6:.1f} M"
)
for kind, n in sums.most_common():
    print(f"{n / 1e6:8.2f} M arrays {kind}")
    for e in sorted(examples[kind], reverse=True)[:6]:
        print("      ", e)
