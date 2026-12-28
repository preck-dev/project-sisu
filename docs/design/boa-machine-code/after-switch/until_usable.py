#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The time until target sites can be used, with several engines in turn, and what their script threads did until then.

Usage: until_usable.py OUT POSITIONS ROUNDS PROGRAMS_DIR ENGINE,ENGINE...

Each engine is a program in PROGRAMS_DIR: a servoshell, or a script that starts one with preferences (README.md).
PRECK_HEADLESS names the driver. "Usable" is that of ../../../measurements/boa-sites/visit.py.

Writes OUT/<position>/<engine>-<round>.json: the times, and for each half second the processor time of every script
thread. With PROFILE=1 the script threads are sampled too (root), into <engine>-<round>.json.gz, in the form that
../again/parts.py reads. OUT holds other people's addresses: keep it out of the repository.
"""

import csv
import gzip
import json
import os
import shutil
import sys
import tempfile
import threading
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
MEASURED = REPO / "docs/measurements"
sys.path[:0] = [str(MEASURED / "boa-sites"), str(MEASURED / "site-looks"), str(MEASURED / "boa-speed/pages")]
import look  # noqa: E402
import sampler  # noqa: E402
import visit  # noqa: E402

OUT, PROGRAMS = Path(sys.argv[1]), Path(sys.argv[4]).resolve()
POSITIONS, ENGINES = [int(p) for p in sys.argv[2].split(",")], sys.argv[5].split(",")
SCRIPTS = ("Script", "DedicatedWorker", "Worker", "ServiceWorker")
with open(MEASURED / "compatibility-target-sites.csv", encoding="utf-8") as handle:
    URLS = {int(r["position"]): f"https://{r['site']}/" for r in csv.DictReader(handle)}


def script_threads(root: int, scratch: str) -> dict[str, float]:
    """Seconds of processor time of each script thread of the browser."""
    found = {}
    for pid in visit.processes(root, scratch):
        for task in Path(f"/proc/{pid}/task").glob("*"):
            try:
                name = (task / "comm").read_text().strip()
                spent = int((task / "schedstat").read_text().split()[0])
            except (OSError, IndexError):  # the thread has ended
                continue
            if name.startswith(SCRIPTS):
                found[f"{pid}/{task.name}/{name}"] = round(spent / 1e9, 3)
    return found


def one(engine: str, position: int, number: int) -> None:
    os.environ["SERVOSHELL"] = str(PROGRAMS / engine)
    folder = OUT / f"{position:03}"
    folder.mkdir(parents=True, exist_ok=True)
    target = folder / f"{engine}-{number}.json"
    if target.exists():
        return
    scratch = tempfile.mkdtemp(prefix="usable-")
    browser = look.Browser("ours", scratch)
    series, ended = [], threading.Event()
    began = time.time()

    def watch_threads() -> None:
        while not ended.is_set():
            series.append([round(time.time() - began, 2), script_threads(browser.process.pid, scratch)])
            ended.wait(0.5)

    watcher = threading.Thread(target=watch_threads)
    samples = sampler.Sampler(browser.process.pid, SCRIPTS) if os.environ.get("PROFILE") else None
    notes: dict = {"position": position, "engine": engine, "round": number}
    try:
        if samples:
            samples.start()
        watcher.start()
        notes["offset"], started = round(time.time() - began, 2), time.monotonic()
        notes["times"] = visit.watch(browser, URLS[position])
        browser.picture(str(target.with_suffix(".png")))
    except Exception as error:  # noqa: BLE001 - written down
        notes["error"] = str(error)[:200]
    finally:
        ended.set()
        watcher.join()
        if samples:
            samples.stop()
        browser.stop()
        shutil.rmtree(scratch, ignore_errors=True)
    notes |= {"series": series, "load": os.getloadavg()[0]}
    if samples:
        modules: dict = {}
        taken = [
            [round(stamp - started, 3), tid, int(kernel), [[modules.setdefault(p, len(modules)), a] for p, a in frames]]
            for stamp, tid, _name, kernel, frames in samples.samples
        ]
        with gzip.open(target.with_suffix(".json.gz"), "wt", compresslevel=3) as handle:
            # parts.py leaves out what lies in a step "tool": here everything after the page can be used.
            usable = (notes.get("times") or {}).get("usable") or 0
            json.dump({"position": position, "modules": list(modules), "samples": taken, "hz": sampler.HZ,
                       "lost": samples.lost, "steps": [["tool", usable, 1e9]]}, handle)  # fmt: skip
    target.write_text(json.dumps(notes))
    times = notes.get("times") or {}
    print(position, engine, number, f"usable={times.get('usable')} load={times.get('load')}",
          notes.get("error", ""), f"machine {notes['load']:.1f}", flush=True)  # fmt: skip


for number in range(1, int(sys.argv[3]) + 1):
    for position in POSITIONS:
        for engine in ENGINES if number % 2 else ENGINES[::-1]:
            try:
                one(engine, position, number)
            except Exception as failure:  # noqa: BLE001 - the next visit goes on
                print(position, engine, number, "FAILED", str(failure)[:200], flush=True)
