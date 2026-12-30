#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The npm libraries of v8-blood's own test with both interpreters, which its table leaves out: milliseconds of the
first round and of the later half, the best of two processes. It runs in the folder that holds v8-blood/ and node/."""

import math
import subprocess

ROUNDS = {"typescript": 4, "acorn": 8, "esprima": 8, "prettier": 8, "lodash": 12, "marked": 16, "immutable": 16,
          "ramda": 60, "handlebars": 60, "yaml": 20, "underscore": 60, "bignumber": 60}  # fmt: skip
PROGRAM, FOLDER = "/mnt/v8-blood/tools/libraries/programs.js", "/mnt/v8-blood/out/libraries"
ENGINES = {
    "blood --jitless": ["./d8-blood", "--jitless", PROGRAM, "--"],
    "node --jitless": ["node", "--jitless", PROGRAM],
}


def main() -> None:
    ratios: dict[int, list[float]] = {0: [], 1: []}
    print("library\tfirst blood\tfirst node\twarm blood\twarm node\tsame result")
    for name, rounds in ROUNDS.items():
        best: dict[str, list[float]] = {}
        results = set()
        for engine, command in ENGINES.items():
            for _ in range(2):
                done = subprocess.run(
                    [*command, FOLDER, name, str(rounds)], capture_output=True, text=True, timeout=900
                )
                lines = done.stdout.splitlines()
                times = [float(line.split(": ")[1]) for line in lines if line[:1].isdigit() and ": " in line]
                results.add("\n".join(line for line in lines if not line[:1].isdigit()))
                late = times[len(times) // 2 :]
                now = [times[0], sum(late) / len(late)] if late else [math.nan, math.nan]
                best[engine] = [min(a, b) for a, b in zip(best.get(engine, now), now)]
        (a, b), (c, d) = best.values()
        ratios[0].append(a / c)
        ratios[1].append(b / d)
        print(f"{name}\t{a:.1f}\t{c:.1f}\t{b:.2f}\t{d:.2f}\t{len(results) == 1}", flush=True)
    for index, kind in enumerate(("first", "warm")):
        print(
            f"geometric mean of blood / node, {kind}: {math.exp(sum(map(math.log, ratios[index])) / len(ratios[index])):.2f}"
        )


if __name__ == "__main__":
    main()
