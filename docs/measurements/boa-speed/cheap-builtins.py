#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The instructions of one turn of small loops around built-ins and `instanceof` (issue #2382).

    python3 cheap-builtins.py NAME=PROGRAM [NAME=PROGRAM...]

PROGRAM runs one script file with `print`: an example of `boa_engine` built with the features of the
browser and without `trace` (see cheap-builtins.md). Needs valgrind. Each loop runs 2,000 and 6,000
turns; the difference of the instructions, divided by 4,000, is one turn. The row `empty` is the loop
itself. Prints a table with tabs.
"""

import pathlib
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

# name: (what comes before the loop, one turn of it)
LOOPS = {
    "empty": ("", "x = i;"),
    # Names that the built-ins know.
    "test": ('const re = /b+/; const s = "abbbc";', "x = re.test(s);"),
    "exec-global": ('const re = /b/g; const s = "abbbc";', "re.lastIndex = 0; x = re.exec(s);"),
    "replace": ('const re = /b/; const s = "abc";', 'x = s.replace(re, "d");'),
    "map": ("const a = [1];", "x = a.map(v => v);"),
    "resolve": ("const o = {a: 1};", "x = Promise.resolve(o);"),
    "iterate": (
        "const o = { [Symbol.iterator]() { let i = 0; return { next() { return { done: i > 7, value: i++ }; } }; } };",
        "x = Array.from(o);",
    ),
    # The flags of a regular expression.
    "flags": ("const re = /ab/gi;", "x = re.flags;"),
    "flags-none": ("const re = /ab/;", "x = re.flags;"),
    # An own property: the flags are read one by one, as before.
    "flags-own": ("const re = /ab/gi; re.x = 1;", "x = re.flags;"),
    # Array.from.
    "from-array": ("const a = [1, 2, 3, 4, 5, 6, 7, 8];", "x = Array.from(a);"),
    "from-array-map": ("const a = [1, 2, 3, 4, 5, 6, 7, 8]; const f = v => v;", "x = Array.from(a, f);"),
    "from-like": ("const a = {length: 8}; const f = (v, i) => i;", "x = Array.from(a, f);"),
    "from-set": ("const a = new Set([1, 2, 3, 4, 5, 6, 7, 8]);", "x = Array.from(a);"),
    "from-string": ('const a = "abcdefgh";', "x = Array.from(a);"),
    # Taking the arguments of a built-in off the stack.
    "args-0": ("const d = new Date(0);", "x = d.getTime();"),
    "args-1": ("const o = {};", "x = Object.getPrototypeOf(o);"),
    "args-2": ("const o = {a: 1};", "x = Object.is(o, o);"),
    "args-4": ("", "x = String.fromCharCode(65, 66, 67, 68);"),
    # instanceof.
    "io-class": ("class A {} const o = new A();", "x = o instanceof A;"),
    "io-derived": ("class A {} class B extends A {} class C extends B {} const o = new C();", "x = o instanceof A;"),
    "io-function": ("function F() {} const o = new F();", "x = o instanceof F;"),
    "io-builtin": ("const o = [];", "x = o instanceof Array;"),
    "io-false": ("function F() {} const o = {};", "x = o instanceof F;"),
    "io-primitive": ("function F() {}", "x = i instanceof F;"),
}


def instructions(program: str, script: str) -> int:
    run = subprocess.run(
        ["valgrind", "--tool=callgrind", "--callgrind-out-file=/dev/null", program, script],
        capture_output=True,
        text=True,
        timeout=900,
    )
    found = re.search(r"Collected : (\d+)", run.stderr)
    # A script that failed would be cheap: it prints the number of turns when it is through.
    if run.returncode or not found or not run.stdout.strip().isdigit():
        sys.exit(f"{program} {script}: {run.stdout[-500:]} {run.stderr[-2000:]}")
    return int(found.group(1))


def one_turn(folder: pathlib.Path, program: str, name: str, loop: tuple[str, str]) -> int:
    counts = []
    for turns in (2000, 6000):
        # A file of its own: the programs run side by side.
        script = folder / f"{name}-{turns}-{pathlib.Path(program).name}.js"
        script.write_text(
            "(function () { %s\nlet x;\nfunction run(n) { for (let i = 0; i < n; i++) { %s } return n; }\n"
            "print(run(%d)); })();\n" % (*loop, turns)
        )
        counts.append(instructions(program, str(script)))
    return (counts[1] - counts[0]) // 4000


def main() -> None:
    programs = dict(argument.split("=", 1) for argument in sys.argv[1:])
    if not programs:
        sys.exit(__doc__)
    with tempfile.TemporaryDirectory() as folder, ThreadPoolExecutor(4) as pool:
        folder = pathlib.Path(folder)
        rows = {
            (name, side): pool.submit(one_turn, folder, program, name, loop)
            for name, loop in LOOPS.items()
            for side, program in programs.items()
        }
        print("loop\t" + "\t".join(programs))
        for name in LOOPS:
            print(name + "\t" + "\t".join(str(rows[name, side].result()) for side in programs))


if __name__ == "__main__":
    main()
