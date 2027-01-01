#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""counts_rounds.py ROUND OUT.tsv NAME=PROGRAM...

One round over all loops with every program, in an order that is drawn anew for each loop and round. Appends loop,
program, round, cycles, instructions, missed branches and failed store forwards (user mode) to OUT.tsv.
"""

import pathlib
import random
import sys

sys.argv, arguments = [sys.argv[0], "0", "/dev/null", "all"], sys.argv[1:]
import counts  # noqa: E402  (it reads its own arguments; with no round it runs nothing)

HERE = pathlib.Path(__file__).parent


def main() -> None:
    number, out, *words = arguments
    programs = dict(word.split("=", 1) for word in words)
    draw = random.Random(int(number))
    with open(out, "a", encoding="utf-8") as table:
        for script in sorted((HERE / "kernels").glob("*.js")):
            names = list(programs)
            draw.shuffle(names)
            for name in names:
                each = counts.run([programs[name]], script, 15)
                print(script.stem, name, number, *each.values(), sep="\t", file=table, flush=True)


main()
