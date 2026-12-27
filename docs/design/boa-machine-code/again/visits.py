#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Visits to target sites with several engines in turn, and the processor time of every thread (issue #2110).

Usage: visits.py OUT POSITIONS ROUNDS PROGRAMS_DIR ENGINE,ENGINE...

Each engine is a program in PROGRAMS_DIR: a servoshell, or a script that starts one with preferences (README.md).
PRECK_HEADLESS names the driver.

A visit ends when the page's processes have been idle (under 15 % of a core) for 10 s, after at least 25 s, or after 110 s.
"""

import csv
import json
import os
import shutil
import sys
import tempfile
import threading
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
sys.path[:0] = [str(REPO / "docs/measurements/site-looks")]
import look  # noqa: E402

OUT = Path(sys.argv[1])
POS = [int(p) for p in sys.argv[2].split(",")]
PROGRAMS = Path(sys.argv[4]).resolve()
ENG = sys.argv[5].split(",")
with open(REPO / "docs/measurements/compatibility-target-sites.csv", encoding="utf-8") as handle:
    urls = {int(r["position"]): f"https://{r['site']}/" for r in csv.DictReader(handle)}


def tree(pid: int) -> list[int]:
    found = [pid]
    for task in Path(f"/proc/{pid}/task").glob("*/children"):
        try:
            for c in task.read_text().split():
                found += tree(int(c))
        except OSError:
            pass
    return found


def threads(pid: int) -> dict[str, int]:
    out = {}
    for t in Path(f"/proc/{pid}/task").glob("*"):
        try:
            s = (t / "stat").read_text()
        except OSError:
            continue
        name = s[s.index("(") + 1 : s.rindex(")")]
        f = s.rsplit(")", 1)[1].split()
        out[f"{pid}/{t.name}/{name}"] = int(f[11]) + int(f[12])
    return out


def one(engine: str, position: int, n: int) -> None:
    os.environ["SERVOSHELL"] = str(PROGRAMS / engine)
    scratch = tempfile.mkdtemp(prefix="tiers-")
    d = OUT / f"{position:03}"
    d.mkdir(parents=True, exist_ok=True)
    b = look.Browser("ours", scratch)
    series, pics, err = [], [], None
    done = threading.Event()
    try:
        start = time.time()
        b.script("const to = arguments[0]; setTimeout(() => { location.href = to; }, 0);", urls[position])

        def pictures() -> None:
            while not done.is_set():
                a = time.time()
                try:
                    b.picture(str(d / f"{engine}-{n}.png"))
                    ok = True
                except Exception:  # noqa: BLE001 - busy
                    ok = False
                pics.append([round(a - start, 2), round(time.time() - a, 2), ok])
                done.wait(2)

        th = threading.Thread(target=pictures)
        th.start()
        while time.time() - start < 110:
            snap = {}
            for p in tree(b.process.pid)[1:]:
                snap.update(threads(p))
            now = time.time() - start
            series.append([round(now, 2), snap])
            if now > 25 and len(series) > 20:
                old_t, old = series[-21]
                spent = sum(v - old.get(k, 0) for k, v in snap.items()) / 100
                if spent < 0.15 * (now - old_t):
                    break
            time.sleep(0.5)
        done.set()
        th.join()
    except Exception as e:  # noqa: BLE001
        err = str(e)[:200]
    finally:
        done.set()
        b.stop()
        shutil.rmtree(scratch, ignore_errors=True)
    notes = {"series": series, "pics": pics, "err": err, "load": os.getloadavg()}
    (d / f"{engine}-{n}.json").write_text(json.dumps(notes))
    best = {}
    for _, snap in series:
        for k, v in snap.items():
            best[k] = max(best.get(k, 0), v)
    top = sorted(best.items(), key=lambda kv: -kv[1])[:6]
    print(
        position,
        engine,
        n,
        f"end {series[-1][0] if series else '-'}",
        err or "",
        " ".join(f"{k.split('/', 2)[2]}={v / 100:.1f}" for k, v in top),
        "load %.1f" % os.getloadavg()[0],
        flush=True,
    )


for n in range(1, int(sys.argv[3]) + 1):
    for p in POS:
        for e in ENG if n % 2 else ENG[::-1]:
            try:
                one(e, p, n)
            except Exception as x:  # noqa: BLE001
                print(p, e, n, "FAILED", str(x)[:200], flush=True)
