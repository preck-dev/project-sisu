# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Counts the requests of the browser window before and after the first-run screen.

Usage, in a display: check_first_run.py <preck-shell>

A server of this program's own, on the loopback address, counts the connections made to it. The
window is started with that address in four ways:

0. on a new profile as a person starts it: the screen is off by default, so none is shown and
   the page is asked for;
1. on a new profile with --first-run, and left with the screen open: not one connection, and no profile folder.
   A second start on that profile shows no screen, asks the first one to the front and ends;
2. on a new profile with --check-first-run, which goes through the screen and on to the window:
   not one connection until the screen is finished, and the page is asked for after it;
3. with --first-run on a profile with a record of the screen: the page is asked for. This is the
   control of the first: the same start does connect where nothing stands before the window.

The computer's other connections are not counted here.
"""

import http.server
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any

OPEN = "preck-shell: first-run: the screen is open"
FINISHED = "preck-shell: first-run: finished"
ALREADY = "preck-shell: first-run: the screen is already open for this profile"
ASKED = "preck-shell: first-run: another start asked for the screen"
# How long the screen is left open, and how long a page may take to be asked for.
LEFT_OPEN = 10
WAIT = 90


class Server(http.server.ThreadingHTTPServer):
    connections = 0

    def get_request(self):
        self.connections += 1
        return super().get_request()


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        body = b"<!doctype html><title>Page</title>A page."
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: Any) -> None:
        pass


class Window:
    """The program, with what it prints read as it comes."""

    def __init__(self, server: Server, arguments: list[str]) -> None:
        self.server = server
        # The connections counted when each line was printed.
        self.seen: dict[str, int] = {}
        self.process = subprocess.Popen(arguments, stderr=subprocess.PIPE, text=True)
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()

    def read(self) -> None:
        assert self.process.stderr is not None
        for line in self.process.stderr:
            sys.stderr.write(line)
            self.seen[line.strip()] = self.server.connections

    def until(self, done) -> bool:
        end = time.monotonic() + WAIT
        while time.monotonic() < end:
            if done():
                return True
            if self.process.poll() is not None:
                self.reader.join()
                return done()
            time.sleep(0.1)
        return False

    def end(self) -> None:
        # The screen is a program that this one started.
        subprocess.run(["pkill", "-KILL", "-P", str(self.process.pid)], check=False)
        self.process.kill()
        self.process.wait()


def main(shell: str) -> int:
    failed: list[str] = []

    def check(holds: bool, what: str) -> None:
        print(("ok: " if holds else "FAILED: ") + what)
        if not holds:
            failed.append(what)

    directory = Path(tempfile.mkdtemp())
    record = Path(__file__).resolve().parents[2] / "preck/shell/tests/data/first-run.json"

    def server() -> tuple[Server, str]:
        made = Server(("127.0.0.1", 0), Page)
        threading.Thread(target=made.serve_forever, daemon=True).start()
        return made, f"http://127.0.0.1:{made.server_address[1]}/"

    # 0. A normal start.
    counting, address = server()
    window = Window(counting, [shell, "--profile", str(directory / "normal"), address])
    check(window.until(lambda: counting.connections > 0), "a normal start asks for the page")
    time.sleep(LEFT_OPEN)
    check(OPEN not in window.seen, "a normal start shows no screen")
    window.end()

    # 1. The screen is left open.
    counting, address = server()
    profile = directory / "open"
    window = Window(counting, [shell, "--first-run", "--profile", str(profile), address])
    check(window.until(lambda: OPEN in window.seen), "the screen opens on a new profile")
    time.sleep(LEFT_OPEN)
    check(window.process.poll() is None, "the screen stays open")
    check(counting.connections == 0, f"no request while the screen is open ({counting.connections})")
    check(not profile.exists(), "nothing is written while the screen is open")
    second = Window(counting, [shell, "--first-run", "--profile", str(profile), address])
    check(second.until(lambda: second.process.poll() is not None), "a second start ends")
    second.end()
    check(second.process.returncode == 0, f"with exit code 0 ({second.process.returncode})")
    check(ALREADY in second.seen, "and says that the screen is open")
    check(OPEN not in second.seen, "and shows no screen of its own")
    check(window.until(lambda: ASKED in window.seen), "the first screen is asked to the front")
    check(window.process.poll() is None, "and stays open")
    check(counting.connections == 0 and not profile.exists(), "with no request and nothing written")
    window.end()

    # 2. The screen is finished.
    counting, address = server()
    profile = directory / "finished"
    picture = directory / "picture.png"
    window = Window(
        counting,
        [shell, "--profile", str(profile), "--check-first-run", "--screenshot", str(picture), address],
    )
    check(window.until(lambda: window.process.poll() is not None), "the check of the screen ends")
    window.end()
    check(window.process.returncode == 0, f"with exit code 0 ({window.process.returncode})")
    check(window.seen.get(FINISHED) == 0, f"no request until the screen is finished ({window.seen.get(FINISHED)})")
    check(counting.connections > 0, "the page is asked for after it")
    check(not (profile / "first-run.json").exists(), "a check writes no record")

    # 3. The control: a profile with a record.
    counting, address = server()
    profile = directory / "recorded"
    profile.mkdir(mode=0o700)
    shutil.copy(record, profile / "first-run.json")
    window = Window(counting, [shell, "--first-run", "--profile", str(profile), address])
    check(window.until(lambda: counting.connections > 0), "with a record the page is asked for")
    check(OPEN not in window.seen, "and no screen is shown")
    window.end()

    shutil.rmtree(directory, ignore_errors=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
