#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Visits target sites until they can be used, and samples what the script threads do until then.

Usage: until_usable.py OUT_DIR POSITIONS ROUNDS [ENGINE,ENGINE...]

PRECK_HEADLESS, SERVOSHELL_SM and SERVOSHELL_BOA name the programs of the engines `sm` and `boa`, which are
visited if none are named; SERVOSHELL_X is that of another engine `x`, such as a script that starts one of the
two with a preference (`servoshell` must be in its name). PRECK_HEADLESS_X is the starter for `x`, if it needs
one of its own. "Usable" is that of ../../boa-sites/visit.py. The engines take turns, and the first one changes
with each round. Needs root for the kernel's perf events (sampler.py); without it, the samples alone are taken
by `sudo -n` (sample_root.py).

Writes OUT_DIR/<position>-<engine>-<round>.json.gz: the times, the samples of every script thread, and four
times a second how long each thread of the browser had run and had waited for a processor. A visit that is
there already is not made again. Never commit OUT_DIR: it holds other people's addresses.
"""

import csv
import gzip
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
MEASURED = HERE.parent.parent
sys.path[:0] = [str(HERE), str(MEASURED / "boa-sites"), str(MEASURED / "site-looks")]
import look  # noqa: E402
import sampler  # noqa: E402
import visit  # noqa: E402

SCRIPTS = ("Script", "DedicatedWorker", "Worker", "ServiceWorker")


def threads(root: int) -> dict[str, tuple[str, int, int]]:
    """Name, milliseconds run and milliseconds waited for a processor, for each thread of the browser."""
    found = {}
    for pid in sampler.children(root):
        for task in Path(f"/proc/{pid}/task").glob("*"):
            try:
                ran, waited, _ = (task / "schedstat").read_text().split()
                name = (task / "comm").read_text().strip()
            except (OSError, ValueError):  # the thread has ended
                continue
            found[f"{pid}/{task.name}"] = (name, int(ran) // 1_000_000, int(waited) // 1_000_000)
    return found


class SamplerOfRoot:
    """sampler.Sampler in a process of root, for a browser that is not root."""

    def __init__(self, root: int, names: tuple[str, ...]) -> None:
        self.command = ["sudo", "-n", sys.executable, str(HERE / "sample_root.py"), str(root), ",".join(names)]
        self.samples: list = []
        self.lost = 0
        self.error = ""

    def start(self) -> None:
        self.process = subprocess.Popen(self.command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        if self.process.stdout.readline() != "ready\n":
            raise RuntimeError("the sampler did not start")

    def stop(self) -> None:
        told = json.loads(self.process.communicate("")[0])
        self.samples, self.lost, self.error = told["samples"], told["lost"], told["error"]


def one(engine: str, position: int, url: str, target: Path) -> None:
    os.environ["SERVOSHELL"] = os.environ[f"SERVOSHELL_{engine.upper()}"]
    starter = os.environ.setdefault("PRECK_HEADLESS_ALL", os.environ["PRECK_HEADLESS"])
    os.environ["PRECK_HEADLESS"] = os.environ.get(f"PRECK_HEADLESS_{engine.upper()}", starter)
    scratch = tempfile.mkdtemp(prefix="usable-")
    browser = look.Browser("ours", scratch)
    ended, series = threading.Event(), []
    samples = (SamplerOfRoot if os.geteuid() else sampler.Sampler)(browser.process.pid, SCRIPTS)

    def watch() -> None:
        while not ended.is_set():
            series.append([time.monotonic(), threads(browser.process.pid)])
            ended.wait(0.25)

    watcher = threading.Thread(target=watch)
    try:
        samples.start()
        watcher.start()
        time.sleep(1)
        began = time.monotonic()
        times = visit.watch(browser, url)
    finally:
        ended.set()
        watcher.join()
        samples.stop()
        browser.stop()
        shutil.rmtree(scratch, ignore_errors=True)
    modules: dict[str, int] = {}
    taken = [
        [round(stamp - began, 4), tid, int(kernel), [[modules.setdefault(p, len(modules)), a] for p, a in frames]]
        for stamp, tid, _name, kernel, frames in samples.samples
    ]
    notes = {"position": position, "engine": engine, "times": times, "load": os.getloadavg()[0], "hz": sampler.HZ,
             "lost": samples.lost, "error": samples.error, "modules": list(modules), "samples": taken,
             "series": [[round(at - began, 3), found] for at, found in series]}  # fmt: skip
    with gzip.open(target, "wt", compresslevel=3) as handle:
        json.dump(notes, handle)
    print(target.name, f"usable {times['usable']} load {times['load']} samples {len(taken)} lost {samples.lost}",
          f"machine {notes['load']:.1f} {samples.error}", flush=True)  # fmt: skip


def main() -> None:
    out, wanted, rounds = Path(sys.argv[1]), look.positions(sys.argv[2]), int(sys.argv[3])
    engines = sys.argv[4].split(",") if len(sys.argv) > 4 else list(visit.ENGINES)
    out.mkdir(parents=True, exist_ok=True)
    with open(visit.SITES_CSV, newline="", encoding="utf-8") as handle:
        urls = {int(row["position"]): f"https://{row['site']}/" for row in csv.DictReader(handle)}
    for number in range(1, rounds + 1):
        for position in wanted:
            for engine in engines if number % 2 else engines[::-1]:
                target = out / f"{position:03}-{engine}-{number}.json.gz"
                if target.exists():
                    continue
                try:
                    one(engine, position, urls[position], target)
                except Exception as error:  # noqa: BLE001 - the next visit goes on
                    print(target.name, "FAILED", type(error).__name__, str(error)[:200], flush=True)


if __name__ == "__main__":
    main()
