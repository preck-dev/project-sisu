#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Name the frames of a trace that a process wrote without names (issue #2005).

A process under the lockdown may not open its own program, so its trace says where each frame is:
`servoshell+0x1a2b3c`. This reads the log and writes it again with the functions' names.

    etc/crash_names.py log.txt target/debug/servoshell [more programs or libraries]

Give the same build that wrote the log; on Windows with its `.pdb` where it was built. It needs
`llvm-symbolizer` (any system) or `addr2line` (Linux) on the path.

An address in a trace is mostly the one after a call, so the name is that of the byte before it.
Where the address itself belongs to another function (a fault at a function's first
instruction), both are written.
"""

import os
import re
import shutil
import subprocess
import sys

FRAME = re.compile(r"^(?:.*?\s)?\d+: (?P<file>[^:]+?)\+0x(?P<offset>[0-9a-f]+)\s*$")


def names(program, offsets):
    """The functions at each of `offsets` of `program`, as one text for each."""
    addresses = [hex(offset) for offset in offsets]
    # Both tools write UTF-8, whatever the system's code page is.
    text = {"check": True, "capture_output": True, "encoding": "utf-8", "errors": "replace"}
    symbolizer = shutil.which("llvm-symbolizer")
    if symbolizer:
        command = [symbolizer, "--obj=" + program, "--relative-address", "--demangle"]
        output = subprocess.run(command + addresses, **text)
        blocks = [block.splitlines() for block in output.stdout.strip().split("\n\n")]
    else:
        command = ["addr2line", "-a", "-f", "-i", "-C", "-e", program]
        output = subprocess.run(command + addresses, **text)
        blocks = []
        for line in output.stdout.splitlines():
            if line.startswith("0x"):
                blocks.append([])
            else:
                blocks[-1].append(line)
    # A block holds a function and its place in the source, for each function inlined there.
    return [" <- ".join(line for at, line in enumerate(block) if at % 2 == 0) for block in blocks]


def read_lines(path):
    """The lines of a log. `>` of Windows PowerShell 5.1 writes UTF-16 with a byte order mark."""
    with open(path, "rb") as log:
        data = log.read()
    encoding = "utf-16" if data.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8-sig"
    return data.decode(encoding, errors="replace").splitlines()


def name_frames(lines, programs):
    """`lines` with the frames in one of `programs` named, and how many those were."""
    by_name = {os.path.basename(program).lower(): program for program in programs}
    frames = []
    wanted = {}
    for line in lines:
        match = FRAME.match(line)
        program = match and by_name.get(match["file"].lower())
        offset = int(match["offset"], 16) if program else None
        frames.append((line, program, offset))
        if program:
            wanted.setdefault(program, set()).update((offset - 1, offset))
    found = {}
    for program, offsets in wanted.items():
        offsets = sorted(offsets)
        for offset, name in zip(offsets, names(program, offsets), strict=True):
            found[program, offset] = name
    result = []
    for line, program, offset in frames:
        if program:
            name, at = found[program, offset - 1], found[program, offset]
            if at != name:
                name += f" (or, if it faulted there: {at})"
            line = f"{line.rstrip()}  {name}"
        result.append(line)
    return result, sum(1 for _, program, _ in frames if program)


def main(arguments):
    if len(arguments) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    lines, count = name_frames(read_lines(arguments[0]), arguments[1:])
    # Redirected output on Windows has a code page that cannot hold every character of a log.
    sys.stdout.reconfigure(encoding="utf-8")
    print("\n".join(lines))
    if not count:
        programs = ", ".join(os.path.basename(program) for program in arguments[1:])
        print(f"crash_names: no frame in {arguments[0]} belongs to {programs}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
