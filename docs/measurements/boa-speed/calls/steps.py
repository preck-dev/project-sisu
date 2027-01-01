#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""steps.py KERNEL ROUNDS PROGRAM[,ARG...] [--lines]

Runs kernels/KERNEL.js with its loop made endless, runs the main thread one instruction at a time for a while, finds
the round of the loop by the address that comes back, and prints for one round (mean over ROUNDS) the instructions by
function; with --lines the order of the functions in one round. ADDRESSES=FILE in the
environment keeps the addresses of all ROUNDS for steps_table.py. Root (ptrace), nothing to install.
"""

import bisect
import collections
import ctypes
import os
import pathlib
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).parent
libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.restype = ctypes.c_long
libc.ptrace.argtypes = [ctypes.c_long, ctypes.c_long, ctypes.c_void_p, ctypes.c_void_p]
SEIZE, INTERRUPT, SINGLESTEP, GETREGS, DETACH, WALL = 0x4206, 0x4207, 9, 12, 17, 0x40000000


def symbols(program: str) -> list:
    lines = subprocess.run(["nm", "-C", "-n", "--defined-only", program], capture_output=True, text=True).stdout
    table = []
    for line in lines.splitlines():
        address, kind, name = line.split(" ", 2)
        if kind in "tTwW":
            table.append((int(address, 16), name))
    return table


def load_base(pid: int, program: str) -> int:
    """What to take off an address of the running program to get one of the file."""
    with open(f"/proc/{pid}/maps") as maps:
        for line in maps:
            if line.rstrip().endswith(program):
                start = int(line.split("-")[0], 16)
                break
    header = subprocess.run(["readelf", "-hW", program], capture_output=True, text=True).stdout
    return start if "DYN (" in header else 0


def trace(command: list[str], script: str, steps: int) -> list:
    child = subprocess.Popen([*command, script], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(2.0)
    base = load_base(child.pid, os.path.realpath(command[0]))
    regs = (ctypes.c_ulonglong * 27)()
    addresses = []
    if libc.ptrace(SEIZE, child.pid, None, None) < 0:
        sys.exit("no ptrace")
    libc.ptrace(INTERRUPT, child.pid, None, None)
    os.waitpid(child.pid, WALL)
    for _ in range(steps):
        libc.ptrace(GETREGS, child.pid, None, ctypes.byref(regs))
        addresses.append(regs[16] - base)
        libc.ptrace(SINGLESTEP, child.pid, None, None)
        os.waitpid(child.pid, WALL)
    libc.ptrace(DETACH, child.pid, None, None)
    child.kill()
    child.wait()
    return addresses


def one_round(addresses: list, rounds: int) -> list:
    """The addresses of `rounds` rounds: from the rarest address that comes back at an even distance."""
    count = collections.Counter(addresses)
    for address, _ in sorted(count.items(), key=lambda item: item[1]):
        places = [i for i, a in enumerate(addresses) if a == address]
        if len(places) >= rounds + 1:
            lengths = {b - a for a, b in zip(places, places[1:])}
            if max(lengths) < 1.2 * min(lengths):
                return addresses[places[0] : places[rounds]]
    sys.exit("no round found: more steps are needed")


def main() -> None:
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    kernel, rounds, command = args[0], int(args[1]), args[2].split(",")
    text = (HERE / "kernels" / f"{kernel}.js").read_text().replace("run(1000000)", "run(1e12)")
    with tempfile.NamedTemporaryFile("w", suffix=".js", delete=False) as file:
        file.write(text)
    addresses = one_round(trace(command, file.name, 1200 * (rounds + 3)), rounds)
    os.unlink(file.name)
    table = symbols(os.path.realpath(command[0]))
    starts = [a for a, _ in table]
    names = [table[max(bisect.bisect_right(starts, a) - 1, 0)][1] for a in addresses]
    print(f"{kernel}: {len(addresses) / rounds:.1f} instructions a round")
    if out := os.environ.get("ADDRESSES"):
        pathlib.Path(out).write_text("\n".join(f"{a:x}" for a in addresses))
    if "--lines" in sys.argv:
        last, run = None, 0
        for name in names[: len(names) // rounds]:
            if name != last:
                if last:
                    print(f"{run:5} {last[:110]}")
                last, run = name, 0
            run += 1
        print(f"{run:5} {last[:110]}")
        return
    for name, number in collections.Counter(names).most_common(40):
        print(f"{number / rounds:8.1f} {name[:120]}")


main()
