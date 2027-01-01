#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""cycles_at.py KERNEL PROGRAM[,ARG...] OUT: samples of the processor's precise instruction sampling (AMD IBS, counted in
cycles) while kernels/KERNEL.js runs with 30 million rounds; OUT gets "address samples" lines, addresses of the file."""

import collections
import ctypes
import mmap
import os
import pathlib
import struct
import subprocess
import sys
import tempfile
import time

sys.argv, args = [sys.argv[0]], sys.argv[1:]
HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
source = (HERE / "steps.py").read_text().rsplit("\nmain()", 1)[0]
space = {"__file__": str(HERE / "steps.py"), "__name__": "steps"}
exec(compile(source, "steps.py", "exec"), space)  # noqa: S102

libc = ctypes.CDLL(None, use_errno=True)
kernel, command, out = args[0], args[1].split(","), args[2]
text = (
    (HERE / "kernels" / f"{kernel}.js")
    .read_text()
    .replace("run(1000000)", f"run({os.environ.get('ROUNDS', 30000000)})")
)
with tempfile.NamedTemporaryFile("w", suffix=".js", delete=False) as file:
    file.write(text)
child = subprocess.Popen([*command, file.name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
os.sched_setaffinity(child.pid, {15})
time.sleep(0.5)
base = space["load_base"](child.pid, os.path.realpath(command[0]))
kind = int(pathlib.Path("/sys/bus/event_source/devices/ibs_op/type").read_text())
# period 100,000 cycles, sample = address of the instruction
attr = struct.pack("<IIQQQQQ", kind, 112, 0, 100000, 1, 0, 0).ljust(112, b"\0")
fd = libc.syscall(298, attr, child.pid, -1, -1, 8)
if fd < 0:
    child.kill()
    sys.exit(os.strerror(ctypes.get_errno()))
size = 128 * 4096
ring = mmap.mmap(fd, size + 4096)
counts, tail = collections.Counter(), 0
while True:
    ended = child.poll() is not None
    head = struct.unpack_from("<Q", ring, 1024)[0]
    while tail < head:
        at = 4096 + tail % size
        what, _, length = struct.unpack("<IHH", ring[at : at + 8])
        if what == 9:
            counts[struct.unpack("<Q", ring[at + 8 : at + 16])[0] - base] += 1
        tail += length
    struct.pack_into("<Q", ring, 1032, tail)
    if ended:
        break
    time.sleep(0.01)
os.unlink(file.name)
pathlib.Path(out).write_text("".join(f"{a:x} {n}\n" for a, n in sorted(counts.items()) if 0 <= a < 1 << 40))
print(kernel, sum(counts.values()), "samples,", sum(n for a, n in counts.items() if 0 <= a < 1 << 40), "in the program")
