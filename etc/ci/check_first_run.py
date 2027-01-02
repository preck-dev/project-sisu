# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Counts the requests of the browser window before and after the first-run screen.

Usage, in a display: check_first_run.py <preck-shell>
It needs `strace` and `xdotool`.

A server of this program's own, on the loopback address, counts the connections made to it. The
window is started with that address in six ways:

0. on a new profile that the command line names: no screen is shown and the page is asked for;
1. on a new profile with --first-run, and left with the screen open: not one connection, and no profile folder.
   A second start on that profile shows no screen, asks the first one to the front and ends;
2. on a new profile with --check-first-run, which goes through the screen and on to the window:
   not one connection until the screen is finished, and the page is asked for after it;
3. with --first-run on a profile with a record of the screen: the page is asked for. This is the
   control of the first: the same start does connect where nothing stands before the window.

4. as a person starts it, with no option, on an account with no profile (issue #2667): the
   screen asks for the search engine alone. Under `strace`, while it is open: not one connection,
   no internet socket and no profile folder. Then the keys go on with one press of "Start
   browsing": the page is asked for, and the next start shows no screen.
5. the same, and the screen is closed: the default is kept, the page is asked for, and the next
   start shows no screen.

In 4 and 5 two more starts come while the screen is open, each with an address of its own: they
end, nothing is asked of the server, and all three addresses are asked for afterwards.

The computer's other connections are not counted here.
"""

import ctypes
import http.server
import json
import os
import re
import shutil
import signal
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
    paths: list[str]

    def get_request(self):
        self.connections += 1
        return super().get_request()


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        assert isinstance(self.server, Server)
        self.server.paths.append(self.path)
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

    def __init__(self, server: Server, arguments: list[str], environment: dict[str, str] | None = None) -> None:
        self.server = server
        # The connections counted when each line was printed.
        self.seen: dict[str, int] = {}
        self.process = subprocess.Popen(
            arguments, stderr=subprocess.PIPE, text=True, env=environment, start_new_session=True
        )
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
        # The screen is a program that this one started, and under `strace` so is the window.
        try:
            os.killpg(self.process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        self.process.wait()


def screen_window() -> int:
    """The window of the screen, by its title."""
    found = subprocess.run(
        ["xdotool", "search", "--sync", "--onlyvisible", "--name", "^Before you start"],
        capture_output=True,
        text=True,
        timeout=WAIT,
        check=True,
    )
    return int(found.stdout.split()[0])


def go_on() -> None:
    """From the heading, Shift+Tab goes to the last stop, "Start browsing"."""
    window = str(screen_window())
    subprocess.run(["xdotool", "windowfocus", "--sync", window], check=True)
    for key in ["shift+Tab", "Return"]:
        subprocess.run(["xdotool", "key", key], check=True)
        time.sleep(1)


class ClientMessage(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int),
        ("serial", ctypes.c_ulong),
        ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p),
        ("window", ctypes.c_ulong),
        ("message_type", ctypes.c_ulong),
        ("format", ctypes.c_int),
        ("data", ctypes.c_long * 5),
    ]


class Event(ctypes.Union):
    _fields_ = [("message", ClientMessage), ("pad", ctypes.c_long * 24)]


def close_screen() -> None:
    """What the close button of a window does: WM_DELETE_WINDOW. There is no window manager here
    to do it, and `xdotool` only destroys a window."""
    window = screen_window()
    x11 = ctypes.CDLL("libX11.so.6")
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XInternAtom.restype = ctypes.c_ulong
    x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
    x11.XSendEvent.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_long, ctypes.c_void_p]
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    display = x11.XOpenDisplay(None)
    event = Event()
    event.message.type = 33  # ClientMessage
    event.message.window = window
    event.message.message_type = x11.XInternAtom(display, b"WM_PROTOCOLS", 0)
    event.message.format = 32
    event.message.data[0] = x11.XInternAtom(display, b"WM_DELETE_WINDOW", 0)
    x11.XSendEvent(display, window, 0, 0, ctypes.byref(event))
    x11.XCloseDisplay(display)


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
        made.paths = []
        threading.Thread(target=made.serve_forever, daemon=True).start()
        return made, f"http://127.0.0.1:{made.server_address[1]}/"

    # 0. A normal start.
    counting, address = server()
    window = Window(counting, [shell, "--profile", str(directory / "normal"), address])
    check(window.until(lambda: counting.connections > 0), "a start with a named profile asks for the page")
    time.sleep(LEFT_OPEN)
    check(OPEN not in window.seen, "a start with a named profile shows no screen")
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

    # 4 and 5. A start as a person's, on an account with no profile.
    engines = Path(__file__).parents[2] / "preck/shell/src/search_engines.rs"
    found = re.search(r'const DEFAULT: &str = "([^"]+)"', engines.read_text())
    if found is None:
        sys.exit(f"no DEFAULT in {engines}")
    default = found[1]
    for name, leave in [("go on", go_on), ("close", close_screen)]:
        counting, address = server()
        home = directory / name.replace(" ", "-")
        home.mkdir()
        environment = os.environ | {"HOME": str(home), "XDG_DATA_HOME": str(home)}
        profile = home / "web-browser"
        trace = directory / f"{home.name}.trace"
        traced = ["strace", "-f", "-qq", "-e", "trace=network", "-o", str(trace)]
        window = Window(counting, [*traced, shell, address], environment)
        check(window.until(lambda: OPEN in window.seen), f"{name}: the screen opens at a first start")
        time.sleep(LEFT_OPEN)
        check(window.process.poll() is None, f"{name}: the screen stays open")
        check(counting.connections == 0, f"{name}: no request while it is open ({counting.connections})")
        check("AF_INET" not in trace.read_text(), f"{name}: no internet socket while it is open")
        check(not profile.exists(), f"{name}: nothing is written while it is open")
        # Two more starts, each with an address of its own (issue #2745).
        for later in ["second", "third"]:
            other = Window(counting, [shell, address + later], environment)
            check(other.until(lambda: other.process.poll() is not None), f"{name}: the {later} start ends")
            other.end()
            check(ALREADY in other.seen, f"{name}: and says that the screen is open")
        check(window.until(lambda: ASKED in window.seen), f"{name}: the screen is asked to the front")
        check(counting.connections == 0 and not profile.exists(), f"{name}: nothing asked and nothing written")
        leave()
        wanted = {"/", "/second", "/third"}
        arrived = window.until(lambda: wanted <= set(counting.paths))
        check(arrived, f"{name}: every address opens after it ({counting.paths})")
        check(window.until(lambda: counting.connections > 0), f"{name}: the given address opens after it")
        check(window.seen.get(FINISHED) == 0, f"{name}: no request before it ({window.seen.get(FINISHED)})")
        check(not (profile / "first-run.json").exists(), f"{name}: no record of any acceptance")
        window.end()
        try:
            settings = (profile / "settings.json").read_text()
        except FileNotFoundError:
            settings = ""
        check(bool(settings) and json.loads(settings) is not None, f"{name}: the settings are written")
        if leave is close_screen:
            # Nothing was chosen, so the setting follows the default when that changes.
            check("search.engine" not in settings, f"{name}: no engine is written as a choice")
        else:
            written = "search.engine" in settings and f'"{default}"' in settings
            check(written, f"{name}: the chosen engine is written")

        counting, address = server()
        window = Window(counting, [shell, address], environment)
        check(window.until(lambda: counting.connections > 0), f"{name}: the next start asks for the page")
        check(OPEN not in window.seen, f"{name}: and does not ask again")
        window.end()

    shutil.rmtree(directory, ignore_errors=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
