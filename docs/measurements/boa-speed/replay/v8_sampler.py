#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Samples the script threads of a V8 that makes no machine code (--jitless).

V8's handlers and built-ins have no unwinding tables, so a sample is the place that runs and the words
of the stack above it that point into code. `--perf-basic-prof` gives the names of the handlers.

It takes 997 samples for each second of processor time.
"""

import mmap
import os
import struct
import threading
import time

import sampler

STACK = 4096


def perf_open(tid: int) -> int:
    kind = 1 | 2 | 4 | (1 << 12) | (1 << 13)  # IP, TID, TIME, REGS_USER, STACK_USER
    what = (1, 1, 997, (1 << 25) | (1 << 10))  # software, task clock, as a frequency, use_clockid
    attr = struct.pack(
        "<IIQQQQQIIQQQQIiQIHH",
        what[0],
        112,
        what[1],
        what[2],
        kind,
        0,
        what[3],
        1,
        0,
        0,
        0,
        0,
        sampler.REG_MASK,
        STACK,
        1,
        0,
        0,
        0,
        0,
    )
    fd = sampler.LIBC.syscall(sampler.SYS_PERF_EVENT_OPEN, attr, tid, -1, -1, 8)
    if fd < 0:
        raise OSError(sampler.ctypes.get_errno(), os.strerror(sampler.ctypes.get_errno()))
    return fd


class Ring(sampler.Ring):
    def __init__(self, tid: int) -> None:
        self.fd = perf_open(tid)
        self.map = mmap.mmap(self.fd, (1 + sampler.RING_PAGES) * sampler.PAGE)
        self.size = sampler.RING_PAGES * sampler.PAGE
        self.lost = 0


class Sampler(threading.Thread):
    """Follows the main thread and the workers of every renderer below `root`."""

    def __init__(self, root: int) -> None:
        super().__init__(daemon=True)
        self.root = root
        self.done = threading.Event()
        self.rings: dict[int, tuple[Ring, int, str]] = {}
        self.samples: list[tuple[int, int, str, list[int]]] = []  # pid, tid, name, addresses
        self.code: dict[int, tuple[int, int, int]] = {}  # pid: start and end of the program's code, start of its file
        self.lost = 0

    def look(self) -> None:
        for pid in sampler.children(self.root):
            try:
                with open(f"/proc/{pid}/cmdline", "rb") as handle:
                    if b"--type=renderer" not in handle.read():
                        continue
                if pid not in self.code:
                    base = None
                    with open(f"/proc/{pid}/maps", encoding="utf-8") as handle:
                        for line in handle:
                            words = line.split()
                            if words[-1].endswith("/chromium"):
                                low, high = (int(v, 16) for v in words[0].split("-"))
                                base = low if base is None else base
                                if "x" in words[1]:
                                    self.code[pid] = (low, high, base)
                for task in os.listdir(f"/proc/{pid}/task"):
                    tid = int(task)
                    if tid not in self.rings:
                        with open(f"/proc/{pid}/task/{task}/comm", encoding="utf-8") as handle:
                            name = handle.read().strip()
                        if tid == pid or name.startswith("DedicatedWorker"):
                            self.rings[tid] = (Ring(tid), pid, name)
            except OSError:
                continue

    def drain(self) -> None:
        for tid, (ring, pid, name) in list(self.rings.items()):
            low, high, _ = self.code.get(pid, (0, 0, 0))
            for _, body in ring.records():
                if not struct.unpack_from("<Q", body, 24)[0]:
                    continue
                ip = struct.unpack_from("<Q", body)[0]
                at = 32 + 8 * len(sampler.PERF_REGS)
                size = struct.unpack_from("<Q", body, at)[0]
                used = struct.unpack_from("<Q", body, at + 8 + size)[0] if size else 0
                words = struct.unpack_from(f"<{used // 8}Q", body, at + 8)
                self.samples.append((pid, tid, name, [ip, *[w for w in words if low <= w < high][:48]]))

    def run(self) -> None:
        looked = 0.0
        while not self.done.is_set():
            if time.monotonic() - looked > 0.03:
                self.look()
                looked = time.monotonic()
            self.drain()
            time.sleep(0.02)
        self.drain()
        for ring, _, _ in self.rings.values():
            self.lost += ring.lost
            ring.close()

    def stop(self) -> None:
        self.done.set()
        self.join()
