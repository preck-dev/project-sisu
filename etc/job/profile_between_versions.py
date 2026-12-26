#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""A profile that the last release wrote, opened by the new program, and back again (issue #1751). Windows.

    profile_between_versions.py OLD_EXE NEW_EXE RESULTS

What is written is written by the programs themselves: a bookmark, a place in the settings, the tabs of last
time, the history, a cookie and `localStorage`. By hand come only one more bookmark, a theme and a palette, in
the form of the old program's files. A window is closed as a person closes it (WM_CLOSE).
"""

import http.server
import json
import os
import pathlib
import shutil
import subprocess
import sys
import threading
import time
import urllib.parse

OLD, NEW = (str(pathlib.Path(name).resolve()) for name in sys.argv[1:3])
RESULTS = pathlib.Path(sys.argv[3]).resolve()
WORK = pathlib.Path(os.environ.get("RUNNER_TEMP", ".")).resolve() / "between-versions"
KEPT = ("bookmarks.json", "history.json", "settings.json", "last-tabs.txt", "downloads.json", "version")
PAGE = """<!DOCTYPE html><meta charset="utf-8"><title>Visit {name}</title><p>{name}<script>
const had = new URLSearchParams({{name: "{name}", cookie: document.cookie, stored: localStorage.getItem("kept") || ""}});
document.cookie = "kept=yes; Max-Age=864000; Path=/";
localStorage.setItem("kept", "yes");
fetch("/report?" + had).catch(() => 0);
</script>"""

reports: dict[str, dict[str, str]] = {}
failures: list[str] = []


class Pages(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        url = urllib.parse.urlsplit(self.path)
        kind, extra = "text/html; charset=utf-8", {}
        if url.path == "/report":
            said = dict(urllib.parse.parse_qsl(url.query, keep_blank_values=True))
            reports[said["name"]] = said
            body = b"ok"
        elif url.path == "/kept.bin":
            body, kind = b"kept" * 1000, "application/octet-stream"
            extra = {"Content-Disposition": 'attachment; filename="kept.bin"'}
        elif url.path == "/favicon.ico":
            self.send_error(404)
            return
        else:
            body = PAGE.format(name=url.path.strip("/")).encode()
        self.send_response(200)
        for name, value in {"Content-Type": kind, "Content-Length": str(len(body)), **extra}.items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: object) -> None:
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages)
threading.Thread(target=server.serve_forever, daemon=True).start()
ORIGIN = f"http://127.0.0.1:{server.server_port}"


def verdict(good: bool, what: str) -> None:
    print(("ok    " if good else "FAIL  ") + what, flush=True)
    if not good:
        failures.append(what)


def version(program: str) -> str:
    return "0.5.1" if program == OLD else "new"


def check(program: str, profile: pathlib.Path, *options: str, what: str) -> None:
    """A page test of the program's own."""
    log = RESULTS / f"{what}.log"
    with log.open("wb") as out:
        try:
            code = subprocess.run(
                [program, *options, "--profile", str(profile)], stdout=out, stderr=subprocess.STDOUT, timeout=240
            ).returncode
        except subprocess.TimeoutExpired:
            code = -1
    verdict(code == 0, f"{version(program)} {' '.join(options[:1])}: exit code {code} ({what})")
    if code != 0:
        print(log.read_text(encoding="utf-8", errors="replace")[-1500:])


def close(window: subprocess.Popen, what: str) -> None:
    time.sleep(3)
    subprocess.run(["taskkill", "/PID", str(window.pid)], capture_output=True)
    try:
        code = window.wait(60)
    except subprocess.TimeoutExpired:
        window.kill()
        window.wait()
        code = -1
    verdict(code == 0, f"{what}: the window was closed and the program ended ({code})")


def visit(program: str, profile: pathlib.Path, name: str, returning: bool) -> None:
    """A start on a page of the server. `returning`: the site must find what it kept at the last visit."""
    what = f"{version(program)} on /{name}"
    with (RESULTS / f"visit-{name}.log").open("wb") as out:
        window = subprocess.Popen(
            [program, "--profile", str(profile), f"{ORIGIN}/{name}"], stdout=out, stderr=subprocess.STDOUT
        )
        until = time.monotonic() + 90
        while name not in reports and time.monotonic() < until:
            time.sleep(0.2)
        said = reports.get(name)
        verdict(said is not None, f"{what}: the page ran")
        if said:
            wanted = ("kept=yes", "yes") if returning else ("", "")
            verdict((said["cookie"], said["stored"]) == wanted, f"{what}: the site found {said}")
        close(window, what)


def read(profile: pathlib.Path, name: str) -> dict:
    try:
        return json.loads((profile / name).read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        return {"error": str(error)}


def keep(profile: pathlib.Path, stage: str) -> None:
    for name in KEPT:
        if (profile / name).is_file():
            (RESULTS / "files" / stage).mkdir(parents=True, exist_ok=True)
            shutil.copy(profile / name, RESULTS / "files" / stage / name)


def holds(profile: pathlib.Path, when: str, visited: list[str]) -> None:
    """The lists of the profile are whole."""
    marks = [item.get("url") for item in read(profile, "bookmarks.json").get("items", [])]
    verdict("https://second.example.org/" in marks, f"{when}: the bookmark is there ({len(marks)} in all)")
    pages = [page["url"] for page in read(profile, "history.json").get("pages", [])]
    missing = [name for name in visited if f"{ORIGIN}/{name}" not in pages]
    verdict(not missing, f"{when}: the history has the visits {visited}, missing {missing}")
    values = read(profile, "settings.json").get("values", {})
    verdict(
        values.get("appearance.palette") == "birch" and values.get("appearance.theme") == "dark",
        f"{when}: the settings are there ({sorted(values)})",
    )
    layout = (profile / "version").read_text(encoding="utf-8").strip()
    verdict(layout == "1", f"{when}: the folder's layout is {layout}")


shutil.rmtree(WORK, ignore_errors=True)
WORK.mkdir(parents=True)
RESULTS.mkdir(parents=True, exist_ok=True)
for program in (OLD, NEW):
    print(subprocess.run([program, "--version"], capture_output=True, text=True, timeout=60).stdout.strip())

print("== 0.5.1 writes a profile")
main, typing = WORK / "main", WORK / "typing"
check(OLD, main, "--check-place", what="1-old-place")
settings = read(main, "settings.json")
settings.setdefault("values", {}).update({"appearance.palette": "birch", "appearance.theme": "dark"})
(main / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
second = {"type": "link", "title": "Second", "url": "https://second.example.org/", "added": 1798200000}
marks = {"form": 1, "items": [second]}
(main / "bookmarks.json").write_text(json.dumps(marks), encoding="utf-8")
visit(OLD, main, "first", returning=False)
visit(OLD, main, "again", returning=True)
with (RESULTS / "download.log").open("wb") as out:
    loading = subprocess.Popen(
        [OLD, "--profile", str(main), "--downloads-folder", str(WORK / "files"), f"{ORIGIN}/kept.bin"],
        stdout=out,
        stderr=subprocess.STDOUT,
    )
    until = time.monotonic() + 60
    while not (WORK / "files" / "kept.bin").is_file() and time.monotonic() < until:
        time.sleep(0.2)
    close(loading, "0.5.1 with a download")
listed = "kept.bin" in json.dumps(read(main, "downloads.json"))
print(f"note: 0.5.1 listed the download: {listed}")
shutil.copytree(main, typing)
check(OLD, typing, "--check-typing", what="2-old-typing")
check(OLD, main, "--check-tabs", what="3-old-tabs")
holds(main, "written by 0.5.1", ["first", "again"])
keep(main, "1-old")

print("== the new program on that profile")
check(NEW, main, "--check-tabs-again", "--screenshot", str(RESULTS / "new-tabs.png"), what="4-new-tabs-again")
check(NEW, main, "--check-tabs-restarted", "--screenshot", str(RESULTS / "new-restarted.png"), what="5-new-restarted")
visit(NEW, main, "new", returning=True)
visit(NEW, main, "newer", returning=True)
holds(main, "after the new program", ["first", "again", "new", "newer"])
if listed:
    verdict("kept.bin" in json.dumps(read(main, "downloads.json")), "after the new program: the download is listed")
keep(main, "2-new")
check(NEW, typing, "--check-typing", what="6-new-typing")
marks_now = [item.get("url") for item in read(typing, "bookmarks.json").get("items", [])]
verdict("https://second.example.org/" in marks_now, f"the new program kept the bookmarks: {marks_now}")

print("== back to 0.5.1")
visit(OLD, main, "back", returning=True)
holds(main, "back in 0.5.1", ["first", "again", "new", "newer", "back"])
if listed:
    verdict("kept.bin" in json.dumps(read(main, "downloads.json")), "back in 0.5.1: the download is listed")
keep(main, "3-back")
back = WORK / "back"
check(NEW, back, "--check-tabs", what="7-new-tabs")
check(OLD, back, "--check-tabs-again", "--screenshot", str(RESULTS / "old-tabs.png"), what="8-old-tabs-again")

if OLD == NEW:
    print(f"the control ends here: {failures or 'nothing failed'}")
    sys.exit(1 if failures else 0)

print("== two windows of the new program, then 0.5.1")
two = WORK / "two"
log = RESULTS / "9-new-two-windows.log"
with log.open("wb") as out:
    window = subprocess.Popen(
        [NEW, "--check-tabs-windows", "--profile", str(two)], stdout=out, stderr=subprocess.STDOUT
    )
    until = time.monotonic() + 200
    while b"the check passed" not in log.read_bytes() and window.poll() is None and time.monotonic() < until:
        time.sleep(0.5)
    verdict(b"the check passed" in log.read_bytes(), "the new program wrote the tabs of two windows")
    window.kill()
    window.wait()
keep(two, "4-two-new")
before = (two / "last-tabs.txt").read_text(encoding="utf-8").splitlines()
verdict("" in before and len([line for line in before if line]) == 3, f"two windows in the file: {len(before)} lines")
with (RESULTS / "10-old-two-windows.log").open("wb") as out:
    window = subprocess.Popen([OLD, "--profile", str(two)], stdout=out, stderr=subprocess.STDOUT)
    time.sleep(20)
    verdict(window.poll() is None, "0.5.1 opens the tabs of two windows")
    close(window, "0.5.1 with the tabs of two windows")
keep(two, "5-two-old")
after = (two / "last-tabs.txt").read_text(encoding="utf-8").splitlines()
still = [line for line in after if line]
verdict(sorted(still) == sorted(line for line in before if line), f"0.5.1 kept the three tabs: {len(after)} lines")

print(f"{len(failures)} failed")
for what in failures:
    print("  " + what)
sys.exit(1 if failures else 0)
