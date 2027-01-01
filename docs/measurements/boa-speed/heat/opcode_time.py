#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The time of Boa's loop and plain opcodes, opcode by opcode, and how hot the functions were that ran them.

Usage: opcode_time.py SYMBOLS PROGRAM ENGINE_SRC PROFILE[,PROFILE...] [COUNTS_DIR]

A PROFILE is OUT.json of counted_visit.py (PROFILE=time) or a visit of until_usable.py (.json.gz); several of one
site are averaged. "The loop and the plain opcodes" is what causes.py --steps calls "the loop itself" and "the
other opcodes": no calls, no properties that are added, no built-ins, no collections. ENGINE_SRC is
core/engine/src of the fork's commit in PROGRAM.

COUNTS_DIR is the folder that a browser with count_by_function.py wrote; the thread with the most opcodes counts.
Each opcode then gets one price, its time by its count, and a function's time is the sum of its opcodes' prices.
So the time of a function is an estimate: an opcode may cost more in one function than in another.
"""

import collections
import gzip
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "replay"), str(HERE.parent / "pages")]
import by_kind  # noqa: E402
import causes  # noqa: E402

PLAIN = ("running: the loop itself", "running: the other opcodes")
HANDLER = re.compile(r"vm::opcode::handle_(\w+)")
STEPS = ("up to 100", "101 to 1,000", "1,001 to 10,000", "over 10,000")


def samples(path: str) -> tuple[list, float]:
    """The frames of the page's thread, and the seconds of one sample."""
    if path.endswith(".gz"):
        with gzip.open(path, "rt") as handle:
            data = json.load(handle)
        until = data["times"]["usable"]
        rows = [(s[1], [(data["modules"][m], a) for m, a in s[3]]) for s in data["samples"] if 0 <= s[0] <= until]
        seconds = None
    else:
        with gzip.open(path + ".prof.gz", "rt") as handle:
            rows = [(s[1], [tuple(f) for f in s[4]]) for s in json.load(handle)["samples"]]
        seconds = {t["tid"]: t["ms"] / 1000 for t in json.loads(Path(path).read_text())["threads"]}
    tid = collections.Counter(t for t, _ in rows).most_common(1)[0][0]
    frames = [f for t, f in rows if t == tid]
    return frames, (seconds[tid] / len(frames) if seconds else 1 / data["hz"])


def by_opcode(paths: list[str], symbols: causes.Symbols, loop: by_kind.Loop) -> tuple:
    """Seconds of each opcode in the loop and in its handler, and of each step of causes.py; means of the visits."""
    snake = {re.sub(r"(?<!^)(?=[A-Z])", "_", n).lower(): n for n in loop.names}
    inside, outside, steps = collections.Counter(), collections.Counter(), collections.Counter()
    for path in paths:
        frames, each = samples(path)
        each /= len(paths)
        for stack in frames:
            names = [
                symbols.name(a - (1 if i else 0)) if "servoshell" in m else "lib " + m.rsplit("/", 1)[-1]
                for i, (m, a) in enumerate(stack)
            ]
            step = causes.step_of_boa(causes.of_boa(names)[0], names)
            steps[step] += each
            if step not in PLAIN:
                continue
            at = next((i for i, name in enumerate(names) if causes.BOA_RUN.search(name)), None)
            if at == 0:
                inside[loop.opcode(stack[0][1])] += each
                continue
            below = names[:at] if at is not None else names
            found = next((m[1] for name in reversed(below) if (m := HANDLER.search(name))), None)
            if found:
                outside[snake.get(found, found)] += each
            else:
                outside[loop.opcode(stack[at][1] - 1) if at else "outside the loop"] += each
    return inside, outside, steps


class Function:
    def __init__(self, line: str) -> None:
        calls, backs, size, *ran = line.split("\t")
        self.calls, self.backs, self.bytes = int(calls), int(backs), int(size)
        self.ran = [{int(k): int(n) for k, n in (pair.split(":") for pair in step.split(",") if pair)} for step in ran]


def counts(folder: str) -> tuple[dict[int, str], dict[str, int], list[Function]]:
    best: tuple = (0, None)
    for path in Path(folder).glob("*.tsv"):
        head, *lines = path.read_text().splitlines()
        functions = [Function(line) for line in lines]
        total = sum(n for f in functions for step in f.ran for n in step.values())
        if total > best[0]:
            best = (total, (head, functions))
    head, functions = best[1]
    cells = [cell.split(":") for cell in head.split("\t")[1:]]
    return {int(i): name for i, name, _ in cells}, {name: int(n) for _, name, n in cells}, functions


def share(value: float, whole: float) -> str:
    return f"{100 * value / whole:5.1f} %"


def heat(folder: str, inside: collections.Counter, outside: collections.Counter) -> None:
    names, to_handler, functions = counts(folder)
    ran = collections.Counter()
    for f in functions:
        for step in f.ran:
            for k, n in step.items():
                ran[names[k]] += n
    every = sum(ran.values())
    next_one = inside["the next opcode"] + inside["to a handler"]
    time = collections.Counter()
    for name in ran:
        time[name] = inside[name] + outside[name] + next_one * ran[name] / every
    whole = sum(time.values())
    lost = sum(inside.values()) + sum(outside.values()) - whole
    print(f"\n{every / 1e6:.0f} M opcodes, {sum(to_handler.values()) / every:.1%} of them to a handler; "
          f"{len(functions)} functions ran; {lost:.2f} s have no opcode")  # fmt: skip
    print(f"{'opcode':30}{'M times':>9}{'% steps':>9}{'% to handler':>14}{'s':>8}{'ns each':>9}")
    for name, value in time.most_common(28):
        print(f"{name:30}{ran[name] / 1e6:9.1f}{100 * ran[name] / every:9.1f}"
              f"{100 * to_handler[name] / ran[name]:14.1f}{value:8.2f}{1e9 * value / ran[name]:9.1f}")  # fmt: skip
    price = {k: time[name] / ran[name] for k, name in names.items() if ran[name]}
    cost = [sum(n * price[k] for step in f.ran for k, n in step.items()) for f in functions]
    print("\nfunctions by their calls in the whole visit: share of the functions, of the opcodes, of the time")
    for limit in (1, 10, 100, 1000, 10000):
        some = [i for i, f in enumerate(functions) if f.calls > limit]
        steps = sum(n for i in some for step in functions[i].ran for n in step.values())
        print(f"called more than {limit:>6} times: {len(some):6} {share(len(some), len(functions))} "
              f"{share(steps, every)} {share(sum(cost[i] for i in some), whole)}")  # fmt: skip
    print("\nopcodes by the calls and rounds that the function had behind it when they ran: opcodes, time")
    for i, step in enumerate(STEPS):
        steps = sum(sum(f.ran[i].values()) for f in functions)
        value = sum(n * price[k] for f in functions for k, n in f.ran[i].items())
        print(f"{step:>16}: {share(steps, every)} {share(value, whole)}")
    order = sorted(range(len(functions)), key=lambda i: -cost[i])
    print("\nthe functions with the most time: share of the time, of the bytecode, median calls")
    for part in (0.001, 0.01, 0.05, 0.1):
        some = order[: max(1, round(part * len(order)))]
        calls = sorted(functions[i].calls for i in some)
        size = sum(functions[i].bytes for i in some)
        print(f"{part:6.1%} ({len(some)}): {share(sum(cost[i] for i in some), whole)} "
              f"{share(size, sum(f.bytes for f in functions))} ({size / 1000:.0f} kB) {calls[len(calls) // 2]}")  # fmt: skip


def main() -> None:
    symbols_path, program, source, profiles, *folder = sys.argv[1:]
    symbols = causes.Symbols(symbols_path)
    loop = by_kind.Loop(by_kind.Symbols(symbols_path), program, source)
    inside, outside, steps = by_opcode(profiles.split(","), symbols, loop)
    for step, value in steps.most_common():
        if step.startswith("running"):
            print(f"{value:7.2f} s  {step}")
    plain = sum(steps[step] for step in PLAIN)
    print(f"\nthe loop and the plain opcodes: {plain:.2f} s of {sum(steps.values()):.2f}")
    print(f"{'opcode':30}{'in the loop':>12}{'in calls of it':>16}{'%':>7}")
    both = inside + outside
    for name, value in both.most_common(34):
        print(f"{name:30}{inside[name]:12.2f}{outside[name]:16.2f}{100 * value / plain:7.1f}")
    kinds = collections.Counter()
    for name, value in both.items():
        kinds[by_kind.of_opcode(name) if name[0].isupper() else "from one opcode to the next"] += value
    print("\nby kind of opcode")
    for kind, value in kinds.most_common():
        print(f"{kind:34}{value:7.2f}{100 * value / plain:7.1f} %")
    if folder:
        heat(folder[0], inside, outside)


if __name__ == "__main__":
    main()
