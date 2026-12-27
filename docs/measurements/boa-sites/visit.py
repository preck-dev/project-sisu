#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Opens the target sites in our browser built on SpiderMonkey and built on Boa (issue #1830).

Usage: visit.py OUT_DIR [--positions 1-50] [--rounds N] [--jobs N] [--times]
       visit.py OUT_DIR --report

`--times` measures the times only: no wait for the memory to settle, no pictures, nothing is
pressed. It is for a machine without other work, with `--jobs 1`.

PRECK_HEADLESS, SERVOSHELL_SM and SERVOSHELL_BOA name the programs. `run.sh` builds them and runs
this. The browser is driven over WebDriver as `site-looks/look.py` drives it, whose scripts this
one uses; `preck-headless` starts it, with content processes and the settings of the window.

Each site is visited in each engine, one after the other, so that both meet the same minute. A visit
starts from `about:blank` and asks the page every half second what it holds, for at most 60 s:

    seen     first time the document has been parsed and shows text, links or fields
    usable   first time from which it also answers a question within a second, three times in a row
    load     first time `document.readyState` is "complete"

Every visit also notes, 12 s after that, what the browser's processes hold in memory. The first round
takes a picture then, closes the consent dialogue, takes another, and tries the menu, the search
field and a link, each with a picture; the second engine follows the link that the first one followed,
where its page has it. A site that was finished in OUT_DIR is not visited again.

Writes, below OUT_DIR, which is never committed (it holds other people's pages and addresses):

    <position>/<sm|boa>-<round>.json   what was measured
    <position>/<sm|boa>-<round>.log    the engine's log, with the page's console and errors
    <position>/<sm|boa>-<picture>.png  the pictures of the first round

`--report` prints the figures of each site by position (`crashed` counts the visits in which a script
thread panicked; such a visit never became usable, whatever the crash page answered), and the console
messages that only the Boa build had. Those messages can name sites: read them before anything of them
is published.
"""

import concurrent.futures
import csv
import json
import os
import re
import shutil
import statistics
import sys
import tempfile
import time
import urllib.parse
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "site-looks"))
import look  # noqa: E402

SITES_CSV = Path(__file__).resolve().parent.parent / "compatibility-target-sites.csv"
ENGINES = ("sm", "boa")
# The log's line for a panic on a script thread: the page is gone and the browser shows its crash page.
CRASH = re.compile(r"\(thread Script#[0-9]+, at [^)]*\)")
# Sites with photographs and films that nobody should have to look at: hidden in both builds.
HIDDEN = {9, 11, 19, 30, 48}
LIMIT = 60.0  # seconds a page has to become usable and to load
SETTLE = 12.0

STATE = (
    look.COMMON
    + """
const every = all(document, []);
return [location.href, document.readyState,
  every.filter(e => e.matches('a[href], button, input, textarea, select, [role=button]') && seen(e)).length,
  document.body ? document.body.innerText.trim().length : 0, every.length];
"""
)


def watch(browser: look.Browser, url: str) -> dict:
    """Goes to `url` without waiting for it, and notes when the page can be seen, used and is loaded."""
    times: dict = {"seen": None, "usable": None, "load": None, "samples": []}
    started = time.time()
    browser.script("const to = arguments[0]; setTimeout(() => { location.href = to; }, 0);", url)
    quick = []  # times of the answers in a row that were quick and had something to use
    while time.time() - started < LIMIT:
        asked = time.time()
        try:
            href, ready, controls, text, elements = browser.script(STATE)
        except Exception as error:  # noqa: BLE001 - a page that does not answer is a result
            times["samples"].append([round(asked - started, 1), str(error)[:120]])
            quick = []
            if browser.process.poll() is not None:
                break
            time.sleep(0.5)
            continue
        answered = time.time()
        now = round(answered - started, 1)
        times["samples"].append([now, round(answered - asked, 2), ready, controls, text, elements])
        there = href != "about:blank" and ready != "loading" and (controls > 0 or text > 100)
        if there and times["seen"] is None:
            times["seen"] = now
        quick = [*quick, now] if there and answered - asked < 1 else []
        if len(quick) >= 3 and times["usable"] is None:
            times["usable"] = quick[0]
        if href != "about:blank" and ready == "complete" and times["load"] is None:
            times["load"] = now
        if times["usable"] is not None and times["load"] is not None:
            break
        time.sleep(0.5)
    return times


def processes(root: int, scratch: str) -> list[int]:
    """The browser's processes: `root`, what descends from it, and what names a path below `scratch`
    (a content process names its socket there, also when another process became its parent)."""
    children: dict[int, list[int]] = {}
    named = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text(encoding="utf-8", errors="replace")
            command = (entry / "cmdline").read_bytes()
        except OSError:  # the process has ended
            continue
        children.setdefault(int(stat.rsplit(")", 1)[1].split()[1]), []).append(int(entry.name))
        if scratch.encode() in command:
            named.append(int(entry.name))
    found = {root, *named}
    todo = list(found)
    while todo:
        for child in children.get(todo.pop(), []):
            if child not in found:
                found.add(child)
                todo.append(child)
    return sorted(found)


def memory(root: int, scratch: str) -> dict:
    """What the browser's processes hold, in MiB. `rss` counts shared pages once in each process;
    `pss` divides them, and leaves out the processes that may not be read (`unread`)."""
    page = os.sysconf("SC_PAGE_SIZE")
    count, rss, pss, unread = 0, 0, 0, 0
    for pid in processes(root, scratch):
        try:
            resident = int(Path(f"/proc/{pid}/statm").read_text(encoding="utf-8").split()[1]) * page
        except (OSError, IndexError):  # the process has ended
            continue
        count += 1
        rss += resident
        try:
            rollup = Path(f"/proc/{pid}/smaps_rollup").read_text(encoding="utf-8")
            pss += int(re.search(r"^Pss:\s+([0-9]+) kB", rollup, re.MULTILINE).group(1)) * 1024
        except (OSError, AttributeError):
            unread += 1
    mib = 1024 * 1024
    return {"processes": count, "rss": round(rss / mib), "pss": round(pss / mib), "unread": unread}


def same_link(path: str) -> str:
    """The script that finds the link to `path`, so that both engines follow the same one."""
    return (
        look.COMMON
        + f"""
const found = all(document, []).find(e => e.tagName === 'A' && e.href && e.target !== '_blank' && seen(e) &&
  new URL(e.href, location.href).pathname === {json.dumps(path)});
return found ? [found, name(found).slice(0, 60)] : null;
"""
    )


def panicked(scratch: str) -> bool:
    return any(
        CRASH.search(log.read_text(encoding="utf-8", errors="replace"))
        for log in Path(scratch).glob("ours-log/*/servoshell.log")
    )


def visit(engine: str, position: int, url: str, folder: Path, number: int, follow: str | None = None) -> dict:
    """One visit of one site in one engine. Every step that fails is written down. `follow` is the
    path of the link to press, where the page has it."""
    os.environ["SERVOSHELL"] = os.environ[f"SERVOSHELL_{engine.upper()}"]
    # Without it the log has errors only. A limit of WebAssembly that a page meets is a warning (issue #2120).
    os.environ.setdefault("RUST_LOG", "error,preck_js::boa::wasm=warn")
    notes: dict = {"asked": url, "steps": {}}
    steps = notes["steps"]
    scratch = tempfile.mkdtemp(prefix="visit-")
    browser = None

    def step(name: str, action: Any) -> Any:
        try:
            value = action()
            steps[name] = "ok" if value is None else value
            return value
        except Exception as error:  # noqa: BLE001 - the failure is the result
            steps[name] = f"FAILED {type(error).__name__}: {error}"[:300]
            return None

    def shoot(name: str) -> None:
        if position in HIDDEN:
            step(name + " hide", lambda: browser.script(look.HIDE))
        step(name, lambda: browser.picture(str(folder / f"{engine}-{name}.png")))

    def figures(name: str) -> None:
        value = step(name, lambda: browser.script(look.FIGURES))
        if value:
            notes[name] = value
            steps[name] = "ok"

    def press(name: str, script: str, first: str | None = None) -> bool:
        def action() -> Any:
            found = (look.find(browser, first) if first else None) or look.find(browser, script)
            if not found:
                return "none found"
            if name == "link":
                notes["linkHref"] = browser.script("return arguments[0].href;", found[0])
            return [found[1], browser.click(found[0])]

        value = step(name, action)
        step(name + " frame", lambda: browser.frame(None))
        time.sleep(4)
        return isinstance(value, list)

    def search() -> Any:
        found = look.find(browser, look.SEARCH)
        if not found:
            return "none found"
        browser.click(found[0])
        time.sleep(1)
        target = browser.script("return document.activeElement;") or found[0]
        editable = browser.script("return arguments[0].matches('input, textarea, [contenteditable]');", target)
        target = target if editable else found[0]
        browser.type(target, "weather")
        return [found[1], browser.script("return arguments[0].value || arguments[0].innerText;", target)]

    try:
        browser = look.Browser("ours", scratch)
        notes["times"] = step("watch", lambda: watch(browser, url))
        steps["watch"] = "ok" if notes["times"] else steps["watch"]
        if not os.environ.get("VISIT_TIMES_ONLY"):
            time.sleep(SETTLE)
        figures("figures")
        notes["memory"] = step("memory", lambda: memory(browser.process.pid, scratch))
        notes["loadavg"] = os.getloadavg()[0]
        # Before anything is pressed: a later crash says nothing about the time until usable.
        notes["crashedEarly"] = panicked(scratch)
        if number == 1 and not os.environ.get("VISIT_TIMES_ONLY"):
            shoot("1-top")
            if press("consent", look.CONSENT):
                shoot("2-closed")
                figures("figuresClosed")
            if press("menu", look.MENU):
                shoot("3-menu")
            if isinstance(step("search", search), list):
                time.sleep(3)
                shoot("4-search")
                step("search frame", lambda: browser.frame(None))
                figures("figuresSearch")
            step("search frame", lambda: browser.frame(None))
            before = step("before link", lambda: browser.script("return location.href;"))
            if press("link", look.LINK, same_link(follow) if follow else None):
                time.sleep(SETTLE / 2)
                after = step("after link", lambda: browser.script("return location.href;"))
                notes["linkWorked"] = bool(after) and after != before
                shoot("5-link")
                figures("figuresLink")
            notes["memoryEnd"] = step("memory at the end", lambda: memory(browser.process.pid, scratch))
    except Exception as error:  # noqa: BLE001 - recorded as the site's result
        steps["browser"] = f"FAILED {type(error).__name__}: {error}"[:300]
    finally:
        if browser:
            notes["alive"] = browser.process.poll() is None
            for log in Path(scratch).glob("ours-log/*/servoshell.log"):
                shutil.copy(log, folder / f"{engine}-{number}.log")
            browser.stop()
        shutil.rmtree(scratch, ignore_errors=True)
    (folder / f"{engine}-{number}.json").write_text(json.dumps(notes, indent=1, ensure_ascii=False), encoding="utf-8")
    return notes


def site(out: Path, position: int, url: str, rounds: int) -> str:
    folder = out / f"{position:03}"
    # A run that was broken off goes on where it was.
    if (folder / "done").exists():
        return f"{position}: done before"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    said = []
    follow = None
    for number in range(1, rounds + 1):
        # Which engine goes first changes with each round.
        for engine in ENGINES if number % 2 else ENGINES[::-1]:
            notes = visit(engine, position, url, folder, number, follow)
            if number == 1 and follow is None and notes.get("linkHref"):
                follow = urllib.parse.urlsplit(notes["linkHref"]).path
            times = notes.get("times") or {}
            said.append(f"{engine}{number} usable={times.get('usable')} load={times.get('load')}")
    (folder / "done").touch()
    return f"{position}: " + ", ".join(said)


def messages(log: Path) -> dict[str, bool]:
    """The console messages and the errors of the engine in a log, without what differs between visits,
    each with whether it is an error.

    servoshell prints a console message and then logs it too: the two are one message here.
    """
    found: dict[str, bool] = {}
    for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
        if line.startswith("[") or line.startswith("preck-"):
            if " ERROR " not in line and "panicked" not in line and "WebAssembly limit: " not in line:
                continue
        line = re.sub(r"\b[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z ", "", line)
        line, copy = re.subn(r"^\[ERROR servoshell::desktop::headless_window\] ", "", line)
        line = re.sub(r"^\[[^\]]*?(ERROR|WARN) ", r"\1 [", line)
        line = re.sub(r"(https?|blob|data|wss?):[^ )\"']+", "<url>", line)
        line = re.sub(r"0x[0-9a-f]+|\b[0-9]+\b", "N", line)  # keeps a milestone's name, such as 6d
        line = line.strip()
        if line:
            key = line[:240]
            found[key] = found.get(key, False) or bool(copy) or line.startswith(("Error at", "ERROR"))
    return found


def report(out: Path) -> None:
    columns = "engine\tseen\tusable\tload\ttext\telements\terrors\tlink\tdead\tcrashed\tprocesses\trss\tpss\tunread\trssEnd\tload1\tsearch\tsearchText\tsearchElements"
    columns += "\tlinkText\tlinkElements\tlinkPath"
    print(f"position\t{columns}")
    only: dict[str, set[int]] = {}
    # Each limit of WebAssembly that a visit met on Boa, with the positions (issue #2120).
    limits: dict[str, set[int]] = {}
    for folder in sorted(path for path in out.iterdir() if path.name.isdigit()):
        position = int(folder.name)
        said: dict[str, dict[str, bool]] = {}
        for engine in ENGINES:
            visits = [json.loads(path.read_text(encoding="utf-8")) for path in sorted(folder.glob(f"{engine}-?.json"))]
            said[engine] = {}
            for log in folder.glob(f"{engine}-?.log"):
                for message, error in messages(log).items():
                    said[engine][message] = said[engine].get(message, False) or error
            logs = [path.with_suffix(".log") for path in sorted(folder.glob(f"{engine}-?.json"))]
            crashed = [p.exists() and bool(CRASH.search(p.read_text(encoding="utf-8", errors="replace"))) for p in logs]
            early = [v.get("crashedEarly", c) for v, c in zip(visits, crashed)]
            values = []
            for key in ("seen", "usable", "load"):
                all_times = [None if c else (v.get("times") or {}).get(key) for v, c in zip(visits, early)]
                # The median, with a visit that never got there counted as the slowest.
                middle = statistics.median_low([LIMIT * 2 if t is None else t for t in all_times] or [LIMIT * 2])
                values.append("-" if middle > LIMIT else f"{middle:.1f}")
            first = visits[0] if visits else {}
            figures = first.get("figures") or {}
            errors = sum(said[engine].values())
            dead = sum(not v.get("alive", False) for v in visits)
            values += [figures.get("text", "-"), figures.get("elements", "-"), errors]
            values += [first.get("linkWorked", "-"), dead, sum(crashed)]
            for key in ("processes", "rss", "pss", "unread"):
                held = [v["memory"][key] for v in visits if v.get("memory")]
                values.append(statistics.median_low(held) if held else "-")
            values.append((first.get("memoryEnd") or {}).get("rss", "-"))
            loads = [v["loadavg"] for v in visits if "loadavg" in v]
            values.append(f"{statistics.median_low(loads):.1f}" if loads else "-")
            values.append(isinstance((first.get("steps") or {}).get("search"), list))
            for name in ("figuresSearch", "figuresLink"):
                after = first.get(name) or {}
                values += [after.get("text", "-"), after.get("elements", "-")]
            values.append(urllib.parse.urlsplit(first.get("linkHref") or "").path or "-")
            print("\t".join(str(value) for value in (position, engine, *values)))
        for message in said["boa"]:
            if "WebAssembly limit: " in message:
                limits.setdefault(message.partition("WebAssembly limit: ")[2], set()).add(position)
        for message in said["boa"].keys() - said["sm"].keys():
            only.setdefault(message, set()).add(position)
    print("\nLimits of WebAssembly that the Boa build met, with the positions:\n")
    for limit, where in sorted(limits.items()):
        print(f"{limit}\t{','.join(str(p) for p in sorted(where))}")
    if not limits:
        print("none")
    print("\nMessages that only the Boa build had, with the positions:\n")
    for message, where in sorted(only.items(), key=lambda item: (-len(item[1]), item[0])):
        print(f"{len(where)}\t{','.join(str(p) for p in sorted(where))}\t{message}")


def main() -> None:
    args = sys.argv[1:]
    options = {"--positions": "1-50", "--rounds": "3", "--jobs": "3"}
    for flag in options:
        if flag in args:
            index = args.index(flag)
            options[flag] = args[index + 1]
            del args[index : index + 2]
    if "--times" in args:
        args.remove("--times")
        os.environ["VISIT_TIMES_ONLY"] = "1"  # read by the worker processes
    only_report = "--report" in args
    if only_report:
        args.remove("--report")
    if len(args) != 1:
        sys.exit(__doc__)
    out = Path(args[0]).resolve()
    if only_report:
        report(out)
        return
    wanted = look.positions(options["--positions"])
    with open(SITES_CSV, newline="", encoding="utf-8") as handle:
        sites = [
            (int(row["position"]), f"https://{row['site']}/")
            for row in csv.DictReader(handle)
            if int(row["position"]) in wanted
        ]
    # Processes, not threads: each visit names its servoshell in the environment.
    with concurrent.futures.ProcessPoolExecutor(max_workers=int(options["--jobs"])) as pool:
        running = [pool.submit(site, out, position, url, int(options["--rounds"])) for position, url in sites]
        for done in concurrent.futures.as_completed(running):
            print(done.result(), flush=True)


if __name__ == "__main__":
    main()
