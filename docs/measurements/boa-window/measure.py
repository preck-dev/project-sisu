#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Measures the browser window on SpiderMonkey and on Boa (issue #1871). `run.sh` builds and runs this.

Usage: measure.py OUT_DIR [--rounds N] [--positions 1,7,...] [--modes one,split]
       measure.py OUT_DIR --report

OUT_DIR/bin holds preck-shell-sm and preck-shell-boa. The sites are those of the target sites that show on Boa
what they show on SpiderMonkey (docs/measurements/boa-sites.md), named by position.

use     `--check-smooth ADDRESS` with PRECK_SMOOTH_USE_PAGE: when the page had loaded, scrolling, a tab,
        the window's menu, typing into the page's first text field and pressing its menu button. The
        collector's pauses are read from what the engines print (JS_GC_PROFILE; BOA_GC_LOG, see gc_log.py).
memory  one tab on a site, then ten tabs on ten sites (second starts of the program hand it the addresses).
        Memory is counted as `process-split/measure.py` counts it, over all processes.

`one` is one process, `split` is with content processes (`--multiprocess`). Engines and modes take turns, and
the one that begins changes with each round. Writes OUT_DIR/results.jsonl (numbers and positions only),
OUT_DIR/logs (what the programs printed, with other people's addresses: not to be published) and
OUT_DIR/summary.md.
"""

import csv
import importlib.util
import json
import os
import platform
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
WINDOWS = platform.system() == "Windows"
SUFFIX = ".exe" if WINDOWS else ""
ENGINES = ("sm", "boa")
MODES = {"one": [], "split": ["--multiprocess"]}
# docs/measurements/boa-sites.md, "Shows on Boa: yes".
SITES = [1, 7, 9, 10, 11, 13, 17, 19, 30, 31, 41, 42, 43, 50]
TAB_SITES = SITES[:10]
RUN_LIMIT = 240  # seconds for one run of --check-smooth; the program ends itself after 180
SETTLE = 20  # seconds for one tab's page before its memory is read
NEXT_TAB = 6  # seconds between the tabs that are opened
# The last line of the report of --check-smooth: what the collectors print after it belongs to the program's end.
REPORT_END = "=== to here ==="
# A full collection of Boa that leaves less is the last one of a thread that ends (a worker leaves 48 bytes).
EMPTY_HEAP = 4096


def load(path: Path, name: str) -> Any:
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


split = load(HERE.parent / "process-split" / "measure.py", "split_measure")


def addresses() -> dict[int, str]:
    with open(HERE.parent / "compatibility-target-sites.csv", newline="", encoding="utf-8") as handle:
        return {int(row["position"]): f"https://{row['site']}/" for row in csv.DictReader(handle)}


def parse_report(text: str) -> dict[str, Any]:
    """The figures of the report of `--check-smooth`, in milliseconds; None where it says there are none."""

    def number(pattern: str, within: str) -> float | None:
        found = re.search(pattern, within)
        return float(found[1]) if found else None

    figures: dict[str, Any] = {"reported": REPORT_END in text}
    figures["load"] = number(r"the page had loaded after ([\d.]+) ms", text)
    for key, heading in (("scroll", "scrolling with the wheel"), ("tab", "opening and closing a tab"),
                         ("window_menu", "opening and closing the menu")):  # fmt: skip
        part = re.search(rf"^{heading}, [^\n]*\n((?:  [^\n]*\n)*)", text, re.M)
        block = part[1] if part else ""
        figures[f"{key}_answer"] = number(r"from an input to the picture of it: median ([\d.]+)", block)
        figures[f"{key}_slow"] = number(r"from an input to the picture of it: [^\n]*slowest 1% ([\d.]+)", block)
    for key, name in (("typing", "typing in the page"), ("page_menu", "the page's menu")):
        found = re.search(rf"^{name}: \d+ answers, median ([\d.]+) ms, longest ([\d.]+)", text, re.M)
        figures[key] = float(found[1]) if found else None
        figures[f"{key}_longest"] = float(found[2]) if found else None
    return figures


def boa_pauses(text: str) -> dict[str, list[float]]:
    """The milliseconds of Boa's collections: of the whole heap, of what is new, and those that empty the heap
    as a thread ends (no pause in the use of a page: SpiderMonkey's DESTROY_RUNTIME)."""
    found: dict[str, list[float]] = {"full": [], "young": [], "ending": []}
    for kind, value, alive in re.findall(r"BOAGC (full|young) ([\d.]+) (\d+)", text):
        found["ending" if kind == "full" and int(alive) < EMPTY_HEAP else kind].append(float(value))
    return found


def pauses(engine: str, text: str) -> tuple[list[float], list[str]]:
    """The milliseconds of each collection (each slice on SpiderMonkey), and SpiderMonkey's own lines.

    Not counted on SpiderMonkey: the line that sums up a runtime's slices (TOTALS), and the clean-up as a
    runtime ends (DESTROY_RUNTIME, ROOTS_REMOVED), which is no pause in the use of a page.
    """
    if engine == "boa":
        kinds = boa_pauses(text)
        return kinds["full"] + kinds["young"], []
    lines = [line for line in text.splitlines() if "MajorGC:" in line]
    column = None
    found = []
    for line in lines:
        words = line.split("MajorGC:", 1)[1].split()
        if "total" in words:
            # Columns are counted from the end: the reason and the states before them can hold spaces.
            column = words.index("total") - len(words)
        elif {"TOTALS:", "DESTROY_RUNTIME", "ROOTS_REMOVED"} & set(words):
            continue
        elif column is not None and words and len(words) >= -column:
            try:
                found.append(float(words[column]))
            except ValueError:
                continue
    return found, lines[:200]


def use(program: str, engine: str, mode: str, url: str, log: Path) -> dict[str, Any]:
    env = dict(os.environ, PRECK_SMOOTH_USE_PAGE="1", BOA_GC_LOG="1", JS_GC_PROFILE="0")
    command = [program, "--check-smooth", *MODES[mode], url]
    started = time.monotonic()
    with open(log, "wb") as handle:
        try:
            status = subprocess.run(command, env=env, stdout=handle, stderr=subprocess.STDOUT,
                                    timeout=RUN_LIMIT, check=False).returncode  # fmt: skip
        except subprocess.TimeoutExpired:
            status = None
    text = log.read_text(encoding="utf-8", errors="replace")
    in_use = text.split(REPORT_END, 1)[0]
    collections, lines = pauses(engine, in_use)
    kinds = boa_pauses(in_use) if engine == "boa" else {}
    return {
        **parse_report(text),
        "status": status,
        "seconds": round(time.monotonic() - started, 1),
        "panicked": "panicked" in text,
        "collections": len(collections),
        "longest_pause": max(collections, default=None),
        **{f"{kind}_collections": len(found) for kind, found in kinds.items()},
        **{f"longest_{kind}": max(found, default=None) for kind, found in kinds.items()},
        **{f"{kind}_ms": round(sum(found), 1) for kind, found in kinds.items()},
        "gc_lines": lines,
    }


def tabs(program: str, mode: str, urls: list[str], log: Path) -> dict[str, Any]:
    result: dict[str, Any] = {}
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile, open(log, "wb") as handle:
        first = [program, "--profile", profile, *MODES[mode], urls[0]]
        process = subprocess.Popen(first, stdout=handle, stderr=subprocess.STDOUT)
        try:
            time.sleep(SETTLE)
            result["one"] = split.settled(process.pid)
            handed = []
            for url in urls[1:]:
                second = subprocess.run([program, "--profile", profile, url], stdout=handle,
                                        stderr=subprocess.STDOUT, timeout=60, check=False)  # fmt: skip
                handed.append(second.returncode)
                time.sleep(NEXT_TAB)
            time.sleep(SETTLE)
            result["ten"] = split.settled(process.pid)
            result["handed_over"] = handed.count(0)
            result["alive"] = process.poll() is None
        except (RuntimeError, OSError, subprocess.TimeoutExpired) as error:
            result["failed"] = f"{type(error).__name__}: {error}"[:200]
        finally:
            for pid in reversed(split.windows_children(process.pid) if WINDOWS else split.linux_children(process.pid)):
                try:
                    os.kill(pid, 9)
                except OSError:
                    pass
            process.wait()
    return result


# What the report compares: a title, and where the figure is.
FIGURES = [
    ("load", "the page had loaded, ms"),
    ("scroll_answer", "a step of the wheel to its picture, ms"),
    ("tab_answer", "opening or closing a tab, ms"),
    ("window_menu_answer", "opening or closing the window's menu, ms"),
    ("typing", "a letter typed into the page, ms"),
    ("page_menu", "the page's menu button, ms"),
    ("longest_pause", "the longest pause of the collector, ms"),
    ("memory_one", "memory, one tab, MiB"),
    ("memory_ten", "memory, ten tabs, MiB"),
]


def report(out: Path) -> str:
    rows = [json.loads(line) for line in (out / "results.jsonl").read_text(encoding="utf-8").splitlines()]
    values: dict[tuple[str, str, str, Any], list[float]] = {}
    for row in rows:
        if row["part"] == "use":
            found = {key: row.get(key) for key, _ in FIGURES[:7]}
        else:
            found = {f"memory_{tabs}": row[tabs]["mib"] for tabs in ("one", "ten") if tabs in row}
        for key, value in found.items():
            if value is not None:
                values.setdefault((key, row["mode"], row["engine"], row["site"]), []).append(value)
    system = rows[0].get("system", platform.system())
    lines = [
        f"{system}: median of the rounds for each site, then the median over the sites that have a "
        "figure in both builds. The longest pause is the greatest of all rounds of a site.",
        "",
        "| Figure | Processes | Sites | SpiderMonkey | Boa | Boa / SM | Sites over 1.5 |",
        "| --- | --- | ---: | ---: | ---: | ---: | --- |",
    ]
    for key, title in FIGURES:
        pick = max if key == "longest_pause" else statistics.median
        for mode in MODES:
            of = {engine: {site: pick(found) for (k, m, e, site), found in values.items()
                           if (k, m, e) == (key, mode, engine)} for engine in ENGINES}  # fmt: skip
            both = sorted(set(of["sm"]) & set(of["boa"]), key=lambda site: (str(type(site)), site))
            if not both:
                lines.append(f"| {title} | {mode} | 0 | - | - | - | - |")
                continue
            sm, boa = (statistics.median(of[engine][site] for site in both) for engine in ENGINES)
            over = [str(site) for site in both if of["sm"][site] and of["boa"][site] > 1.5 * of["sm"][site]]
            ratio = f"{boa / sm:.2f}" if sm else "-"
            lines.append(f"| {title} | {mode} | {len(both)} | {sm:,.1f} | {boa:,.1f} | {ratio} | {', '.join(over)} |")
    lines += ["", "Runs that did not end with a report, or panicked (engine, processes, site):", ""]
    bad = [f"{r['engine']} {r['mode']} {r['site']}" for r in rows
           if (r["part"] == "use" and (not r["reported"] or r["panicked"])) or "failed" in r]  # fmt: skip
    lines.append(", ".join(bad) or "none")
    return "\n".join(lines) + "\n"


def main() -> None:
    args = sys.argv[1:]
    options = {"--rounds": "3", "--positions": ",".join(map(str, SITES)), "--modes": ",".join(MODES)}
    for flag in options:
        if flag in args:
            index = args.index(flag)
            options[flag] = args[index + 1]
            del args[index : index + 2]
    only_report = "--report" in args
    if only_report:
        args.remove("--report")
    if len(args) != 1:
        sys.exit(__doc__)
    out = Path(args[0]).resolve()
    if only_report:
        (out / "summary.md").write_text(report(out), encoding="utf-8")
        print(report(out))
        return
    programs = {engine: str(out / "bin" / f"preck-shell-{engine}{SUFFIX}") for engine in ENGINES}
    for program in programs.values():
        if not os.path.exists(program):
            sys.exit(f"measure.py: no {program}")
    (out / "logs").mkdir(exist_ok=True)
    urls = addresses()
    sites = [int(position) for position in options["--positions"].split(",")]
    modes = options["--modes"].split(",")
    with open(out / "results.jsonl", "a", encoding="utf-8") as results:

        def keep(**row: Any) -> None:
            results.write(json.dumps({"system": platform.system(), **row}) + "\n")
            results.flush()

        for number in range(1, int(options["--rounds"]) + 1):
            turn = ENGINES if number % 2 else ENGINES[::-1]
            turn_modes = modes if number % 2 else modes[::-1]
            for mode in turn_modes:
                for engine in turn:
                    ten = [urls[site] for site in TAB_SITES]
                    log = out / "logs" / f"tabs-{engine}-{mode}-{number}.log"
                    keep(part="tabs", engine=engine, mode=mode, site="tabs", round=number,
                         **tabs(programs[engine], mode, ten, log))  # fmt: skip
                    print(f"round {number}: tabs {engine} {mode}", flush=True)
            for site in sites:
                for mode in turn_modes:
                    for engine in turn:
                        log = out / "logs" / f"use-{site}-{engine}-{mode}-{number}.log"
                        row = use(programs[engine], engine, mode, urls[site], log)
                        keep(part="use", engine=engine, mode=mode, site=site, round=number, **row)
                        print(f"round {number}: site {site} {engine} {mode}: load {row['load']} ms, "
                              f"status {row['status']}, {row['seconds']} s", flush=True)  # fmt: skip
            # After each round, so that a run that is cut short has its tables.
            results.flush()
            (out / "summary.md").write_text(report(out), encoding="utf-8")
    print(report(out))


if __name__ == "__main__":
    main()
