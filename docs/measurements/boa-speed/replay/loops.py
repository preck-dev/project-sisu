#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Small loops in the forms that the slow sites have (issue #2161), in counted instructions for each round.

Usage: loops.py OUT.tsv COUNTING NAME=PROGRAM[,ARGUMENT...]...

Each PROGRAM runs a script file and has console.log. COUNTING is one that prints Boa's opcodes (README.md), or `-`.
The processor's counters are read (perf_event_open, user mode), so nothing else on the machine disturbs the
instructions. The first loop, `nothing`, is taken off the others. Names and numbers in the loops are ours.
"""

import ctypes
import os
import re
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

LIBC = ctypes.CDLL(None, use_errno=True)
N = 800_000
LOOPS = {
    "nothing": "function run(n) { return 0; }",
    "plain": "function run(n) { let s = 1; for (let i = 0; i < n; i++) s = (s + i) & 65535; return s; }",
    # A function that picks an operator by its first value; the right case is the third or fourth on average.
    "operator by switch": "function by(w, a, b) { switch (w) { case 675456: return a % b; case 136025: return a + b; case 195220: return a & b;"
    " case 246637: return a * b; case 418854: return a < b; case 530841: return a >> b; case 185825: return a ^ b; case 312191: return a >= b;"
    " case 590040: return a | b; case 291378: return a << b; case 249170: return a > b; } }"
    " function run(n) { let s = 1; for (let i = 0; by(418854, i, n); i++) s = by(195220, by(136025, s, i), 65535); return s; }",
    # Functions of one operator, kept in variables of the function outside.
    "function of one operator": "const plus = function (a, b) { return a + b; }, less = function (a, b) { return a < b; },"
    " both = function (a, b) { return a & b; };"
    " function run(n) { let s = 1; for (let i = 0; less(i, n); i++) s = both(plus(s, i), 65535); return s; }",
    # An array of two values, made, taken apart by constants and dropped; and the same with two variables.
    "array of two": "function sub(a, b) { var k; return k = [b, a], k[1] - k[0]; }"
    " function run(n) { let s = 0; for (let i = 0; i < n; i++) s = sub(s, i) & 65535; return s; }",
    "two variables": "function sub(a, b) { var k, l; return k = b, l = a, l - k; }"
    " function run(n) { let s = 0; for (let i = 0; i < n; i++) s = sub(s, i) & 65535; return s; }",
    # Three reads a round of a property whose name is written in three ways.
    "key in backticks": "function run(n) { const o = { a: 1, b: 2, P: 3, R: 4, T: 5, C: 6 }; let s = 0;"
    " for (let i = 0; i < n; i++) s = s + o[`P`] + o[`R`] + o[`C`] | 0; return s; }",
    "key in quotes": "function run(n) { const o = { a: 1, b: 2, P: 3, R: 4, T: 5, C: 6 }; let s = 0;"
    " for (let i = 0; i < n; i++) s = s + o['P'] + o['R'] + o['C'] | 0; return s; }",
    "key after a dot": "function run(n) { const o = { a: 1, b: 2, P: 3, R: 4, T: 5, C: 6 }; let s = 0;"
    " for (let i = 0; i < n; i++) s = s + o.P + o.R + o.C | 0; return s; }",
    "text in backticks": "function run(n) { let s = 0, t; for (let i = 0; i < n; i++) { t = `PQR`; s = s + i | 0; } return s + t; }",
    "text in quotes": "function run(n) { let s = 0, t; for (let i = 0; i < n; i++) { t = 'PQR'; s = s + i | 0; } return s + t; }",
}


def counter(pid: int, what: int) -> int:
    flags = 1 | (1 << 1) | (1 << 5) | (1 << 6) | (1 << 12)  # disabled, inherit, no kernel or hypervisor, enable_on_exec
    attr = struct.pack("<IIQQQQQIIQQQQIiQIHH", 0, 112, what, 0, 0, 3, flags, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
    fd = LIBC.syscall(298, attr, pid, -1, -1, 8)
    if fd < 0:
        raise OSError(ctypes.get_errno(), os.strerror(ctypes.get_errno()))
    return fd


def counted(command: list[str]) -> tuple[float, float, str]:
    """Instructions, cycles and the last line of a program."""
    hold, go = os.pipe()
    out = tempfile.TemporaryFile()
    child = os.fork()
    if child == 0:
        os.read(hold, 1)
        os.dup2(out.fileno(), 1)
        os.dup2(os.open(os.devnull, os.O_WRONLY), 2)
        os.execv(command[0], command)
    fds = [counter(child, what) for what in (1, 0)]
    os.write(go, b"x")
    os.waitpid(child, 0)
    found = []
    for fd in fds:
        value, enabled, running = struct.unpack("<QQQ", os.read(fd, 24))
        found.append(value * enabled / max(running, 1))
        os.close(fd)
    os.close(hold)
    os.close(go)
    out.seek(0)
    return found[0], found[1], out.read().decode().strip().rsplit("\n", 1)[-1]


def main() -> None:
    programs = {name: rest.split(",") for name, rest in (a.split("=", 1) for a in sys.argv[3:])}
    lines = ["loop\tengine\topcodes a round\tinstructions a round\tcycles a round"]
    zero: dict[str, tuple[float, float, str]] = {}
    with tempfile.TemporaryDirectory() as folder:
        for loop, text in LOOPS.items():
            script = str(Path(folder, "loop.js"))
            Path(script).write_text(f"(function () {{\n'use strict';\n{text}\nconsole.log(run({N}));\n}})();\n")
            steps = ""
            if sys.argv[2] != "-":
                printed = subprocess.run([sys.argv[2], script], capture_output=True, text=True, check=True).stderr
                steps = f"{int(re.findall(r'OPCOUNT.*? all=([0-9]+)', printed)[-1]) / N:.1f}"
            values = set()
            for name, command in programs.items():
                runs = sorted(counted([*command, script]) for _ in range(5))
                middle = (runs[2][0], sorted(r[1] for r in runs)[2], runs[2][2])
                values.add(middle[2])
                base = zero.setdefault(name, middle)
                lines.append(
                    f"{loop}\t{name}\t{steps if name != 'v8' else ''}\t{(middle[0] - base[0]) / N:.0f}\t{(middle[1] - base[1]) / N:.0f}"
                )
                print(lines[-1], flush=True)
            assert len(values) == 1, f"{loop}: the engines give different values"
    Path(sys.argv[1]).write_text("\n".join(lines) + "\n")


main()
