# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Samples the script threads of a process tree with the kernel's perf events, and unwinds the stacks
with the tables that every program carries for exceptions. Needs root (or perf_event_paranoid <= 0) and
nothing installed.

A sample is taken for each PERIOD of processor time that a thread used, so the counts are processor time.
"""

import bisect
import ctypes
import mmap
import os
import platform
import struct
import threading
import time
from array import array
from collections.abc import Iterator

HZ = 199
STACK = 56 * 1024
RING_PAGES = 1024
PAGE = mmap.PAGESIZE
LIBC = ctypes.CDLL(None, use_errno=True)
assert platform.machine() == "x86_64"
SYS_PERF_EVENT_OPEN = 298
SAMPLE_TYPE = 1 | 2 | 4 | (1 << 12) | (1 << 13)  # IP, TID, TIME, REGS_USER, STACK_USER
# perf's numbers: BX 1, BP 6, SP 7, IP 8, R12-R15 20-23; beside them the numbers of DWARF.
PERF_REGS = [(1, 3), (6, 6), (7, 7), (8, 16), (20, 12), (21, 13), (22, 14), (23, 15)]
REG_MASK = sum(1 << number for number, _ in PERF_REGS)


def perf_open(tid: int) -> int:
    flags = (1 << 10) | (1 << 25)  # freq, use_clockid
    attr = struct.pack(
        "<IIQQQQQIIQQQQIiQIHH", 1, 112, 1, HZ, SAMPLE_TYPE, 0, flags, 1, 0, 0, 0, 0, REG_MASK, STACK, 1, 0, 0, 0, 0
    )
    fd = LIBC.syscall(SYS_PERF_EVENT_OPEN, attr, tid, -1, -1, 8)
    if fd < 0:
        raise OSError(ctypes.get_errno(), os.strerror(ctypes.get_errno()))
    return fd


def uleb(data: bytes, at: int) -> tuple[int, int]:
    value = shift = 0
    while True:
        byte = data[at]
        at += 1
        value |= (byte & 0x7F) << shift
        shift += 7
        if not byte & 0x80:
            return value, at


def sleb(data: bytes, at: int) -> tuple[int, int]:
    value = shift = 0
    while True:
        byte = data[at]
        at += 1
        value |= (byte & 0x7F) << shift
        shift += 7
        if not byte & 0x80:
            return (value - (1 << shift) if byte & 0x40 else value), at


class Elf:
    """One program or library: its segments, and for an address how to find the caller's frame."""

    def __init__(self, path: str) -> None:
        self.path = path
        with open(path, "rb") as handle:
            self.data = mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ)
        data = self.data
        phoff, shoff = struct.unpack_from("<QQ", data, 32)
        phentsize, phnum = struct.unpack_from("<HH", data, 54)
        self.loads = []
        header = None
        for i in range(phnum):
            kind, _, offset, vaddr, _, filesz, _, _ = struct.unpack_from("<IIQQQQQQ", data, phoff + i * phentsize)
            if kind == 1:
                self.loads.append((offset, filesz, vaddr))
            elif kind == 0x6474E550:
                header = (offset, vaddr)
        self.starts: array = array("i")
        self.fdes: array = array("i")
        self.header_vaddr = 0
        if header:
            offset, vaddr = header
            _, eh_enc, count_enc, table_enc = data[offset : offset + 4]
            if (eh_enc, count_enc, table_enc) == (0x1B, 0x03, 0x3B):
                count = struct.unpack_from("<I", data, offset + 8)[0]
                both = array("i")
                both.frombytes(data[offset + 12 : offset + 12 + count * 8])
                self.starts, self.fdes = both[::2], both[1::2]
                self.header_vaddr = vaddr
        self.rules: dict[int, tuple | None] = {}
        self.cies: dict[int, tuple] = {}

    def vaddr_of_offset(self, offset: int) -> int | None:
        for start, size, vaddr in self.loads:
            if start <= offset < start + size:
                return offset - start + vaddr
        return None

    def offset_of_vaddr(self, address: int) -> int:
        for start, size, vaddr in self.loads:
            if vaddr <= address < vaddr + size:
                return address - vaddr + start
        raise ValueError(address)

    def rule(self, pc: int) -> tuple | None:
        """(register, offset) of the caller's frame, and where registers are saved below it."""
        if pc not in self.rules:
            try:
                self.rules[pc] = self.compute(pc)
            except (ValueError, IndexError, struct.error, KeyError):
                self.rules[pc] = None
        return self.rules[pc]

    def compute(self, pc: int) -> tuple | None:
        index = bisect.bisect_right(self.starts, pc - self.header_vaddr) - 1
        if index < 0:
            return None
        fde_vaddr = self.fdes[index] + self.header_vaddr
        data, at = self.data, self.offset_of_vaddr(fde_vaddr)
        length, back = struct.unpack_from("<II", data, at)
        end = at + 4 + length
        cie = self.cie(at + 4 - back)
        begin, size = struct.unpack_from("<iI", data, at + 8)
        begin += fde_vaddr + 8
        if not begin <= pc < begin + size:
            return None
        skip, body = uleb(data, at + 16)
        code_align, data_align, start, stop = cie
        state: dict = {"cfa": None, "saved": {}}
        self.run(start, stop, state, 0, 1 << 62, code_align, data_align, {})
        self.run(body + skip, end, state, begin, pc, code_align, data_align, dict(state["saved"]))
        return (*state["cfa"], tuple(state["saved"].items())) if state["cfa"] else None

    def cie(self, at: int) -> tuple:
        if at not in self.cies:
            data = self.data
            end = at + 4 + struct.unpack_from("<I", data, at)[0]
            text_end = data.find(b"\0", at + 9)
            augmentation = data[at + 9 : text_end]
            code_align, p = uleb(data, text_end + 1)
            data_align, p = sleb(data, p)
            _, p = uleb(data, p)
            if augmentation.startswith(b"z"):
                size, p = uleb(data, p)
                p += size
            self.cies[at] = (code_align, data_align, p, end)
        return self.cies[at]

    def run(self, at: int, end: int, state: dict, loc: int, pc: int, code: int, factor: int, initial: dict) -> None:
        data = self.data
        stack = []
        while at < end:
            op = data[at]
            at += 1
            high, low = op & 0xC0, op & 0x3F
            if high == 0x40:
                loc += low * code
            elif high == 0x80:
                offset, at = uleb(data, at)
                state["saved"][low] = offset * factor
            elif high == 0xC0:
                state["saved"].pop(low, None)
                if low in initial:
                    state["saved"][low] = initial[low]
            elif op == 0:
                pass
            elif op == 0x02:
                loc += data[at] * code
                at += 1
            elif op == 0x03:
                loc += struct.unpack_from("<H", data, at)[0] * code
                at += 2
            elif op == 0x04:
                loc += struct.unpack_from("<I", data, at)[0] * code
                at += 4
            elif op == 0x0A:
                stack.append((state["cfa"], dict(state["saved"])))
            elif op == 0x0B:
                state["cfa"], state["saved"] = stack.pop()
            elif op == 0x0C:
                register, at = uleb(data, at)
                offset, at = uleb(data, at)
                state["cfa"] = (register, offset)
            elif op == 0x0D:
                register, at = uleb(data, at)
                state["cfa"] = (register, state["cfa"][1])
            elif op == 0x0E:
                offset, at = uleb(data, at)
                state["cfa"] = (state["cfa"][0], offset)
            elif op == 0x2E:
                _, at = uleb(data, at)
            elif op in (0x07, 0x08):
                register, at = uleb(data, at)
                state["saved"].pop(register, None)
            else:
                raise ValueError(f"DW_CFA {op:#x}")  # expressions: only in the PLT and in libc's assembler
            if loc > pc:
                return


class Space:
    """The programs and libraries that a process has mapped."""

    elfs: dict[str, Elf] = {}

    def __init__(self, pid: int) -> None:
        self.pid = pid
        self.read()

    def read(self) -> None:
        self.maps = []
        with open(f"/proc/{self.pid}/maps", encoding="utf-8") as handle:
            for line in handle:
                words = line.split(maxsplit=5)
                if "x" in words[1] and len(words) == 6 and words[5].startswith("/"):
                    low, high = (int(value, 16) for value in words[0].split("-"))
                    self.maps.append((low, high, int(words[2], 16), words[5].strip()))
        self.maps.sort()
        self.lows = [entry[0] for entry in self.maps]
        self.read_at = time.monotonic()

    def find(self, address: int) -> tuple[Elf, int] | None:
        index = bisect.bisect_right(self.lows, address) - 1
        if index < 0 or address >= self.maps[index][1]:
            return None
        low, _, offset, path = self.maps[index]
        if path not in Space.elfs:
            try:
                Space.elfs[path] = Elf(path)
            except (OSError, ValueError):
                return None
        elf = Space.elfs[path]
        vaddr = elf.vaddr_of_offset(address - low + offset)
        return (elf, vaddr) if vaddr is not None else None


def unwind(space: Space, registers: dict[int, int], stack: bytes) -> list[tuple[str, int]]:
    """The addresses in the programs, innermost first."""
    frames = []
    bottom = registers[7]
    limit = len(stack) - 8
    pc = registers[16]
    first = True
    while len(frames) < 600:
        found = space.find(pc if first else pc - 1)
        if not found:
            break
        elf, vaddr = found
        frames.append((elf.path, vaddr))
        rule = elf.rule(vaddr)
        if rule is None:
            if not first:
                break
            register, offset, saved = 7, 8, ((16, -8),)  # a leaf without a table: a call has just been made
        else:
            register, offset, saved = rule
        first = False
        if register not in registers:
            break
        cfa = registers[register] + offset
        after = dict(registers)
        after.pop(16)
        for number, where in saved:
            at = cfa + where - bottom
            if 0 <= at <= limit:
                after[number] = int.from_bytes(stack[at : at + 8], "little")
            else:
                after.pop(number, None)
        if not after.get(16) or cfa <= registers[7]:
            break
        after[7] = cfa
        registers = after
        pc = registers[16]
    return frames


class Ring:
    def __init__(self, tid: int) -> None:
        self.fd = perf_open(tid)
        self.map = mmap.mmap(self.fd, (1 + RING_PAGES) * PAGE)
        self.size = RING_PAGES * PAGE
        self.lost = 0

    def records(self) -> Iterator[tuple[int, bytes]]:
        head = struct.unpack_from("<Q", self.map, 1024)[0]
        tail = struct.unpack_from("<Q", self.map, 1032)[0]
        while tail < head:
            at = tail % self.size
            kind, misc, size = struct.unpack("<IHH", self.piece(at, 8))
            body = self.piece((at + 8) % self.size, size - 8)
            tail += size
            struct.pack_into("<Q", self.map, 1032, tail)
            if kind == 9:
                yield misc, body
            elif kind == 2:
                self.lost += struct.unpack_from("<QQ", body)[1]

    def piece(self, at: int, size: int) -> bytes:
        if at + size <= self.size:
            return self.map[PAGE + at : PAGE + at + size]
        first = self.size - at
        return self.map[PAGE + at : PAGE + self.size] + self.map[PAGE : PAGE + size - first]

    def close(self) -> None:
        self.map.close()
        os.close(self.fd)


def children(root: int) -> list[int]:
    found, queue = [], [root]
    while queue:
        pid = queue.pop()
        found.append(pid)
        try:
            for task in os.listdir(f"/proc/{pid}/task"):
                with open(f"/proc/{pid}/task/{task}/children", encoding="utf-8") as handle:
                    queue += [int(value) for value in handle.read().split()]
        except OSError:
            pass
    return found


class Sampler(threading.Thread):
    """Follows every thread below `root` whose name starts with one of `names`."""

    def __init__(self, root: int, names: tuple[str, ...]) -> None:
        super().__init__(daemon=True)
        self.root, self.names = root, names
        self.done = threading.Event()
        self.rings: dict[int, tuple[Ring, Space, str]] = {}
        self.samples: list[tuple[float, int, str, bool, list]] = []
        self.cpu: dict[tuple[int, int], tuple[str, float]] = {}  # every thread's name and seconds
        self.lost = 0
        self.error = ""

    def look(self) -> None:
        for pid in children(self.root):
            try:
                tasks = os.listdir(f"/proc/{pid}/task")
            except OSError:
                continue
            for task in tasks:
                tid = int(task)
                try:
                    with open(f"/proc/{pid}/task/{task}/stat", encoding="utf-8") as handle:
                        text = handle.read()
                    name = text[text.index("(") + 1 : text.rindex(")")]
                    words = text[text.rindex(")") + 2 :].split()
                    self.cpu[(pid, tid)] = (name, (int(words[11]) + int(words[12])) / os.sysconf("SC_CLK_TCK"))
                    if tid not in self.rings and name.startswith(self.names):
                        self.rings[tid] = (Ring(tid), Space(pid), name)
                except OSError as error:
                    if error.errno not in (2, 3):
                        self.error = str(error)

    def drain(self) -> None:
        for tid, (ring, space, name) in list(self.rings.items()):
            for misc, body in ring.records():
                _, _, _, stamp = struct.unpack_from("<QIIQ", body)
                abi = struct.unpack_from("<Q", body, 24)[0]
                if not abi:
                    continue
                values = struct.unpack_from(f"<{len(PERF_REGS)}Q", body, 32)
                registers = {dwarf: value for (_, dwarf), value in zip(PERF_REGS, values)}
                at = 32 + 8 * len(PERF_REGS)
                size = struct.unpack_from("<Q", body, at)[0]
                used = struct.unpack_from("<Q", body, at + 8 + size)[0] if size else 0
                stack = body[at + 8 : at + 8 + used]
                if space.find(registers[16]) is None and time.monotonic() - space.read_at > 1:
                    try:
                        space.read()
                    except OSError:
                        pass
                frames = unwind(space, registers, stack)
                self.samples.append((stamp / 1e9, tid, name, (misc & 7) == 1, frames))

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
