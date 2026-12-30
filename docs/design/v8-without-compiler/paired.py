#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Compares settings with a base round by round, since the load of a shared machine moves whole rounds.

Usage: paired.py TIMES.tsv[.gz] BASE

A step counts if it ended `ok` with every setting in every round. For each setting: the ratio of its sum over the sites
to that of the base in the same round (all of them, and their median), and the median over the sites of the ratio of the
site's fastest round, which a loaded moment does not touch.
"""

import collections
import csv
import gzip
import statistics
import sys


def main() -> None:
    path, base = sys.argv[1:3]
    opener = gzip.open if path.endswith(".gz") else open
    with opener(path, "rt", encoding="utf-8") as handle:
        rows = [row for row in csv.DictReader(handle, delimiter="\t", quoting=csv.QUOTE_NONE) if row["step"] != "after"]
    configs = list(dict.fromkeys(row["config"] for row in rows))
    rounds = sorted({row["round"] for row in rows}, key=int)
    ended = collections.Counter((row["position"], row["step"]) for row in rows if row["outcome"] == "ok")
    good = {key for key, count in ended.items() if count == len(configs) * len(rounds)}
    sums: dict[tuple[str, str, str], float] = collections.defaultdict(float)
    for row in rows:
        if (row["position"], row["step"]) in good:
            sums[row["config"], row["position"], row["round"]] += float(row["thread_us"]) / 1000
    positions = sorted({position for position, _ in good})
    print("| setting | fastest round of each site, sum in ms | to the base | by round | median | sites, median |")
    least = {(c, p): min(sums[c, p, r] for r in rounds) for c in configs for p in positions}
    for config in configs:
        total = sum(least[config, p] for p in positions)
        ratios = [sum(sums[config, p, r] for p in positions) / sum(sums[base, p, r] for p in positions) for r in rounds]
        sites = statistics.median(least[config, p] / least[base, p] for p in positions)
        print(
            f"| {config} | {total:.0f} | {total / sum(least[base, p] for p in positions):.3f} | "
            + " ".join(f"{ratio:.3f}" for ratio in ratios)
            + f" | {statistics.median(ratios):.3f} | {sites:.3f} |"
        )


if __name__ == "__main__":
    main()
