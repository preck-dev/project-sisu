#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""A profile of counted_visit.py (PROFILE=time) in the form that ../again/parts.py reads, busiest thread only.

Usage: for_parts.py POSITION OUT.json NEW.json.gz
"""

import collections
import gzip
import json
import sys

with gzip.open(sys.argv[2] + ".prof.gz", "rt") as handle:
    taken = json.load(handle)["samples"]
busiest = collections.Counter(s[1] for s in taken).most_common(1)[0][0]
modules: dict = {}
samples = [
    [stamp, tid, int(kernel), [[modules.setdefault(m, len(modules)), a] for m, a in frames]]
    for stamp, tid, _name, kernel, frames in taken
    if tid == busiest
]
with gzip.open(sys.argv[3], "wt", compresslevel=3) as handle:
    json.dump(
        {"position": int(sys.argv[1]), "modules": list(modules), "samples": samples, "hz": 199, "steps": []}, handle
    )
