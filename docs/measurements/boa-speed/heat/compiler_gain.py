#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What a compiler could take off the wait at several sites, in seconds, from visits of until_usable.py.

Usage: compiler_gain.py SYMBOLS VISITS_DIR ENGINE POSITIONS

Gives the page's thread until the page could be used to ../../../design/boa-machine-code/again/parts.py, which sorts
the samples by the groups of the note, and adds its shares up in seconds, means of the visits. A group that a
compiler takes over needs 1 / 3.7 of its time, the speed of the note's experiment.
"""

import collections
import gzip
import json
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PARTS = HERE.parents[2] / "design/boa-machine-code/again/parts.py"
FASTER = 1 - 1 / 3.7


def groups(symbols: str, visit: Path, scratch: str) -> collections.Counter:
    with gzip.open(visit, "rt") as handle:
        data = json.load(handle)
    before = [s for s in data["samples"] if 0 <= s[0] <= data["times"]["usable"]]
    tid = collections.Counter(s[1] for s in before).most_common(1)[0][0]
    data.update(samples=[s for s in before if s[1] == tid], steps=[])
    shown = Path(scratch, "visit.json.gz")
    with gzip.open(shown, "wt", compresslevel=1) as handle:
        json.dump(data, handle)
    lines = subprocess.run(
        [sys.executable, str(PARTS), str(HERE.parent / "pages"), symbols, str(shown)],
        capture_output=True, text=True, check=True,
    ).stdout.splitlines()  # fmt: skip
    seconds = float(lines[1].split()[-1])
    found = collections.Counter()
    for line in lines[2:]:
        if line.startswith("loop, handlers"):
            break
        name, value = line.rsplit(None, 1)
        found[name.strip()] = float(value) / 100 * seconds
    return found


def main() -> None:
    symbols, folder, engine, wanted = sys.argv[1:]
    sums: collections.Counter = collections.Counter()
    print("position  thread  1-3  1-4  1-6  simple compiler saves  with caches  limit")
    whole: collections.Counter = collections.Counter()
    with tempfile.TemporaryDirectory() as scratch:
        for position in wanted.split(","):
            visits = [groups(symbols, p, scratch) for p in sorted(Path(folder).glob(f"{int(position):03}-{engine}-*"))]
            mean = {name: statistics.mean(v[name] for v in visits) for v_ in visits for name in v_}
            sums.update(mean)
            row = {"all": sum(mean.values())}
            for key in ("123", "1234", "123456"):
                row[key] = sum(v for name, v in mean.items() if name[0] in key and name[1] == " ")
            whole.update(row)
            print(position, *(f"{v:.2f}" for v in row.values()), *(f"{row[k] * FASTER:.2f}" for k in list(row)[1:]))
    print("all", *(f"{v:.1f}" for v in whole.values()), *(f"{whole[k] * FASTER:.1f}" for k in list(whole)[1:]))
    for name, value in sums.most_common():
        print(f"{value:7.2f} s  {name}")


if __name__ == "__main__":
    main()
