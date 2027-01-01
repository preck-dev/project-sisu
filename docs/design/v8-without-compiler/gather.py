#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Reads what `steps.so` left and makes two files of it.

Usage: gather.py FOLDER TIMES.tsv [STACKS.json]     (in the lab folder, after take.py)

TIMES.tsv: one row for each run and step: how it ended, and its own clock, thread and process time in microseconds, page
faults and system time. STACKS.json: the samples with the names of the functions, the innermost first; of a build with
line tables also the functions that the compiler put into their callers.
"""

import bisect
import collections
import glob
import json
import os
import re
import subprocess
import sys
from array import array
from collections.abc import Iterator

PROGRAMS = {"v8": "d8/d8", "boa": "bin/pjm-pgo", "boa-samples": "bin/pjm-samples"}


def words(path: str) -> array:
    """The file up to its first hole of a megabyte."""
    data = array("Q")
    with open(path, "rb") as handle:
        while chunk := handle.read(1 << 20):
            data.frombytes(chunk)
            if not any(chunk[-4096:]) and not any(chunk):
                break
    return data


def records(data: array) -> Iterator[tuple[int, int]]:
    at = 0
    while at < len(data) and data[at]:
        yield data[at], at
        at += 18 if data[at] == 1 else 4 + data[at + 3]


class Names:
    """The names of one program's functions."""

    def __init__(self, path: str) -> None:
        self.path = path
        lines = subprocess.run(
            ["nm", "-C", "-n", path], capture_output=True, text=True, check=False
        ).stdout.splitlines()
        found = [line.split(" ", 2) for line in lines if line[:1] in "0123456789abcdef" and line[17:18] in "tTwWvV"]
        self.starts = [int(row[0], 16) for row in found]
        self.names = [row[2] for row in found]

    def one(self, address: int) -> str:
        at = bisect.bisect_right(self.starts, address) - 1
        return self.names[at] if at >= 0 else hex(address)

    def many(self, addresses: list[int], inlined: bool) -> dict[int, list[str]]:
        if not inlined:
            return {address: [self.one(address)] for address in addresses}
        text = "".join(f"{address:#x}\n" for address in addresses)
        out = subprocess.run(
            [SYMBOLIZER, f"--obj={self.path}", "--output-style=JSON", "--demangle"],
            input=text, capture_output=True, text=True, check=True,
        ).stdout  # fmt: skip
        result = {}
        for address, line in zip(addresses, out.splitlines(), strict=True):
            frames = [frame["FunctionName"] or "?" for frame in json.loads(line).get("Symbol", [])]
            result[address] = frames or [self.one(address)]
        return result


found = sorted(glob.glob("/usr/bin/llvm-symbolizer*") + glob.glob("/usr/lib/llvm-*/bin/llvm-symbolizer"))
SYMBOLIZER = found[-1] if found else ""


def program(config: str) -> str:
    return PROGRAMS.get(config, PROGRAMS["v8"] if config.startswith("v8") else f"bin/pjm-{config}")


def main() -> None:
    folder, times = sys.argv[1], sys.argv[2]
    stacks = sys.argv[3] if len(sys.argv) > 3 else None
    raw: dict[str, collections.Counter[tuple]] = collections.defaultdict(collections.Counter)
    with open(times, "w", encoding="utf-8") as table:
        table.write("config\tposition\tround\tstep\toutcome\tclock_us\tthread_us\tprocess_us\tfaults\tsystem_us\n")
        for path in sorted(glob.glob(f"{folder}/*.steps")):
            match = re.fullmatch(r"(.+)-(\d{3})-(\d+)\.steps", os.path.basename(path))
            assert match is not None
            config, position, number = match.groups()
            regions = []
            base = None
            with open(f"{path}.maps", encoding="utf-8") as handle:
                for line in handle:
                    part = line.split()
                    low, high = (int(x, 16) for x in part[0].split("-"))
                    name = part[5] if len(part) > 5 else "[none]"
                    if base is None and name.endswith(program(config)):
                        base = low
                    regions.append((low, high, name))
            assert base is not None, path
            data = words(path)
            before = None
            waiting: list[tuple[int, tuple[int, ...]]] = []
            for kind, at in records(data):
                if kind == 2:
                    waiting.append((data[at + 2], tuple(data[at + 4 : at + 4 + data[at + 3]])))
                    continue
                text = data[at + 6 : at + 18].tobytes().rstrip(b"\0").decode(errors="replace").split("\t")
                values = list(data[at + 1 : at + 6])
                if text[0] == "RESULT" and before is not None:
                    own = [new - old for new, old in zip(values, before, strict=True)]
                    row = [own[0] // 1000, own[1] // 1000, own[2] // 1000, own[3], own[4]]
                    table.write("\t".join([config, position, number, text[1], text[2], *map(str, row)]) + "\n")
                    for weight, addresses in waiting:
                        resolved = []
                        for index, address in enumerate(addresses):
                            address -= index > 0
                            inside = next((r for r in regions if r[0] <= address < r[1]), None)
                            if inside and inside[2].endswith(program(config)):
                                resolved.append(address - base)
                            else:
                                resolved.append(-1 - (hash_name(inside[2]) if inside else 0))
                        raw[config][position, number, text[1], tuple(resolved)] += weight
                waiting = []
                before = values
    if not stacks:
        return
    result = {}
    for config, counts in raw.items():
        addresses = sorted({a for key in counts for a in key[3] if a >= 0})
        names = Names(program(config)).many(addresses, config == "boa-samples" and bool(SYMBOLIZER))
        table_of: dict[str, int] = {}
        rows: collections.Counter[tuple] = collections.Counter()
        for (position, number, step, resolved), weight in counts.items():
            stack = []
            for address in resolved:
                for name in names[address] if address >= 0 else [f"[{OTHERS[-1 - address]}]"]:
                    stack.append(table_of.setdefault(name, len(table_of)))
            rows[position, number, step, tuple(stack)] += weight
        result[config] = {
            "names": list(table_of),
            "rows": [[*key[:3], weight, list(key[3])] for key, weight in rows.items()],
        }
        print(config, len(addresses), "places", len(rows), "stacks", flush=True)
    with open(stacks, "w", encoding="utf-8") as handle:
        json.dump(result, handle)


OTHERS = ["elsewhere"]


def hash_name(name: str) -> int:
    short = os.path.basename(name)
    if short not in OTHERS:
        OTHERS.append(short)
    return OTHERS.index(short)


if __name__ == "__main__":
    main()
