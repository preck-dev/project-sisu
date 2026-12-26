#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Loads target sites, uses each for a minute, and samples where the script threads' processor time goes.

Usage: SITES_CSV=FILE pages.py OUT_DIR POSITIONS SITES_LOOK_DIR

All three arguments are needed. SITES_LOOK_DIR is docs/measurements/site-looks, whose look.py drives the
browser. The environment variable SITES_CSV is needed too: the list of the sites,
docs/measurements/compatibility-target-sites.csv. PRECK_HEADLESS and SERVOSHELL name the programs.

Writes, below OUT_DIR:

    <position>.json.gz  the samples, the steps with their times, and the processor time of every thread
    <position>.png      a picture of the site after its use
    <position>.log      the browser's own log, if there is one

Never commit OUT_DIR: the pictures and logs show other people's pages and their addresses.

What the driver itself runs in the page (the search for a button) is marked as the step `tool`.
"""

import csv
import gzip
import json
import os
import shutil
import sys
import tempfile
import time
from collections.abc import Callable
from pathlib import Path

sys.path.insert(0, sys.argv[3])
sys.path.insert(0, str(Path(__file__).resolve().parent))
import look  # noqa: E402
import sampler  # noqa: E402

USE = 60.0


def visit(position: int, url: str, out: Path) -> None:
    scratch = tempfile.mkdtemp(prefix="pages-")
    steps: list = []  # name, start, end
    notes: dict = {}
    browser = look.Browser("ours", scratch)
    watcher = sampler.Sampler(browser.process.pid, ("Script", "DedicatedWorker", "Worker", "ServiceWorker"))
    watcher.start()

    def step(name: str, action: Callable[[], object]) -> object:
        began = time.monotonic()
        try:
            return action()
        except Exception as error:  # noqa: BLE001 - written down
            notes.setdefault("failed", []).append(f"{name}: {type(error).__name__}: {error}"[:200])
            return None
        finally:
            steps.append((name, began, time.monotonic()))

    def wheel(amount: int) -> None:
        browser.call("POST", browser.session + "/actions", {"actions": [{"type": "wheel", "id": "wheel", "actions": [
            {"type": "scroll", "x": 640, "y": 500, "deltaX": 0, "deltaY": amount, "duration": 0}]}]})  # fmt: skip

    def scroll(steps_down: int, amount: int) -> None:
        for _ in range(steps_down):
            wheel(amount)
            time.sleep(0.1)

    try:
        time.sleep(1)
        began = time.monotonic()
        browser.script("const to = arguments[0]; setTimeout(() => { location.href = to; }, 0);", url)
        ready = None
        while time.monotonic() - began < 60:
            time.sleep(0.5)
            try:
                href, state = browser.script("return [location.href, document.readyState];")
            except Exception:  # noqa: BLE001 - busy
                continue
            if href != "about:blank" and state == "complete":
                ready = time.monotonic() - began
                break
        time.sleep(8)
        steps.append(("load", began, time.monotonic()))
        notes["ready"] = ready
        found = step("tool", lambda: look.find(browser, look.CONSENT))
        used = time.monotonic()
        if found:
            step("consent", lambda: (browser.click(found[0]), time.sleep(3)))
        notes["consent"] = bool(found)
        step("frame", lambda: browser.frame(None))
        step("scroll", lambda: (scroll(40, 120), scroll(40, -120), time.sleep(1)))
        found = step("tool", lambda: look.find(browser, look.MENU))
        notes["menu"] = bool(found)
        if found:
            step("menu", lambda: (browser.click(found[0]), time.sleep(3), browser.click(found[0]), time.sleep(2)))
        step("frame", lambda: browser.frame(None))
        found = step("tool", lambda: look.find(browser, look.SEARCH))
        notes["search"] = bool(found)
        if found:

            def typing() -> None:
                browser.click(found[0])
                time.sleep(1)
                target = browser.script("return document.activeElement;") or found[0]
                for letter in "weather in stockholm":
                    browser.type(target, letter)
                    time.sleep(0.15)
                time.sleep(2)

            step("typing", typing)
        step("frame", lambda: browser.frame(None))
        while time.monotonic() - used < USE:
            step("scroll", lambda: (scroll(15, 120), scroll(10, -120), time.sleep(2)))
        notes["url"] = step("tool", lambda: browser.script("return location.href;")) is not None
        notes["alive"] = browser.process.poll() is None
        browser_picture = out / f"{position:03}.png"
        step("tool", lambda: browser.picture(str(browser_picture)))
    finally:
        watcher.stop()
        browser.stop()
        for log in Path(scratch).glob("ours-log/*/servoshell.log"):
            shutil.copy(log, out / f"{position:03}.log")
        shutil.rmtree(scratch, ignore_errors=True)
    names: dict = {}
    samples = []
    for stamp, tid, name, kernel, frames in watcher.samples:
        samples.append([round(stamp, 4), tid, int(kernel), [[names.setdefault(p, len(names)), a] for p, a in frames]])
    cpu = {f"{pid}/{tid}": value for (pid, tid), value in watcher.cpu.items()}
    with gzip.open(out / f"{position:03}.json.gz", "wt", compresslevel=3) as handle:
        json.dump({"position": position, "notes": notes, "steps": steps, "modules": list(names), "hz": sampler.HZ,
                   "threads": {tid: ring[2] for tid, ring in watcher.rings.items()}, "samples": samples,
                   "cpu": cpu, "lost": watcher.lost, "error": watcher.error}, handle)  # fmt: skip
    print(position, "samples", len(samples), "lost", watcher.lost, watcher.error, notes, flush=True)


def main() -> None:
    out = Path(sys.argv[1]).resolve()
    out.mkdir(parents=True, exist_ok=True)
    wanted = look.positions(sys.argv[2])
    with open(os.environ["SITES_CSV"], newline="", encoding="utf-8") as handle:
        rows = {int(row["position"]): f"https://{row['site']}/" for row in csv.DictReader(handle)}
    for position in wanted:
        try:
            visit(position, rows[position], out)
        except Exception as error:  # noqa: BLE001 - the next site goes on
            print(position, "FAILED", type(error).__name__, error, flush=True)


if __name__ == "__main__":
    main()
