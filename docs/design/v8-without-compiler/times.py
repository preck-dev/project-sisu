#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The time of each setting over the sites, from the rows of gather.py.

Usage: times.py TIMES.tsv [SUMS.tsv]

A step counts if it ended `ok` with every setting in every round. A site's figure is the sum of its steps, the median
over the rounds. `thread` is the processor time of the script's own thread, `process` that of all threads.
"""

import collections
import csv
import gzip
import statistics
import sys

SHOWN = ["014", "022", "036", "078", "095", "100"]
KINDS = {"clock_us": "clock", "thread_us": "thread", "process_us": "process", "system_us": "system", "faults": "faults"}


def main() -> None:
    opener = gzip.open if sys.argv[1].endswith(".gz") else open
    with opener(sys.argv[1], "rt", encoding="utf-8") as handle:
        rows = [row for row in csv.DictReader(handle, delimiter="\t", quoting=csv.QUOTE_NONE) if row["step"] != "after"]
    configs = list(dict.fromkeys(row["config"] for row in rows))
    rounds = sorted({row["round"] for row in rows})
    ended = collections.defaultdict(set)
    for row in rows:
        if row["outcome"] == "ok":
            ended[row["position"], row["step"]].add((row["config"], row["round"]))
    good = {key for key, seen in ended.items() if len(seen) == len(configs) * len(rounds)}
    print(f"{len(good)} of {len({(r['position'], r['step']) for r in rows})} steps count, {len(rounds)} rounds")
    sums: dict[tuple[str, str, str, str], float] = collections.defaultdict(float)
    for row in rows:
        if (row["position"], row["step"]) in good:
            for kind in KINDS:
                sums[row["config"], row["position"], kind, row["round"]] += float(row[kind])
    positions = sorted({position for position, _ in good})
    middle = {
        (c, p, k): statistics.median(sums[c, p, k, r] for r in rounds)
        for c in configs
        for p in positions
        for k in KINDS
    }
    print(
        "| ms of the script's thread | sum | process | clock | system | faults | " + " | ".join(SHOWN) + " | rounds |"
    )
    for config in configs:
        total = {kind: sum(middle[config, p, kind] for p in positions) for kind in KINDS}
        each = [sum(sums[config, p, "thread_us", r] for p in positions) / 1000 for r in rounds]
        print(
            f"| {config} | {total['thread_us'] / 1000:.0f} | {total['process_us'] / 1000:.0f} | "
            f"{total['clock_us'] / 1000:.0f} | {total['system_us'] / 1000:.0f} | {total['faults']:.0f} | "
            + " | ".join(f"{middle[config, p, 'thread_us'] / 1000:.0f}" for p in SHOWN if p in positions)
            + f" | {min(each):.0f} to {max(each):.0f} |"
        )
    if len(sys.argv) > 2:
        with open(sys.argv[2], "w", encoding="utf-8") as handle:
            handle.write("config\tposition\tround\tthread_ms\tprocess_ms\tclock_ms\tsystem_ms\tfaults\n")
            for config in configs:
                for position in positions:
                    for number in rounds:
                        kinds = ("thread_us", "process_us", "clock_us", "system_us")
                        cells = [sums[config, position, kind, number] / 1000 for kind in kinds]
                        faults = sums[config, position, "faults", number]
                        text = "\t".join(f"{value:.1f}" for value in cells)
                        handle.write(f"{config}\t{position}\t{number}\t{text}\t{faults:.0f}\n")


if __name__ == "__main__":
    main()
