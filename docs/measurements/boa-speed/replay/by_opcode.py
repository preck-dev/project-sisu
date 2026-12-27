#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What each opcode of Boa costs on a replayed visit, with everything its handler calls.

Usage: by_opcode.py OUT.json SYMBOLS PROGRAM ENGINE_SRC COUNTS [--under OPCODE]

OUT.json as for by_kind.py. COUNTS is the output of the browser with a counter for each opcode: the last line
`OPCOUNT` of the thread with the most counts is used. --under lists the functions below one opcode.
"""

import collections
import gzip
import json
import re
import sys
from pathlib import Path

import by_kind


def counts(path: str) -> dict[str, int]:
    best: dict[str, int] = {}
    for line in Path(path).read_text(errors="replace").splitlines():
        if "OPCOUNT" in line:
            words = dict(w.split("=") for w in line.split() if "=" in w)
            if int(words["all"]) > best.get("all", 0):
                best = {k: int(v) for k, v in words.items()}
    return best


def main() -> None:
    args = sys.argv[1:]
    under = args.pop(args.index("--under") + 1) if "--under" in args else ""
    out, symbols_path, program, source, count_path = args[:5]
    symbols = by_kind.Symbols(symbols_path)
    loop = by_kind.Loop(symbols, program, source)
    taken = json.load(gzip.open(out + ".prof.gz", "rt"))
    note = json.loads(Path(out).read_text())
    tid = by_kind.main_thread(taken["samples"])
    thread = next(t for t in note["threads"] if t["tid"] == tid)
    steps = counts(count_path)
    snake = {re.sub(r"(?<!^)(?=[A-Z])", "_", n).lower(): n for n in loop.names}
    own, below, leaves = collections.Counter(), collections.Counter(), collections.Counter()
    total = 0
    for _, of, _, _, frames in taken["samples"]:
        if of != tid:
            continue
        total += 1
        names = [symbols.name(a - (1 if i else 0)) if "servoshell" in m else "lib" for i, (m, a) in enumerate(frames)]
        at = next((i for i, n in enumerate(names) if by_kind.BOA_RUN.search(n)), None)
        if at is None:
            below["outside the loop"] += 1
            continue
        if at == 0:
            own[loop.opcode(frames[0][1])] += 1
            continue
        found = next((m[1] for n in reversed(names[:at]) if (m := re.search(r"vm::opcode::handle_(\w+)", n))), None)
        name = snake.get(found, found) if found else loop.opcode(frames[at][1] - 1)
        if any(by_kind.BOA_COLLECTOR.search(n) for n in names[:at]):
            name = "the collector"
        below[name] += 1
        if name == under:
            leaves[" < ".join(n[:100] for n in names[: min(at, 3)])] += 1
    seconds = thread["ms"] / 1000
    print(f"{seconds:.2f} s, {thread['instructions'] / 1e9:.1f} G instructions, {steps['all'] / 1e6:.0f} M opcodes, "
          f"{thread['instructions'] / steps['all']:.1f} instructions and {1e9 * seconds / steps['all']:.2f} ns for each")  # fmt: skip
    print(f"{'opcode':34}{'M times':>9}{'% steps':>8}{'loop %':>8}{'below %':>8}{'ns each':>9}")
    rows = set(own) | set(below) | {k for k, v in steps.items() if v > 0.003 * steps["all"] and k != "all"}
    for name in sorted(rows, key=lambda n: -(own[n] + below[n])):
        times = steps.get(name, 0)
        share = (own[name] + below[name]) / total
        if share < 0.002 and times < 0.003 * steps["all"]:
            continue
        each = f"{1e9 * share * seconds / times:9.1f}" if times > 1e5 else ""
        print(
            f"{name:34}{times / 1e6:9.1f}{100 * times / steps['all']:8.1f}{100 * own[name] / total:8.1f}{100 * below[name] / total:8.1f}{each}"
        )
    for name, n in leaves.most_common(30):
        print(f"{100 * n / total:6.2f}  {name}")


main()
