#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What handing over functions could save at most, each by itself and in groups that call each other.

Usage: groups.py [--parts] [--callbacks] NAME=COUNTS_FOLDER...

COUNTS_FOLDER is what a browser with ../heat/count_by_function.py and count_calls.py wrote; the thread with the most
opcodes is taken. Any function may be handed over. What that changes, with the prices below:

- its plain opcodes become faster: numbers, tests, jumps and moves, and with `copied` also elements by key and variables
  of outer functions, as if all of them lay in the module's memory (words as in shapes.py),
- every other opcode of it, and every call of a built-in function or of a function that stays, asks the engine once more,
- every call from a function that stays, or from a built-in, pays a way in and out,
- a call between two functions that are handed over pays neither, and becomes as much faster as a plain opcode.

`alone` takes each function for which that is a gain when all others stay. `together` takes the set of functions with
the largest gain of all sets (a minimum cut). Both in % of the time of all opcodes. This is the most that could be
saved and not a forecast: with `copied` the copying itself is free and `a[i]` is an element, with `asked` the engine is
asked for each element and each outer variable. Texts are always asked for, one call for each character, where the
trial by hand copied them. Times of opcodes as in shapes.py.

--parts prints the largest groups of functions that call each other in the best set for Pulley, `copied`.
--callbacks counts a call that comes through a built-in (`forEach`, `map`) like a direct one, as if the loop of the
built-in were handed over too.
"""

import collections
import sys
from pathlib import Path

ARGUMENTS, sys.argv = sys.argv[1:], sys.argv[:1]  # shapes.py is a program too: without arguments it prints its head
import shapes as s  # noqa: E402

GHZ = 4.6  # of the processor on which the cycles of the ways were measured
# times as fast as Boa, cycles of a way in and out, cycles of a question to the engine: the tables of the design page
WAYS = {"Pulley": (3.5, 750, 470), "code, kinds checked": (2.8, 255, 30), "code, kinds known": (40, 255, 30)}
KEPT = {"copied": {*s.NUMBERS, *s.ELEMENTS, *s.OUTER}, "asked": {*s.NUMBERS}}


def read(folder: str) -> tuple[list[tuple[int, collections.Counter]], list[tuple[int, int, int, int]]]:
    best, calls = [], []
    for path in Path(folder).glob("*.tsv"):
        head, *lines = path.read_text(encoding="utf-8").splitlines()
        names = [cell.split(":")[1] for cell in head.split("\t")[1:]]
        rows = []
        for line in lines:
            called, _, _, *steps = line.split("\t")
            ran = collections.Counter()
            for cell in ",".join(steps).split(","):
                if cell:
                    number, count = cell.split(":")
                    ran[names[int(number)]] += int(count)
            rows.append((int(called), ran))
        if sum(sum(r[1].values()) for r in rows) > sum(sum(r[1].values()) for r in best):
            best = rows
            text = path.with_suffix(".calls").read_text(encoding="utf-8")
            calls = [tuple(int(cell) for cell in line.split("\t")) for line in text.splitlines()]
    return best, calls


def cost(ran: collections.Counter) -> float:
    return sum(n * s.PRICE.get(o, s.OTHER) for o, n in ran.items())


def cut(gain: list[float], arcs: dict[tuple[int, int], float]) -> set[int]:
    """The set S with the largest sum of gain[S] less the arcs that lead out of S (Dinic's method)."""
    source, sink = len(gain), len(gain) + 1
    to, room, out = [], [], [[] for _ in range(len(gain) + 2)]

    def arc(a: int, b: int, size: float) -> None:
        for x, y, r in ((a, b, round(size)), (b, a, 0)):
            out[x].append(len(to))
            to.append(y)
            room.append(r)

    for node, value in enumerate(gain):
        arc(source, node, value) if value > 0 else arc(node, sink, -value)
    for (a, b), size in arcs.items():
        arc(a, b, size)
    while True:
        level = {source: 0}
        row = collections.deque([source])
        while row:
            node = row.popleft()
            for e in out[node]:
                if room[e] and to[e] not in level:
                    level[to[e]] = level[node] + 1
                    row.append(to[e])
        if sink not in level:
            return set(level) - {source}
        at, path, node = [0] * len(out), [], source
        while True:
            if node == sink:
                flow = min(room[e] for e in path)
                for e in path:
                    room[e] -= flow
                    room[e ^ 1] += flow
                path, node = [], source
            elif at[node] < len(out[node]):
                e = out[node][at[node]]
                if room[e] and level.get(to[e]) == level[node] + 1:
                    path.append(e)
                    node = to[e]
                else:
                    at[node] += 1
            elif node == source:
                break
            else:
                node = to[path.pop() ^ 1]
                at[node] += 1


def saved(
    rows: list, calls: list, way: str, kept: str, callbacks: bool
) -> tuple[float, float, set[int], dict[tuple[int, int], int]]:
    """Nanoseconds saved alone and together, the best set, and the direct calls."""
    faster, enter, ask = WAYS[way]
    less, enter, ask = 1 - 1 / faster, enter / GHZ, ask / GHZ
    direct = collections.Counter()
    for a, b, all_of_them, native in calls:
        direct[a, b] += all_of_them - (0 if callbacks else native)
    made, got = collections.Counter(), collections.Counter()
    for (a, b), n in direct.items():
        made[a] += n
        got[b] += n
    gain, alone = [], []
    for number, (called, ran) in enumerate(rows):
        plain = sum(ran[o] * s.PRICE[o] for o in KEPT[kept])
        others = sum(n for o, n in ran.items() if o not in KEPT[kept] and o != "Call")
        built_in = max(0, ran["Call"] - made[number])
        outside = max(0, called - got[number])
        itself = direct[number, number]
        value = plain * less - ask * (others + built_in) - enter * outside
        gain.append(value + s.PRICE["Call"] * less * made[number])
        alone.append(
            value + s.PRICE["Call"] * less * itself - ask * (made[number] - itself) - enter * (got[number] - itself)
        )
    arcs = collections.Counter()
    for (a, b), n in direct.items():
        if a != b:
            arcs[a, b] += n * (s.PRICE["Call"] * less + ask)  # the caller is handed over, the called one stays
            arcs[b, a] += n * enter  # the other way round
    best = cut(gain, arcs)
    total = sum(gain[n] for n in best) - sum(size for (a, b), size in arcs.items() if a in best and b not in best)
    return sum(a for a in alone if a > 0), total, best, direct


def groups(best: set[int], direct: dict[tuple[int, int], int]) -> list[set[int]]:
    beside = collections.defaultdict(set)
    for (a, b), n in direct.items():
        if n and a in best and b in best:
            beside[a].add(b)
            beside[b].add(a)
    left, found = set(best), []
    while left:
        group, row = set(), [left.pop()]
        while row:
            node = row.pop()
            group.add(node)
            row += beside[node] & left
            left -= beside[node]
        found.append(group)
    return found


if __name__ == "__main__":
    parts, callbacks = "--parts" in ARGUMENTS, "--callbacks" in ARGUMENTS
    heads = (f"{way}, {kept}, {how}" for way in WAYS for kept in KEPT for how in ("alone", "together"))
    print("saved, % of the time of the opcodes", *heads, sep="\t")
    for word in ARGUMENTS:
        if word.startswith("--"):
            continue
        name, folder = word.split("=", 1)
        rows, calls = read(folder)
        whole = sum(cost(ran) for _, ran in rows)
        cells, found = [], []
        for way in WAYS:
            for kept in KEPT:
                alone, together, best, direct = saved(rows, calls, way, kept, callbacks)
                cells += [f"{100 * alone / whole:.1f}", f"{100 * together / whole:.1f}"]
                found = found or groups(best, direct)
        print(name, *cells, sep="\t")
        if parts:
            found.sort(key=lambda g: -sum(cost(rows[n][1]) for n in g))
            for group in found[:4]:
                ways = sum(rows[n][0] for n in group) - sum(
                    n for (a, b), n in direct.items() if a in group and b in group
                )
                time = 100 * sum(cost(rows[n][1]) for n in group) / whole
                print(f"  {len(group)} functions, {time:.1f} % of the time, {ways} ways in", end=": ")
                hot = sorted(group, key=lambda n: -cost(rows[n][1]))[:6]
                print(*(f"{100 * cost(rows[n][1]) / whole:.1f} % in {rows[n][0]} calls" for n in hot), sep=", ")
