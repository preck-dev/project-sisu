#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The tables of v8-blood.md from the rows that run_engines.py wrote.

Usage: tables.py loops FILE.tsv
       tables.py sites FILE.tsv [SUMS.tsv]

Loops: the median over the rounds of what each loop printed. A time of 0 ms counts as half a millisecond in the mean.
Sites: a step counts if it ended `ok` on every engine in every round; a site counts if every process reached its end.
The figure of a site is the sum of its steps by the clock, the median over the rounds. SUMS.tsv gets the sums of every
round, with the processor time and the peak memory of the process; the rows of the single steps are not in the
repository.
"""

import collections
import csv
import math
import re
import statistics
import sys

ALL = ["boa", "boa-copied", "sm-nojit", "sm", "blood-jitless", "blood", "v8-jitless", "v8"]
Rows = list[dict[str, str]]


def mean(values: list[float]) -> float:
    return math.exp(sum(map(math.log, values)) / len(values))


def line(head: str, cells: list[str]) -> None:
    print(f"| {head} | " + " | ".join(cells) + " |")


def loops(rows: Rows, order: list[str]) -> None:
    times: dict[str, dict[str, list[float]]] = collections.defaultdict(lambda: collections.defaultdict(list))
    stops: dict[tuple[str, str], list[int]] = collections.defaultdict(list)
    answers = collections.defaultdict(set)
    for row in rows:
        if row["step"] != "print":
            continue
        text = row["outcome"]
        if stop := re.match(r"BENCH objects-alive (\d+) longest (\d+) ms", text):
            stops[stop[1], row["config"]].append(int(stop[2]))
        elif (found := re.match(r"(?:BENCH )?(.+?) (\d+) ms(?: checksum)? ?(.*)$", text)) and found[1] != "total":
            name = f"{row['name']}: {found[1]}"
            times[name][row["config"]].append(float(found[2]))
            answers[name].add(found[3])
    line("Loop, ms", order)
    ratios = collections.defaultdict(list)
    for name, by in times.items():
        medians = {config: statistics.median(by[config]) for config in order}
        line(name, [f"{medians[config]:g}" for config in order])
        for config in order:
            ratios[config].append(max(medians[config], 0.5) / max(medians["boa"], 0.5))
    line(f"Geometric mean of {len(times)}, Boa is 1", [f"{mean(ratios[config]):.3f}" for config in order])
    print("Loops whose answer is not the same everywhere:", [name for name, seen in answers.items() if len(seen) > 1])
    for size in sorted({size for size, _ in stops}, key=int):
        line(f"Longest stop, ms, {size} objects alive", [f"{statistics.median(stops[size, c]):g}" for c in order])


def sites(rows: Rows, order: list[str], sums: str | None) -> None:
    ms: dict[tuple[str, str, str, str], float] = {}
    process: dict[tuple[str, str, str], tuple[str, float, int]] = {}
    ended: dict[tuple[str, str], dict[str, set[str]]] = collections.defaultdict(lambda: collections.defaultdict(set))
    rounds = sorted({row["round"] for row in rows})
    for row in rows:
        name, config, step = row["name"], row["config"], row["step"]
        if step == "process":
            process[name, config, row["round"]] = row["outcome"], float(row["cpu_ms"]), int(row["peak_mb"])
        elif step != "print":
            ended[name, step][config].add(row["outcome"])
            ms[name, step, config, row["round"]] = float(row["ms"])
    names = sorted({name for name, _ in ended})
    whole = [n for n in names if all(process[n, c, r][0] == "ok" for c in order for r in rounds)]
    print("Not counted, because a process did not reach its end:", [n for n in names if n not in whole])
    if "v8" in order:
        others: dict[str, int] = collections.Counter()
        for (name, _), by in ended.items():
            for config in order:
                if name in whole and by[config] != by["v8"]:
                    others[f"{config}: {'/'.join(sorted(by[config]))}, V8: {'/'.join(sorted(by['v8']))}"] += 1
        print("Steps that end otherwise than on V8:", dict(sorted(others.items())))
    counted = collections.defaultdict(list)
    for (name, step), by in ended.items():
        if name in whole and all(by[config] == {"ok"} for config in order):
            counted[name].append(step)
    print(f"{len(whole)} sites; {sum(map(len, counted.values()))} of {sum(n in whole for n, _ in ended)} steps count")
    total = {(n, c, r): sum(ms[n, s, c, r] for s in counted[n]) for n in whole for c in order for r in rounds}
    median = {(n, c): statistics.median(total[n, c, r] for r in rounds) for n in whole for c in order}
    line("Position, ms", order)
    for name in whole:
        line(name, [f"{median[name, config]:.0f}" for config in order])
    line("Sum", [f"{sum(median[n, c] for n in whole):.0f}" for c in order])
    for number in rounds:
        line(f"Sum of round {number}", [f"{sum(total[n, c, number] for n in whole):.0f}" for c in order])
    ratio = {c: [median[n, "boa"] / median[n, c] for n in whole] for c in order}
    line("Times as fast as Boa, middle site", [f"{statistics.median(ratio[c]):.2f}" for c in order])
    line("Sites on which it is faster than Boa", [str(sum(x > 1 for x in ratio[c])) for c in order])
    peak = {c: statistics.median(process[n, c, r][2] for n in whole for r in rounds) for c in order}
    line("Peak memory of the process, MiB, middle", [f"{peak[c]:.0f}" for c in order])
    if sums:
        with open(sums, "w", encoding="utf-8") as handle:
            handle.write("round\tconfig\tposition\tms\tcpu_ms\tpeak_mb\n")
            for (name, config, number), value in sorted(total.items()):
                _, cpu, memory = process[name, config, number]
                handle.write(f"{number}\t{config}\t{name}\t{value:.0f}\t{cpu:.0f}\t{memory}\n")


def main() -> None:
    with open(sys.argv[2], encoding="utf-8") as handle:
        rows = list(csv.DictReader(handle, delimiter="\t", quoting=csv.QUOTE_NONE))
    order = [config for config in ALL if any(row["config"] == config for row in rows)]
    if sys.argv[1] == "loops":
        loops(rows, order)
    else:
        sites(rows, order, sys.argv[3] if len(sys.argv) > 3 else None)


if __name__ == "__main__":
    main()
