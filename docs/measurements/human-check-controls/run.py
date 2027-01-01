# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Answers a page of our own, with the kinds of controls a robot check uses, by the system's mouse (#2680).

Windows only, and it moves the mouse: run it on a machine that nobody is using, such as a job by hand
(docs/checks.md, "Jobs by hand"). It downloads the published window, opens index.html in it and then in
Edge, drags, clicks, and writes what the page saw to results.json, with a picture of each.
"""

import ctypes
import hashlib
import http.server
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
import zipfile
from ctypes import wintypes

HERE = pathlib.Path(__file__).resolve().parent
RESULTS = pathlib.Path(os.environ.get("JOB_RESULTS") or "results").resolve()
DOWNLOAD = "https://github.com/preck-dev/project-sisu/releases/download/v0.9.0/shell-0.9.0-windows-x64.zip"
SUM = "b0910dc07a066d769fb4bc3c90e2be1a28afcc5a6a36e7de5a9e82086c4841f3"
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"

reports = []
asked = []


def worker_source() -> str:
    """The proof of work that ask.html builds into a blob, served here as a file as well."""
    text = (HERE / "ask.html").read_text(encoding="utf-8")
    return text.split("const work = `", 1)[1].split("`;", 1)[0]


class Server(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        name = self.path.split("?")[0].lstrip("/") or "index.html"
        asked.append(name)
        if name in ("index.html", "ask.html"):
            body, kind = (HERE / name).read_bytes(), "text/html; charset=utf-8"
        elif name == "work.js":
            body, kind = worker_source().encode(), "text/javascript"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self) -> None:
        reports.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
        self.send_response(204)
        self.end_headers()

    def log_message(self, *args: object) -> None:
        pass


def wait_for(names: list[str], seconds: float) -> bool:
    end = time.time() + seconds
    while time.time() < end:
        if set(names) <= {r["name"] for r in reports}:
            return True
        time.sleep(0.1)
    return False


def page_window() -> int | None:
    """The visible window whose title is the page's."""
    user32 = ctypes.windll.user32
    found = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def each(handle: int, _: int) -> bool:
        title = ctypes.create_unicode_buffer(400)
        user32.GetWindowTextW(handle, title, 400)
        if user32.IsWindowVisible(handle) and title.value.startswith("controls"):
            found.append(handle)
        return True

    user32.EnumWindows(each, 0)
    return found[0] if found else None


def move(x: int, y: int) -> None:
    ctypes.windll.user32.SetCursorPos(x, y)
    ctypes.windll.user32.mouse_event(1, 0, 0, 0, 0)
    time.sleep(0.03)


def button(down: bool) -> None:
    ctypes.windll.user32.mouse_event(2 if down else 4, 0, 0, 0, 0)
    time.sleep(0.1)


def picture(name: str) -> None:
    script = (
        "Add-Type -AssemblyName System.Drawing; $b = New-Object System.Drawing.Bitmap 1024, 720; "
        "$g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); "
        f"$b.Save('{RESULTS / name}.png')"
    )
    subprocess.run(["powershell", "-NoProfile", "-Command", script], check=False)


def answer(label: str, command: list[str]) -> dict[str, object]:
    user32 = ctypes.windll.user32
    reports.clear()
    asked.clear()
    seen = {}
    browser = subprocess.Popen(command)
    try:
        end = time.time() + 60
        while not page_window() and time.time() < end:
            time.sleep(0.5)
        window = page_window()
        if not window:
            seen["failed"] = "no window with the page's title"
        else:
            # On top of all others, and in front.
            user32.SetWindowPos(wintypes.HWND(window), wintypes.HWND(-1), 0, 0, 1024, 720, 0x40)
            user32.SetForegroundWindow(wintypes.HWND(window))
            seen["workers_answered"] = wait_for(["frame", "work-blob", "work-file"], 120)
            time.sleep(1)
            for x in (300, 320, 340):
                move(x, 400)
            # A cursor that rested over the window is reported too: let the last movement arrive.
            time.sleep(2)
            if wait_for(["mouse-at"], 10):
                answer_controls(seen)
            else:
                seen["failed"] = "the frame saw no movement of the mouse"
        picture(label)
    finally:
        seen["reports"] = list(reports)
        seen["asked"] = sorted(set(asked))
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(browser.pid)], check=False, capture_output=True)
        time.sleep(3)
    return seen


def answer_controls(seen: dict[str, object]) -> None:
    at = [r["value"] for r in reports if r["name"] == "mouse-at"][-1]
    seen["pixel_ratio"] = at[2]
    # The last movement was the last of the three above.
    left, top = 340 - at[0], 400 - at[1]
    seen["frame_on_screen"] = [left, top]
    for name, y in (("pointer", 65), ("mouse", 165)):
        for where, to in (("inside", 345), ("outside", 650)):
            reports.append({"name": "step", "value": f"{name} slider, released {where} the frame"})
            move(left + 75, top + y)
            button(True)
            for step in range(1, 31):
                move(left + 75 + (to - 75) * step // 30, top + y)
            button(False)
            time.sleep(1)
    reports.append({"name": "step", "value": "box"})
    move(left + 70, top + 250)
    button(True)
    button(False)
    time.sleep(1)


def main() -> None:
    RESULTS.mkdir(parents=True, exist_ok=True)
    ctypes.windll.user32.SetProcessDPIAware()
    temp = pathlib.Path(tempfile.mkdtemp())
    archive = temp / "window.zip"
    urllib.request.urlretrieve(DOWNLOAD, archive)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != SUM:
        sys.exit("the download is not the published one")
    zipfile.ZipFile(archive).extractall(temp / "window")
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://localhost:{server.server_port}/"
    ours = [str(temp / "window" / "preck-shell.exe"), "--profile", str(temp / "ours"), url]
    edge = [EDGE, f"--user-data-dir={temp / 'edge'}", "--no-first-run", "--no-default-browser-check", url]
    results = {
        "screen": [ctypes.windll.user32.GetSystemMetrics(0), ctypes.windll.user32.GetSystemMetrics(1)],
        "ours": answer("ours", ours),
        "edge": answer("edge", edge),
    }
    text = json.dumps(results, indent=1)
    (RESULTS / "results.json").write_text(text, encoding="utf-8")
    print(text)
    shutil.rmtree(temp, ignore_errors=True)


if __name__ == "__main__":
    main()
