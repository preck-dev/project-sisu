#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""How much of the scripts' text each engine reads in full while the script is loaded, and how much it only checks.

Usage: amount.py COUNTS.tsv LOG...

LOG is what V8 writes for one site with --log-function-events: every script with its length, and every function that was
only checked ("preparse") with its place. COUNTS.tsv has the lines of a build of Boa with counters, `<position> COUNT
<name> <while the script is loaded> <at first calls>`.
"""

import collections
import os
import sys


def covered(ranges: list[tuple[int, int]]) -> int:
    """The characters that lie in at least one of the ranges."""
    total, end = 0, -1
    for low, high in sorted(ranges):
        if high > end:
            total += high - max(low, end)
            end = high
    return total


def main() -> None:
    text = full = 0
    for path in sys.argv[2:]:
        checked: dict[str, list[tuple[int, int]]] = collections.defaultdict(list)
        length: dict[str, int] = {}
        with open(path, encoding="utf-8", errors="replace") as handle:
            for line in handle:
                part = line.rstrip("\n").split(",")
                if part[0] != "function" or len(part) < 5 or not part[3].isdigit() or not part[4].isdigit():
                    continue
                if part[1].startswith("preparse"):
                    checked[part[2]].append((int(part[3]), int(part[4])))
                elif part[1] in ("parse-script", "parse-eval"):
                    length[part[2]] = int(part[4])
        assert length, os.path.basename(path)
        text += sum(length.values())
        full += sum(size - covered(checked[script]) for script, size in length.items())
    print(f"V8: {text:,} characters of scripts, {full:,} read in full while loading")
    counts: dict[str, list[int]] = collections.defaultdict(lambda: [0, 0])
    with open(sys.argv[1], encoding="utf-8") as handle:
        for line in handle:
            part = line.rstrip("\n").split("\t")
            if part[1] == "COUNT":
                counts[part[2]][0] += int(part[3])
                counts[part[2]][1] += int(part[4])
    print("Boa: | count | while loading | at first calls |")
    for name in ("text_units", "token_units", "skipped_units", "tokens", "names", "names_1_2", "compiled", "copied"):
        print(f"| {name} | {counts[name][0]:,} | {counts[name][1]:,} |")


if __name__ == "__main__":
    main()
