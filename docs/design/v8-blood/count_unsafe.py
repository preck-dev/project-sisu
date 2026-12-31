#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Counts the functions of v8-blood that ask for std.Unsafe, by folder: by their own `needs`, or by `Rt`, the bundle of
std.Unsafe and the memory calls. Tests are left out."""

import collections
import os
import re

START = re.compile(r"^\s*(?:pub |priv )?fn [\w.]+")
files, functions, unsafe = collections.Counter(), collections.Counter(), collections.Counter()
for folder, _, names in os.walk("src"):
    for name in names:
        if not name.endswith(".blood") or re.search(r"_tests?\.blood$", name):
            continue
        area = folder.split("/")[1] if "/" in folder else "."
        files[area] += 1
        with open(os.path.join(folder, name), encoding="utf-8") as handle:
            lines = handle.read().split("\n")
        for number, line in enumerate(lines):
            if START.match(line):
                head = line
                while (
                    "{" not in re.sub(r"(needs|fails) \{[^}]*\}", "", head)
                    and number + 1 < len(lines)
                    and len(head) < 2000
                ):
                    number += 1
                    head += " " + lines[number]
                functions[area] += 1
                needs = re.search(r"needs \{([^}]*)\}", head)
                unsafe[area] += bool(needs and re.search(r"\bRt\b|Unsafe", needs[1]))
print("functions", sum(functions.values()), "that may use raw memory", sum(unsafe.values()))
for area, count in functions.most_common():
    print(area, files[area], count, unsafe[area])
