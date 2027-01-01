#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""split_table.py split.tsv [REFERENCE]: the forms of the crude call, for one round of each loop.

Prints, for each loop and form, instructions and cycles of each link (medians over the rounds, the empty loop of the same
program taken off), and the change against the same link of REFERENCE (default `base`): the mean over the links, and the
smallest and largest of the links. Last, the change as a mean over the five loops whose call makes a frame and does little
else, what it comes to at the sites by their number of such calls, each of the five, and two loops whose call makes no
frame. This last table comes twice: with the empty loop taken off and without. The empty loop runs at one of two speeds,
by the link, and taking it off moves all loops of a link by that.
"""

import collections
import statistics
import sys

PARTS = ["base", "whole", "no-place", "no-return", "no-find", "no-operator", "none"]
FORMS = [*PARTS, "safe", "safe-outside", "tuned", "tuned-outside"]
FRAMES = ("nothing", "one", "strict", "three", "method")
NO_FRAME = ("operator", "builtin")
# Calls with a frame in millions and cycles of the script thread in thousands of millions (call-steps.md, section 4).
SITES = {57: (19.0, 55.1), 100: (12.6, 52.6), 89: (3.3, 89.4)}


def main() -> None:
    reference = sys.argv[2] if len(sys.argv) > 2 else "base"
    runs = collections.defaultdict(list)
    with open(sys.argv[1], encoding="utf-8") as table:
        for line in table:
            loop, program, _, cycles, instructions, *_ = line.split("\t")
            if cycles.isdigit():
                form, link = program.rsplit(".", 1)
                runs[loop, form, link].append((int(cycles) / 1e6, int(instructions) / 1e6))
    loops = sorted({key[0] for key in runs}, key=lambda loop: (loop != "empty", loop))
    links = sorted({key[2] for key in runs})
    forms = [form for form in FORMS if ("empty", form, links[0]) in runs]
    print(len(runs["empty", forms[0], links[0]]), "rounds, links", *links)

    def value(loop: str, form: str, link: str, column: int, empty_off: bool = True) -> float:
        middle = statistics.median(run[column] for run in runs[loop, form, link])
        if empty_off and loop != "empty":
            middle -= statistics.median(run[column] for run in runs["empty", form, link])
        return middle

    def change(loop: str, form: str, link: str, column: int, empty_off: bool = True) -> float:
        return value(loop, form, link, column, empty_off) - value(loop, reference, link, column, empty_off)

    for loop in loops:
        print(
            f"\n{loop:14}{'instructions':>12}{'change':>8}{'cycles of each link':>26}{'mean':>7}{'change':>8}  from  to"
        )
        for form in forms:
            cycles = [value(loop, form, link, 0) for link in links]
            slower = [change(loop, form, link, 0) for link in links]
            print(
                f"  {form:14}{value(loop, form, links[0], 1):10.0f}{change(loop, form, links[0], 1):8.0f}     "
                + "".join(f"{v:7.0f}" for v in cycles)
                + f"{statistics.mean(cycles):7.0f}{statistics.mean(slower):8.0f}{min(slower):6.0f}{max(slower):5.0f}"
            )
    for empty_off in (True, False):
        print("\nmean of", *FRAMES, "- the empty loop", "taken off" if empty_off else "NOT taken off")
        print(
            "  form          instructions    cycles  each link          ",
            *(f"{site:>7}" for site in SITES),
            " ",
            "".join(f"{loop:>9}" for loop in (*FRAMES, *NO_FRAME)),
        )
        for form in forms:
            by_loop = [[change(loop, form, link, 0, empty_off) for link in links] for loop in (*FRAMES, *NO_FRAME)]
            each = [statistics.mean(loop[i] for loop in by_loop[: len(FRAMES)]) for i in range(len(links))]
            many = statistics.mean(change(loop, form, links[0], 1, empty_off) for loop in FRAMES)
            mean = statistics.mean(each)
            sites = " ".join(f"{mean * calls / cycles / 10:5.1f} %" for calls, cycles in SITES.values())
            print(
                f"  {form:14}{many:12.0f}{mean:10.0f}  "
                + "".join(f"{v:6.0f}" for v in each)
                + f"   {sites}   "
                + "".join(f"{statistics.mean(loop):9.0f}" for loop in by_loop)
            )


main()
