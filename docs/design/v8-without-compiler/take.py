#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Runs the recorded scripts of the sites with `steps.so` in every program, in turns.

Usage: take.py OUT_DIR ROUNDS JOBS SAMPLE_US|0 CONFIG[,CONFIG...] [POSITION,...]

It runs in the lab folder of docs/design/v8-blood/README.md, inside its jail. For each run it leaves
OUT_DIR/<config>-<position>-<round>.steps, .maps and .txt (what the program printed).
"""

import collections
import concurrent.futures
import csv
import os
import subprocess
import sys

MEASURE = "docs/measurements/boa-vs-spidermonkey"
V8 = ["d8/d8", "--ignore-unhandled-promises", "--jitless"]
FLAGS = {
    "v8": [],
    "v8-one-thread": ["--single-threaded"],
    "v8-all-at-once": ["--no-lazy"],
    "v8-no-caches": ["--no-use-ic"],
    "v8-no-text-cache": ["--no-compilation-cache"],
    "v8-feedback-at-once": ["--no-lazy-feedback-allocation"],
    "v8-plain-bytecode": [
        "--no-ignition-reo",
        "--no-ignition-elide-noneffectful-bytecodes",
        "--no-ignition-elide-redundant-tdz-checks",
        "--no-ignition-share-named-property-feedback",
        "--no-ignition-filter-expression-positions",
    ],
    "v8-positions-at-once": ["--no-enable-lazy-source-positions"],
    "v8-young-1": ["--min-semi-space-size=1", "--max-semi-space-size=1"],
    "v8-young-64": ["--min-semi-space-size=64", "--max-semi-space-size=64"],
}
PROGRAMS = {name: [*V8, *flags, "drive.js", "--"] for name, flags in FLAGS.items()}
PROGRAMS |= {
    "boa": ["bin/pjm-pgo"],
    "boa-samples": ["bin/pjm-samples"],
}
PROGRAMS |= {name: [f"bin/pjm-{name}"] for name in ("t-base", "t-names", "t-walks", "t-lists", "t-nodes", "t-four")}


def sites() -> dict[str, tuple[list[str], list[str]]]:
    with open("docs/measurements/compatibility-target-sites.csv", encoding="utf-8") as handle:
        names = {row["position"].zfill(3): row["site"] for row in csv.DictReader(handle)}
    steps: dict[str, list[str]] = collections.defaultdict(list)
    with open("docs/measurements/boa-speed/frozen.tsv", encoding="utf-8") as handle:
        for row in csv.DictReader(handle, delimiter="\t"):
            stopped = row["boa"] == row["sm-nojit"] == row["sm-jit"] == "aborted"
            if row["step"] != "after" and not stopped:
                steps[row["position"]].append(f"rec/scripts/{row['position']}/{row['step']}")
    work = {}
    for position, files in steps.items():
        site = f"rec/scripts/{position}/site.js"
        with open(site, "w", encoding="utf-8") as handle:
            handle.write(f"globalThis.__site = 'https://{names[position]}/';\n")
        work[position] = ([site, f"{MEASURE}/shim.js"], files)
    work.pop("090", None)  # it runs without end on V8
    return work


def main() -> None:
    out, rounds, jobs, period = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    configs = sys.argv[5].split(",")
    only = sys.argv[6].split(",") if len(sys.argv) > 6 else []
    os.makedirs(out, exist_ok=True)
    work = {name: item for name, item in sites().items() if not only or name in only}

    def one(config: str, position: str, number: int) -> str:
        program, (preludes, files) = PROGRAMS[config], work[position]
        if program[-1] == "--":
            command = [*program, *preludes, "--after", "__drain()", "--", *files]
        else:
            command = [*program, *(a for p in preludes for a in ("--prelude", p)), "--after", "__drain()", *files]
        base = f"{out}/{config}-{position}-{number}"
        env = {**os.environ, "LD_PRELOAD": os.path.abspath("steps.so"), "STEPS_OUT": f"{base}.steps"}
        if period != "0":
            env["STEPS_US"] = period
        with open(f"{base}.txt", "wb") as text:
            try:
                code = subprocess.run(command, env=env, stdout=text, stderr=subprocess.STDOUT, timeout=240).returncode
            except subprocess.TimeoutExpired:
                code = -1
        return "" if code == 0 else f"{config} {position} round {number}: exit {code}"

    for number in range(1, rounds + 1):
        with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
            order = configs[number % len(configs) :] + configs[: number % len(configs)]
            for future in [pool.submit(one, c, position, number) for position in work for c in order]:
                if fault := future.result():
                    print(fault, flush=True)
        with open("/proc/loadavg", encoding="utf-8") as handle:
            print(f"round {number} of {rounds} done, load {handle.read().strip()}", flush=True)


if __name__ == "__main__":
    main()
