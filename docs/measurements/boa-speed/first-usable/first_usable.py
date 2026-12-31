#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What held a page up while a wheel was turned: read from the lines that `probe.patch` makes a servoshell print.

Usage: first_usable.py visits [--question TEXT] LOG...   one row for each visit, tab-separated
       first_usable.py tasks LOG [LEAST]                 the tasks, scripts and pictures of one visit, in order

LOG is what `counted_visit.py` keeps of the browser's output, named POSITION-WAY-ROUND.json.log. Times are seconds since
the browser started. A notch is counted from the first picture until 12 s.

`told` is the wait as it was: until Paint has the answer. `ran` is what stays if the answer goes out as soon as the
wheel event has run: the end of the first such event that began after the notch and ended no later than its answer. It
is worked out from the same visit, not measured. TEXT is part of the address of the script that shows the cookie question.
The output of `tasks` holds the site's addresses: keep it outside the repository.
"""

import sys
from pathlib import Path

LATE = 0.45
UNTIL = 12.0

Line = tuple[str, float, float, float, str, str]


def read(path: str) -> list[Line]:
    """(kind, begin, end, processor time, thread, words) of each line."""
    lines = []
    for line in open(path, errors="replace"):
        at = line.find("FU\t")
        parts = line[at:].rstrip("\n").split("\t") if at >= 0 else []
        if len(parts) >= 7:
            try:
                lines.append((parts[1], *(float(p) / 1e3 for p in parts[2:5]), parts[5], parts[6]))
            except ValueError:
                pass  # two threads wrote into one line
    start = next((line[1] for line in lines if line[0] == "START"), min(line[1] for line in lines))
    return [(kind, a - start, b - start, cpu, thread, words) for kind, a, b, cpu, thread, words in lines]


def waits(lines: list[Line], seen: float) -> list[tuple[float, float, float]]:
    """(sent, told, ran) of each notch; the last two are waits."""
    events = sorted((line[1], line[2]) for line in lines if line[0] == "WHEELEVENT")
    answers = {line[5].split(" wheel=")[0]: line[2] for line in lines if line[0] == "ANSWER"}
    at_once = {line[5] for line in lines if line[0] == "ATONCE"}
    out = []
    for kind, sent, _, _, _, name in lines:
        if kind != "NOTCH" or not seen <= sent <= UNTIL:
            continue
        if name in at_once:
            out.append((sent, 0.0, 0.0))
        elif name in answers:
            told = answers[name]
            ran = next((end for began, end in events if began >= sent and end <= told), told)
            out.append((sent, told - sent, ran - sent))
    return out


def visits(paths: list[str], question: str) -> None:
    print(
        "position\tway\tround\tfirst_picture\tnotches\tlongest_told\tlongest_ran\tmean_told\tmean_ran\tlate_told\tlate_ran"
        "\tlongest_task\ttasks_over_200_ms\tscript_thread_12_s\tquestion_script_ended"
    )
    for path in paths:
        position, way, number = Path(path).name.split(".")[0].split("-")
        lines = read(path)
        seen = min(line[2] for line in lines if line[0] == "LIST")
        notches = waits(lines, seen)
        tasks = [line for line in lines if line[0] in ("TASK", "RENDER") and line[4] == "Script#1" and line[1] < UNTIL]
        long = [end - began for kind, began, end, *_ in tasks if kind == "TASK"]
        cells = [f"{seen:.2f}", str(len(notches))]
        if notches:
            for pick in (max, lambda v: sum(v) / len(v)):
                cells += [f"{pick([n[i] for n in notches]):.2f}" for i in (1, 2)]
            cells += [str(sum(n[i] > LATE for n in notches)) for i in (1, 2)]
        else:
            cells += [""] * 6
        shown = next(
            (f"{line[2]:.2f}" for line in lines if question and line[0] == "SCRIPT" and question in line[5]), ""
        )
        cells += [f"{max(long):.2f}", str(sum(t > 0.2 for t in long)), f"{sum(line[3] for line in tasks):.2f}", shown]
        print("\t".join([position.rstrip("ab"), way, number, *cells]))


def tasks(path: str, least: float) -> None:
    for kind, began, end, cpu, thread, words in read(path):
        if kind in ("TASK", "RENDER", "SCRIPT", "READ") and end - began >= least:
            print(
                f"{'' if kind in ('TASK', 'RENDER') else '    '}{began:6.2f} {end:6.2f} {end - began:5.2f} s (processor {cpu:5.2f}) {thread} {kind} {words[:160]}"
            )


if __name__ == "__main__":
    what, *rest = sys.argv[1:] or ["help"]
    if what == "visits":
        text = ""
        if rest[:1] == ["--question"]:
            text, rest = rest[1], rest[2:]
        visits(rest, text)
    elif what == "tasks":
        tasks(rest[0], float(rest[1]) if len(rest) > 1 else 0.05)
    else:
        sys.exit(__doc__)
