#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Cycles and instructions of the script threads over whole visits, programs in turns.

Usage: whole_visits.py RECORDING OUT.jsonl BASE=PROGRAM NEW=PROGRAM [BASE2=PROGRAM NEW2=PROGRAM]
       whole_visits.py --report OUT.jsonl

Each visit is one of counted_visit.py, which ends when the browser is idle. A count that stops some seconds
after the load measures the clock, not the work, where a page keeps its script thread busy for longer.

Programs are compared in pairs, in the order given; their names must differ. Every other round runs them in
the opposite order. A round that began or ended with a load above MAXLOAD is done again. OUT.jsonl keeps the
finished rounds: the script can be broken off and started again. With the environment:

ROUNDS (5), MAXLOAD (6), HOURS (6, then it gives up), ARGUMENTS (for every program, such as "--pref=NAME"),
WRAP (a command that each round runs under, such as a lock when others measure on the same machine),
REPLAY_NAME (see replay_proxy.py).
"""

import json
import os
import shlex
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

VISIT = Path(__file__).resolve().with_name("counted_visit.py")
ROUNDS = int(os.environ.get("ROUNDS", "5"))
MAXLOAD = float(os.environ.get("MAXLOAD", "6"))
HOURS = float(os.environ.get("HOURS", "6"))
BUSY = 3  # the exit code of a round that the load spoiled


def stop(number: int, _frame: object) -> None:
    sys.exit(128 + number)


def tree(pid: int) -> list[int]:
    found = [pid]
    for task in Path(f"/proc/{pid}/task").glob("*/children"):
        try:
            for child in task.read_text().split():
                found += tree(int(child))
        except OSError:
            pass
    return found


def end(process: subprocess.Popen) -> None:
    """Kills a process and all below it: counted_visit.py gives the browser a session of its own."""
    for pid in tree(process.pid):
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    process.wait()


def one_round(recording: str, number: int, programs: list[str]) -> None:
    """Prints one row for each program."""
    start = os.getloadavg()[0]
    if start > MAXLOAD:
        sys.exit(BUSY)
    rows = []
    for program in programs[:: -1 if number % 2 else 1]:
        name, path = program.split("=", 1)
        with tempfile.TemporaryDirectory(prefix="whole-") as scratch:
            copy = Path(scratch) / "recording"
            shutil.copytree(recording, copy, ignore=shutil.ignore_patterns("served.txt", "missing.txt"))
            url = json.loads(sorted(copy.glob("*.json"))[0].read_text())["url"]
            out = Path(scratch) / "out.json"
            command = [sys.executable, str(VISIT), "replay", str(copy), url, str(out), path]
            command += shlex.split(os.environ.get("ARGUMENTS", ""))
            # A session of its own: a break-off must reach only this process, which then ends the visit and its browser.
            env = dict(os.environ, TMPDIR=scratch)
            visit = subprocess.Popen(command, stdout=sys.stderr, env=env, start_new_session=True)
            try:
                if visit.wait():
                    sys.exit(f"{name}: the visit failed")
            finally:
                if visit.poll() is None:
                    end(visit)
            result = json.loads(out.read_text())
            scripts = [t for t in result["threads"] if t["name"].startswith("Script")]
            rows.append(
                {
                    "round": number,
                    "program": name,
                    "cycles": sum(t["cycles"] for t in scripts),
                    "instructions": sum(t["instructions"] for t in scripts),
                    "served": len((copy / "served.txt").read_text().splitlines()),
                    "end": result["series"][-1][0],
                }
            )
    finish = os.getloadavg()[0]
    if finish > MAXLOAD:
        sys.exit(BUSY)
    for row in rows:
        print(json.dumps(dict(row, load=[start, finish])))


def read(out: Path) -> list[dict]:
    return [json.loads(line) for line in out.read_text().splitlines()] if out.exists() else []


def report(out: Path) -> None:
    rows = read(out)
    have = {(r["program"], r["round"]): r for r in rows}
    # The first round that was written holds the programs in the order given.
    names = [r["program"] for r in rows if r["round"] == rows[0]["round"]] if rows else []
    for base, new in zip(names[::2], names[1::2]):
        both = [(have[base, n], have[new, n]) for n in sorted({r["round"] for r in rows})]
        print(f"{base} against {new}: {len(both)} rounds")
        for what in ["cycles", "instructions"]:
            rises = [(b[what] / a[what] - 1) * 100 for a, b in both]
            medians = [statistics.median(two[side][what] for two in both) / 1e9 for side in (0, 1)]
            print(
                f"  {what}: {medians[0]:.2f} G, {medians[1]:.2f} G; per round (%): "
                f"{' '.join(f'{x:+.1f}' for x in rises)}; median {statistics.median(rises):+.1f}"
            )
        print(
            f"  served {sorted({r['served'] for two in both for r in two})}, "
            f"longest visit {max(r['end'] for two in both for r in two):.0f} s (120 = cut off)"
        )


def main() -> None:
    for number in [signal.SIGTERM, signal.SIGINT, signal.SIGHUP]:
        signal.signal(number, stop)
    if sys.argv[1] == "--report":
        return report(Path(sys.argv[2]))
    if sys.argv[1] == "--round":
        return one_round(sys.argv[2], int(sys.argv[3]), sys.argv[4:])
    recording, out, programs = sys.argv[1], Path(sys.argv[2]), sys.argv[3:]
    if len(programs) < 2 or len(programs) % 2 or len({p.split("=")[0] for p in programs}) != len(programs):
        sys.exit(__doc__)
    deadline = time.time() + HOURS * 3600
    while time.time() < deadline:
        done = {r["round"] for r in read(out)}
        left = [n for n in range(ROUNDS) if n not in done]
        if not left:
            break
        if os.getloadavg()[0] > MAXLOAD:
            time.sleep(20)
            continue
        command = [*shlex.split(os.environ.get("WRAP", "")), sys.executable, __file__, "--round", recording]
        child = subprocess.Popen(
            [*command, str(left[0]), *programs], stdout=subprocess.PIPE, text=True, start_new_session=True
        )
        try:
            printed, _ = child.communicate()
        finally:
            if child.poll() is None:  # broken off: the round ends its own browser first
                os.killpg(child.pid, signal.SIGTERM)
                child.wait()
        if child.returncode == 0:
            with out.open("a") as file:
                file.write(printed)
            print(time.strftime("%H:%M"), "round", left[0] + 1, "done", flush=True)
        elif child.returncode == BUSY:
            print(time.strftime("%H:%M"), f"load above {MAXLOAD}, again", flush=True)
            time.sleep(20)
        else:
            sys.exit(child.returncode)
    report(out)


main()
