#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Start and memory of two programs of the window, by turns on one machine (issue #1751). Not for merging.

    start_and_memory.py OLD_EXE NEW_EXE RESULTS [ROUNDS]

For each round and program: a first start with an empty profile, a second start with the same profile, and a walk
through 14 pages that each fill 8 MB. Times run from the start of the process to what the page itself reports after
its second frame. Memory is read 10 seconds after the last report. The middle value of the rounds is printed.
"""

import ctypes
import http.server
import json
import os
import pathlib
import shutil
import statistics
import subprocess
import sys
import threading
import time
from typing import Any

PAGES = 14
START = """<!DOCTYPE html><meta charset="utf-8"><title>Start</title><p>One page.</p><script>
onload = () => requestAnimationFrame(() => requestAnimationFrame(() => fetch("/report?/start")));
</script>"""
WALK = """<!DOCTYPE html><meta charset="utf-8"><title>Walk NOW</title><div id="d"></div><script>
const kept = new Uint8Array(8 << 20).fill(NOW);
for (let i = 0; i < 2000; i++) {
  const p = document.createElement("p");
  p.textContent = "Paragraph " + i + " of page NOW";
  document.getElementById("d").append(p);
}
onload = () => requestAnimationFrame(() => requestAnimationFrame(async () => {
  await fetch("/report?/walkNOW");
  if (NOW < LAST) setTimeout(() => { location.href = "/walkNEXT"; }, 300);
}));
</script>"""
OLD, NEW = (str(pathlib.Path(name).resolve()) for name in sys.argv[1:3])
RESULTS = pathlib.Path(sys.argv[3])
ROUNDS = int(sys.argv[4]) if len(sys.argv) > 4 else 7
WORK = pathlib.Path(os.environ["RUNNER_TEMP"]) / "start-and-memory"
reports: dict[str, float] = {}


class Counters(ctypes.Structure):
    """PROCESS_MEMORY_COUNTERS_EX."""

    _fields_ = [("cb", ctypes.c_uint32), ("PageFaultCount", ctypes.c_uint32)] + [
        (name, ctypes.c_size_t)
        for name in "PeakWorkingSet WorkingSet PeakPaged Paged PeakNonPaged NonPaged Pagefile PeakPagefile Private".split()
    ]


def memory(process: Any) -> tuple[float, float]:
    if os.name != "nt":
        return 0.0, 0.0
    counters = Counters()
    counters.cb = ctypes.sizeof(counters)
    get = ctypes.windll.psapi.GetProcessMemoryInfo  # type: ignore[attr-defined]
    get.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_uint32]
    if not get(int(process._handle), ctypes.byref(counters), counters.cb):
        raise ctypes.WinError()  # type: ignore[attr-defined]
    return counters.Private / 2**20, counters.WorkingSet / 2**20


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        path, _, query = self.path.partition("?")
        body = b"ok"
        if path == "/report":
            reports.setdefault(query, time.monotonic())
        elif path.startswith("/walk"):
            now = int(path[5:])
            text = WALK.replace("NOW", str(now)).replace("LAST", str(PAGES)).replace("NEXT", str(now + 1))
            body = text.encode()
        elif path == "/start":
            body = START.encode()
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: object) -> None:
        pass


def one(program: str, profile: pathlib.Path, first: str, last: str) -> tuple[float, float, float]:
    reports.clear()
    begun = time.monotonic()
    window = subprocess.Popen(
        [program, "--profile", str(profile), ORIGIN + first], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
    )
    try:
        while last not in reports:
            if window.poll() is not None or time.monotonic() - begun > 180:
                raise SystemExit(f"{first}: no report of {last}; exit code {window.poll()}; seen {list(reports)}")
            time.sleep(0.005)
        time.sleep(10)
        return (reports[last] - begun, *memory(window))
    finally:
        if os.name == "nt":
            subprocess.run(["taskkill", "/PID", str(window.pid)], capture_output=True)
        else:
            window.terminate()
        try:
            window.wait(30)
        except subprocess.TimeoutExpired:
            print("the window did not close within 30 s", flush=True)
            window.kill()
            window.wait()


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
threading.Thread(target=server.serve_forever, daemon=True).start()
ORIGIN = f"http://127.0.0.1:{server.server_port}"
CASES = (
    ("first start", "/start", "/start"),
    ("second start", "/start", "/start"),
    ("walk", "/walk1", f"/walk{PAGES}"),
)
found: dict[str, list[tuple[float, float, float]]] = {}
for turn in range(ROUNDS + 1):
    order = [("last", OLD), ("new", NEW)]
    for name, program in order if turn % 2 else order[::-1]:
        profile = WORK / f"{turn}-{name}"
        shutil.rmtree(profile, ignore_errors=True)
        profile.mkdir(parents=True)
        for case, first, last in CASES:
            result = one(program, profile, first, last)
            print(turn, name, case, *(f"{value:.2f}" for value in result), flush=True)
            # Round 0 only brings both programs into the system's cache.
            if turn:
                found.setdefault(f"{case}, {name}", []).append(result)
(RESULTS / "start-and-memory.json").write_text(json.dumps(found, indent=1), encoding="utf-8")
with (RESULTS / "summary.md").open("a", encoding="utf-8") as summary:
    for key, values in sorted(found.items()):
        middle = [statistics.median(value[at] for value in values) for at in range(3)]
        spread = f"{min(value[0] for value in values):.2f} to {max(value[0] for value in values):.2f}"
        line = f"{key}: {middle[0]:.2f} s ({spread}), {middle[1]:.0f} MB private, {middle[2]:.0f} MB working set"
        print(line)
        summary.write(line + "\n")
