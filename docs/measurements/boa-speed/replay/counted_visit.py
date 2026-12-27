#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""One visit, recorded or replayed, with the instructions and the processor time of every script thread.

Usage: counted_visit.py record|replay|live RECORDING URL OUT.json PROGRAM [ARGUMENT...]

PROGRAM is a servoshell or a Chromium. The counters are the processor's own (perf_event_open), for each
thread, user mode only; root is needed. The visit ends when the browser was idle for 10 s, or after 120 s.

With PROFILE=time in the environment samples of the script threads are taken too (sampler.py of
../pages for servoshell, v8_sampler.py for Chromium) and written to OUT.json.prof.gz.
"""

import ctypes
import gzip
import json
import os
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

LIBC = ctypes.CDLL(None, use_errno=True)
# Kind and number: the last two are AMD's own, family 19h (ex_ret_ind_brch_instr and those guessed wrong).
EVENTS = {"instructions": (0, 1), "cycles": (0, 0), "indirect": (4, 0xCC), "indirect_missed": (4, 0xCA)}


def counter(tid: int, kind: int, what: int) -> int:
    """A counter of one thread, in user mode, from now on."""
    flags = (1 << 5) | (1 << 6)  # exclude_kernel, exclude_hv
    attr = struct.pack("<IIQQQQQIIQQQQIiQIHH", kind, 112, what, 0, 0, 3, flags, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
    fd = LIBC.syscall(298, attr, tid, -1, -1, 8)
    if fd < 0:
        raise OSError(ctypes.get_errno(), os.strerror(ctypes.get_errno()))
    return fd


def read(fd: int) -> int:
    """The count, made larger by the share of the time in which the counter was not on the processor."""
    value, enabled, running = struct.unpack("<QQQ", os.read(fd, 24))
    return int(value * enabled / running) if running else 0


def tree(pid: int) -> list[int]:
    found = [pid]
    for task in Path(f"/proc/{pid}/task").glob("*/children"):
        try:
            for child in task.read_text().split():
                found += tree(int(child))
        except OSError:
            pass
    return found


class Watch(threading.Thread):
    """Opens the counters of every thread as it appears."""

    def __init__(self, root: int) -> None:
        super().__init__(daemon=True)
        self.root, self.seen, self.done = root, {}, False

    def run(self) -> None:
        while not self.done:
            for pid in tree(self.root):
                try:
                    tids = os.listdir(f"/proc/{pid}/task")
                except OSError:
                    continue
                for tid in tids:
                    if tid not in self.seen:
                        try:
                            self.seen[tid] = {
                                "pid": pid,
                                "fds": [counter(int(tid), *e) for e in EVENTS.values()],
                                "ms": 0,
                                "name": "",
                            }
                        except OSError:
                            pass
            time.sleep(0.005)

    def look(self) -> float:
        """Processor time of all threads, in seconds."""
        for tid, thread in list(self.seen.items()):
            try:
                stat = Path(f"/proc/{thread['pid']}/task/{tid}/stat").read_text()
                spent = Path(f"/proc/{thread['pid']}/task/{tid}/schedstat").read_text()
            except OSError:
                continue
            thread["name"] = stat[stat.index("(") + 1 : stat.rindex(")")]
            thread["ms"] = int(spent.split()[0]) // 1_000_000
        return sum(t["ms"] for t in self.seen.values()) / 1000


def main() -> None:
    mode, recording, url, out, program, *arguments = sys.argv[1:]
    scratch = tempfile.mkdtemp(prefix="counted-")
    proxy = None
    chromium = "servoshell" not in Path(program).name
    if mode != "live":
        with socket.socket() as free:
            free.bind(("127.0.0.1", 0))
            port = free.getsockname()[1]
        proxy = subprocess.Popen(
            [sys.executable, str(Path(__file__).with_name("replay_proxy.py")), mode, recording, str(port)]
        )
        for _ in range(200):
            with socket.socket() as s:
                if s.connect_ex(("127.0.0.1", port)) == 0:
                    break
            time.sleep(0.05)
    if chromium:
        command = [program, "--headless=new", "--no-sandbox", "--disable-gpu", "--window-size=1280,900", "--no-first-run",
                   "--disable-background-networking", "--disable-component-update", "--disable-sync", f"--user-data-dir={scratch}",
                   "--ignore-certificate-errors", *arguments]  # fmt: skip
        if proxy:
            command.append(f"--proxy-server=http://127.0.0.1:{port}")
    else:
        command = [
            program,
            "--headless",
            "--window-size=1280x800",
            f"--config-dir={scratch}",
            "--ignore-certificate-errors",
            *arguments,
        ]
        if proxy:
            command += ["--pref=network_proxy_mode=manual", f"--pref=network_proxy_url=127.0.0.1:{port}"]
    env = dict(os.environ, LC_ALL="en_US.UTF-8", LANG="en_US.UTF-8", TMPDIR=scratch)
    with open(out + ".log", "wb") as log:
        browser = subprocess.Popen([*command, url], stdout=log, stderr=log, env=env, start_new_session=True)
    watch = Watch(browser.pid)
    watch.start()
    samples = None
    if os.environ.get("PROFILE") == "time":
        sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "pages"))
        import sampler
        import v8_sampler

        samples = (
            v8_sampler.Sampler(browser.pid) if chromium else sampler.Sampler(browser.pid, ("Script", "DedicatedWorker"))
        )
        samples.start()
    began, series = time.time(), []
    while time.time() - began < 120 and browser.poll() is None:
        time.sleep(0.5)
        now, spent = time.time() - began, watch.look()
        series.append((round(now, 2), round(spent, 3)))
        if now > 20 and len(series) > 21 and spent - series[-21][1] < 0.1 * (now - series[-21][0]):
            break
    if samples:
        samples.stop()
        taken = {"lost": samples.lost, "samples": samples.samples}
        if chromium:
            taken["code"] = samples.code
        with gzip.open(out + ".prof.gz", "wt") as handle:
            json.dump(taken, handle)
    watch.done = True
    watch.join()
    threads = [
        {
            "pid": t["pid"],
            "tid": int(tid),
            "name": t["name"],
            "ms": t["ms"],
            **{name: read(fd) for name, fd in zip(EVENTS, t["fds"])},
        }
        for tid, t in watch.seen.items()
    ]
    threads.sort(key=lambda t: -t["instructions"])
    try:
        os.killpg(browser.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    browser.wait()
    if proxy:
        proxy.terminate()
        proxy.wait()
    shutil.rmtree(scratch, ignore_errors=True)
    Path(out).write_text(
        json.dumps({"series": series, "threads": threads, "load": os.getloadavg(), "command": command[:1] + arguments})
    )
    print(Path(out).name, f"end {series[-1][0]} load {os.getloadavg()[0]:.1f}")
    for t in threads[:5]:
        print(
            f"   {t['name']:16} {t['ms'] / 1000:7.2f} s {t['instructions'] / 1e9:8.2f} G instructions {t['cycles'] / 1e9:8.2f} G cycles"
            f" {t['indirect'] / 1e9:7.3f} G indirect {t['indirect_missed'] / 1e9:7.3f} G missed"
        )


main()
