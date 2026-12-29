#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The visits of visits.py in Chromium, with V8's compilers off in steps (issue #2110).

Usage: visits_v8.py OUT POSITIONS ROUNDS

Look at the page that a site gives to Chromium before comparing: some refuse it at once.
"""

import csv
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
OUT = Path(sys.argv[1])
KINDS = {
    "v8-jitless": "--jitless",
    "v8-ignition": "--no-sparkplug --no-maglev --no-turbofan",
    "v8-sparkplug": "--always-sparkplug --no-maglev --no-turbofan",
    "v8-full": "",
}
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
    try:
        if b"--type=renderer" not in Path(f"/proc/{pid}/cmdline").read_bytes():
            return out
    except OSError:
        return out
    for t in Path(f"/proc/{pid}/task").glob("*"):
        try:
            s = (t / "stat").read_text()
        except OSError:
            continue
        f = s.rsplit(")", 1)[1].split()
        out[f"{pid}/{t.name}/{s[s.index('(') + 1 : s.rindex(')')]}"] = int(f[11]) + int(f[12])
    return out


def one(kind: str, position: int, n: int) -> None:
    scratch = tempfile.mkdtemp(prefix="chrome-")
    d = OUT / f"{position:03}"
    d.mkdir(parents=True, exist_ok=True)
    flags = [f"--js-flags={KINDS[kind]}"] if KINDS[kind] else []
    p = subprocess.Popen(
        [
            "/usr/bin/chromium",
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--window-size=1280,900",
            "--no-first-run",
            "--disable-background-networking",
            "--remote-debugging-port=0",
            f"--user-data-dir={scratch}",
            *flags,
            urls[position],
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    series, start = [], time.time()
    while time.time() - start < 110:
        snap = {}
        for pid in tree(p.pid):
            snap.update(threads(pid))
        now = time.time() - start
        series.append([round(now, 2), snap])
        if now > 25 and len(series) > 20:
            old_t, old = series[-21]
            if sum(v - old.get(k, 0) for k, v in snap.items()) / 100 < 0.15 * (now - old_t):
                break
        time.sleep(0.5)
    os.killpg(p.pid, 9)
    p.wait()
    shutil.rmtree(scratch, ignore_errors=True)
    (d / f"{kind}-{n}.json").write_text(json.dumps({"series": series, "load": os.getloadavg()}))
    best = {}
    for _, snap in series:
        for k, v in snap.items():
            best[k] = max(best.get(k, 0), v)
    top = sorted(best.items(), key=lambda kv: -kv[1])[:5]
    print(
        position,
        kind,
        n,
        "end",
        series[-1][0],
        " ".join(f"{k.split('/', 2)[2]}={v / 100:.1f}" for k, v in top),
        flush=True,
    )


for n in range(1, int(sys.argv[3]) + 1):
    for position in [int(x) for x in sys.argv[2].split(",")]:
        for kind in list(KINDS) if n % 2 else list(KINDS)[::-1]:
            one(kind, position, n)
