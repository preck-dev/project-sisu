#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""counts.py ROUNDS OUT.tsv SCRIPT[,SCRIPT...]|all NAME=PROGRAM[,ARG...]...

Runs the programs in turns on kernels/SCRIPT.js and reads the processor's own counters (user mode): cycles, instructions,
missed branches, loads that could not take their data from a store. Each run is pinned to one core. The table is the
median of each script less that of `empty`, for each of the million rounds.
"""

import ctypes
import os
import pathlib
import statistics
import struct
import sys

HERE = pathlib.Path(__file__).parent
LIBC = ctypes.CDLL(None, use_errno=True)
EVENTS = {"cycles": (0, 0), "instructions": (0, 1), "branch-misses": (0, 5), "forward-failed": (4, 0x24 | 0x02 << 8)}


def counter(pid: int, kind: int, config: int) -> int:
    flags = 1 | 1 << 1 | 1 << 5 | 1 << 6 | 1 << 12  # disabled, inherit, no kernel, no hypervisor, on at exec
    attr = struct.pack("<IIQQQQQ", kind, 112, config, 0, 0, 0, flags).ljust(112, b"\0")
    fd = LIBC.syscall(298, attr, pid, -1, -1, 8)
    if fd < 0:
        raise OSError(ctypes.get_errno(), os.strerror(ctypes.get_errno()))
    return fd


def run(command: list[str], script: pathlib.Path, core: int) -> dict[str, int]:
    ready, go = os.pipe()
    pid = os.fork()
    if pid == 0:
        os.close(go)
        os.read(ready, 1)
        os.sched_setaffinity(0, {core})
        os.dup2(os.open("/dev/null", os.O_WRONLY), 1)
        os.execv(command[0], [*command, str(script)])
    os.close(ready)
    fds = {name: counter(pid, *event) for name, event in EVENTS.items()}
    os.write(go, b"x")
    os.close(go)
    _, status, _ = os.wait4(pid, 0)
    if status:
        sys.exit(f"{command} {script}: status {status}")
    result = {name: struct.unpack("<Q", os.read(fd, 8))[0] for name, fd in fds.items()}
    for fd in fds.values():
        os.close(fd)
    return result


def main() -> None:
    rounds, out, wanted = int(sys.argv[1]), sys.argv[2], sys.argv[3]
    programs = {name: command.split(",") for name, command in (word.split("=", 1) for word in sys.argv[4:])}
    core = int(os.environ.get("CORE", "15"))
    scripts = sorted(p.stem for p in (HERE / "kernels").glob("*.js")) if wanted == "all" else wanted.split(",")
    scripts = ["empty", *(s for s in scripts if s != "empty")]
    results = {}
    with open(out, "a", encoding="utf-8") as table:
        for number in range(rounds):
            for script in scripts:
                for name in list(programs)[:: 1 if number % 2 == 0 else -1]:
                    each = run(programs[name], HERE / "kernels" / f"{script}.js", core)
                    results.setdefault((script, name), []).append(each)
                    print(script, name, number, *each.values(), sep="\t", file=table, flush=True)
    middle = {key: {e: statistics.median(r[e] for r in each) / 1e6 for e in EVENTS} for key, each in results.items()}
    print(f"{'':14} " + " ".join(f"{name:>31}" for name in programs))
    print(f"{'':14} " + " ".join(f"{'cycles':>8}{'instr':>8}{'miss':>7}{'fwd':>7} " for _ in programs))
    for script in scripts:
        line = []
        for name in programs:
            less = {e: 0 for e in EVENTS} if script in ("empty", "fib") else middle["empty", name]
            v = {e: middle[script, name][e] - less[e] for e in EVENTS}
            line.append(
                f"{v['cycles']:8.1f}{v['instructions']:8.1f}{v['branch-misses']:7.2f}{v['forward-failed']:7.2f} "
            )
        print(f"{script:14} " + " ".join(line), flush=True)


main()
