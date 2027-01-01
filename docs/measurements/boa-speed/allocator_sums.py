# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""glibc's allocator beside jemalloc, paired by round, from allocator-download.tsv (issue #2561).

For each engine, position and figure: the mean of jemalloc, and how much higher glibc is in the mean of the
differences within a round, with the 95 % range for ten rounds."""

import csv
import math
from pathlib import Path

# Student's t for 9 degrees of freedom, 95 %.
T = 2.262


def main() -> None:
    values: dict = {}
    with open(Path(__file__).parent / "allocator-download.tsv", encoding="utf-8") as file:
        for row in csv.DictReader(file, delimiter="\t"):
            for figure in ("cycles", "ms", "instructions"):
                key = (row["engine"], row["site"], row["threads"], figure)
                values.setdefault(key, {}).setdefault(row["allocator"], {})[int(row["round"])] = float(row[figure])
    for key, by_allocator in values.items():
        base, other = by_allocator["jemalloc"], by_allocator["glibc"]
        rounds = sorted(base)
        assert len(rounds) == 10 and sorted(other) == rounds, key
        scale = sum(base.values()) / len(rounds)
        diffs = [100 * (other[r] - base[r]) / scale for r in rounds]
        mean = sum(diffs) / len(diffs)
        half = T * math.sqrt(sum((d - mean) ** 2 for d in diffs) / (len(diffs) - 1) / len(diffs))
        higher = sum(d > 0 for d in diffs)
        print(*key, f"jemalloc {scale:.4g}, glibc {mean:+.1f} % ± {half:.1f}, higher in {higher} of {len(diffs)}")


if __name__ == "__main__":
    main()
