#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""How many times as fast as Boa each program is, from the files of ../../calls/counts.py. Medians of cycles, less `start`.

Usage: table.py BASE FILE.tsv...

BASE is the name of the program without the translator. Each file is one build of the programs.
"""

import statistics
import sys
from collections import defaultdict
from pathlib import Path

base = sys.argv[1]
for file in sys.argv[2:]:
    runs: dict[tuple[str, str], list[int]] = defaultdict(list)
    for line in Path(file).read_text(encoding="utf-8").splitlines():
        script, program, _, cycles, *_ = line.split("\t")
        runs[script, program].append(int(cycles))
    middle = {key: statistics.median(values) for key, values in runs.items()}
    programs = list(dict.fromkeys(program for _, program in runs))
    print(Path(file).name)
    for script in dict.fromkeys(script for script, _ in runs):
        if script in ("start", "empty"):
            continue
        cost = {name: middle[script, name] - middle["start", name] for name in programs}
        times = "  ".join(f"{name} {cost[name] / 1e6:,.0f} M ({cost[base] / cost[name]:.2f})" for name in programs)
        print(f"  {script:16} {times}")
