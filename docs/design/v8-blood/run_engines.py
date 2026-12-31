#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Runs the recorded scripts and our hot loops on every engine in turns.

Usage: run_engines.py OUT.tsv ROUNDS JOBS sites|recordings|loops [POSITION,...]

It runs in the folder that holds bin/ (the two builds of preck-js-measure), d8-blood, d8/ (Google's build of V8), rec/,
visits/, loops/ and docs/. One row for each step and one, with the step `process`, for each process: its state, the
processor time of all its threads and its peak memory.
"""

import collections
import concurrent.futures
import csv
import os
import subprocess
import sys
import tempfile

MEASURE = "docs/measurements/boa-vs-spidermonkey"
D8 = ["--ignore-unhandled-promises"]
CONFIGS = {
    "boa": ["bin/pjm-boa"],
    "sm-nojit": ["bin/pjm-sm", "--no-jit"],
    "sm": ["bin/pjm-sm"],
    "blood-jitless": ["./d8-blood", *D8, "--jitless", "drive.js", "--"],
    "blood": ["./d8-blood", *D8, "drive.js", "--"],
    "v8-jitless": ["d8/d8", *D8, "--jitless", "drive.js", "--"],
    "v8": ["d8/d8", *D8, "drive.js", "--"],
}
LIMITS = {
    "sites": (180, []),
    "recordings": (60, ["--loop-limit", "100000000", "--abort-ms", "20000"]),
    "loops": (300, ["--loop-limit", "100000000000", "--abort-ms", "250000"]),
}


# CONFIGS=a,b runs only these; `boa-copied` is a trial build of Boa.
if chosen := os.environ.get("CONFIGS"):
    CONFIGS["boa-copied"] = ["bin/pjm-boa-copied"]
    CONFIGS = {name: CONFIGS[name] for name in chosen.split(",")}


def command(kind: str, config: str, preludes: list[str], after: str, files: list[str]) -> list[str]:
    program = CONFIGS[config]
    if program[-1] == "--":
        return [*program, *preludes, "--after", after, "--", *files]
    return [*program, *LIMITS[kind][1], *(a for p in preludes for a in ("--prelude", p)), "--after", after, *files]


def execute(kind: str, arguments: list[str]) -> tuple[str, float, int, list[list[str]]]:
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        child = subprocess.Popen(["timeout", "-s", "KILL", str(LIMITS[kind][0]), *arguments], stdout=out, stderr=err)
        _, status, usage = os.wait4(child.pid, 0)
        child.returncode = os.waitstatus_to_exitcode(status)
        out.seek(0)
        err.seek(0)
        lines = [line.split("\t") for line in out.read().decode(errors="replace").splitlines()]
        last = (err.read().decode(errors="replace").strip().splitlines() or [""])[-1].replace("\t", " ")[:160]
    state = "ok" if child.returncode == 0 else f"exit {child.returncode} {last}"
    return state, usage.ru_utime + usage.ru_stime, usage.ru_maxrss // 1024, lines


def main() -> None:
    out, rounds, jobs, kind = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    only = sys.argv[5].split(",") if len(sys.argv) > 5 else []
    work: dict[str, tuple[list[str], str, list[str]]] = {}
    if kind == "sites":
        with open("docs/measurements/compatibility-target-sites.csv", encoding="utf-8") as handle:
            sites = {row["position"].zfill(3): row["site"] for row in csv.DictReader(handle)}
        steps: dict[str, list[str]] = collections.defaultdict(list)
        with open("docs/measurements/boa-speed/frozen.tsv", encoding="utf-8") as handle:
            for row in csv.DictReader(handle, delimiter="\t"):
                stopped = row["boa"] == row["sm-nojit"] == row["sm-jit"] == "aborted"
                if row["step"] != "after" and not stopped:
                    steps[row["position"]].append(f"rec/scripts/{row['position']}/{row['step']}")
        for position, files in steps.items():
            site = f"rec/scripts/{position}/site.js"
            with open(site, "w", encoding="utf-8") as handle:
                handle.write(f"globalThis.__site = 'https://{sites[position]}/';\n")
            work[position] = ([site, f"{MEASURE}/shim.js"], "__drain()", files)
    elif kind == "recordings":
        for position in sorted(os.listdir("visits")):
            files = sorted(name for name in os.listdir(f"visits/{position}") if name[0].isdigit())
            work[position] = ([f"visits/{position}/site.js", f"{MEASURE}/shim.js"], "__drain()",
                              [f"visits/{position}/{name}" for name in files])  # fmt: skip
    else:
        for name in sorted(os.listdir("loops")):
            if name.endswith(".js"):
                work[name[:-3]] = ([f"{MEASURE}/print.js", "loops/prelude/console.js"], "__flush()", [f"loops/{name}"])
    work = {name: item for name, item in work.items() if not only or name in only}
    with open(out, "w", encoding="utf-8") as table:
        table.write("round\tconfig\tname\tstep\toutcome\tms\tcpu_ms\tpeak_mb\n")

        def one(number: int, name: str, config: str) -> None:
            state, cpu, peak, lines = execute(kind, command(kind, config, *work[name]))
            head = f"{number}\t{config}\t{name}\t"
            rows = [f"{head}process\t{state}\t\t{cpu * 1000:.0f}\t{peak}\n"]
            for line in lines:
                if line[0] == "RESULT" and len(line) >= 7:
                    cpu_ms = "" if line[6] == "-" else line[6]
                    rows.append(f"{head}{line[1]}\t{line[2]}\t{line[3]}\t{cpu_ms}\t\n")
                elif line[0] == "PRINT" and kind == "loops":
                    rows.append(f"{head}print\t{line[1]}\t\t\t\n")
            table.write("".join(rows))
            table.flush()

        for number in range(1, rounds + 1):
            with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
                for future in [pool.submit(one, number, name, config) for name in work for config in CONFIGS]:
                    future.result()
            with open("/proc/loadavg", encoding="utf-8") as handle:
                print(f"{kind}: round {number} of {rounds} done, load {handle.read().strip()}", flush=True)


if __name__ == "__main__":
    main()
