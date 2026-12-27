# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Closes a tab whose script never ends, and fails unless that script ends (issue #855). Linux only.

    python3 tests/boa/tab-close/run.py target/debug/servoshell [servoshell options]

With `--multiprocess` the pages run in content processes, and the same must hold (issue #1822).

First a tab with an idle page is closed, and the page's `pagehide` handler must still run: it sends a beacon to the
test's server.

Then a tab whose `pagehide` and `unload` handlers never end is closed: they must end, and another tab of the site must
still run script (issue #1391). The two tabs have a script thread each here; two tabs that share one are below, and in
`components/servo/tests/multiprocess/quit_handlers.rs`, which runs on SpiderMonkey.

The endless script is in a tab of its own, on an origin of its own, and is driven through WebDriver. That it runs,
and that it has ended, is read from the processor time of the program and of the processes it started: the script
ends without running its `finally`, so it cannot say so itself.

Then a tab opens a second one on its own thread with `window.open`, the second is closed, and the first must still run
script.

Last, a tab opens a second one the same way, whose `pagehide` handler changes the first one's document and never ends.
When the second is closed, the first must run script again, its mutation observer must hear of that change and of a
later one: on Boa an interrupt empties the microtask queue, and the observer's notification must not go with it.
"""

import http.server
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from collections.abc import Callable

TIMEOUT = 60
# The seconds that the hang monitor waits before it signals: EXIT_COMPONENT_WAIT in background_hang_monitor.rs.
EXIT_COMPONENT_WAIT = 3
# The seconds over which the processor time is measured, and the share of one processor that the endless script
# takes at least, and that the program without it takes at most.
SAMPLE = 2.0
BUSY = 0.7
QUIET = 0.3

PAGE = b"""<!doctype html>
<title>An endless script</title>
<script>
setTimeout(() => {
    console.log("B855 START");
    try {
        for (;;) {}
    } finally {
        console.log("B855 FAIL: the finally block ran");
    }
}, 100);
</script>
"""


IDLE = b"<!doctype html><title>A page that waits</title>"

# Never ends its last handlers (issue #1391).
STUCK = b"""<!doctype html>
<title>A page that does not let go</title>
<script>
for (const what of ["pagehide", "unload"]) {
    addEventListener(what, () => {
        navigator.sendBeacon("/stuck-started");
        for (;;) {}
    });
}
</script>
"""

# Says that it is closed.
LEAVING = b"""<!doctype html>
<title>A page that says goodbye</title>
<script>
addEventListener("pagehide", () => navigator.sendBeacon("/gone"));
</script>
"""

# Set when the beacon of the page above arrives.
GONE = threading.Event()

# Set when a last handler of the page that never ends them has started.
STUCK_STARTED = threading.Event()

# Opens a tab of its own origin, which runs on the same thread, and counts in its title while its script runs.
OPENER = b"""<!doctype html>
<title>0</title>
<script>
let count = 0;
setInterval(() => {
    document.title = String(++count);
}, 100);
window.open("/idle");
</script>
"""


# Counts in its title what its mutation observer has heard of, and opens a tab of its own origin that never lets go.
# The endless handler starts after a change of this page's document, so the notification of that change is queued
# when the handler is interrupted.
WATCHER = b"""<!doctype html>
<title>heard 0</title>
<body>
<div></div>
<script>
// Not the body: the parser adds the line break after this script to it, which the observer would count.
let heard = 0;
new MutationObserver((records) => {
    heard += records.length;
    document.title = "heard " + heard;
}).observe(document.querySelector("div"), { childList: true });
window.open("/holder");
</script>
"""

HOLDER = b"""<!doctype html>
<title>A page that changes its opener and does not let go</title>
<script>
addEventListener("pagehide", () => {
    opener.document.querySelector("div").append("leaving");
    for (;;) {}
});
</script>
"""


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        body = {"/idle": IDLE, "/stuck": STUCK, "/leaving": LEAVING, "/opener": OPENER, "/watcher": WATCHER, "/holder": HOLDER}.get(
            self.path, PAGE
        )
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self) -> None:
        if self.path == "/gone":
            GONE.set()
        if self.path == "/stuck-started":
            STUCK_STARTED.set()
        self.send_response(204)
        self.end_headers()

    def log_message(self, format: str, *args: object) -> None:
        pass


def serve() -> str:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}/"


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def call(url: str, method: str, body: object = None) -> object:
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(url, data=data, method=method, headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
            return json.load(response)["value"]
    except urllib.error.HTTPError as error:
        # The body says which error it is.
        raise OSError(f"{method} {url}: {error.code} {error.read().decode(errors='replace')[:600]}") from error


def processor_times(pid: int) -> dict[int, float]:
    """The seconds of processor time that the process, and each process below it, has taken."""
    parents = {}
    times = {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        try:
            with open(f"/proc/{name}/stat") as stat:
                # The fields after the program's name, which is in brackets: the parent is the 4th of the line, utime
                # and stime are the 14th and 15th.
                fields = stat.read().rsplit(")", 1)[1].split()
        except (FileNotFoundError, ProcessLookupError):
            continue  # It has ended since the directory was read.
        parents[int(name)] = int(fields[1])
        times[int(name)] = (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")
    if pid not in times:
        raise OSError("servoshell has ended")
    family = {pid}
    while below := {child for child, parent in parents.items() if parent in family} - family:
        family |= below
    return {member: times[member] for member in family}


def processor_share(pid: int) -> float:
    """The processor time that the program and its processes take over the next SAMPLE seconds, as a share of one
    processor. A process that ends in that time does not count."""
    before = processor_times(pid)
    time.sleep(SAMPLE)
    return sum(seconds - before.get(member, 0) for member, seconds in processor_times(pid).items()) / SAMPLE


def processor_share_of_the_first(pid: int) -> float:
    """The same of the program's first process alone."""
    before = processor_times(pid)[pid]
    time.sleep(SAMPLE)
    return (processor_times(pid)[pid] - before) / SAMPLE


def wait_for_share(pid: int, wanted: Callable[[float], bool]) -> tuple[bool, float]:
    deadline = time.monotonic() + TIMEOUT
    share = processor_share(pid)
    while not wanted(share) and time.monotonic() < deadline:
        share = processor_share(pid)
    return wanted(share), share


def check(driver: str, pid: int, page: str, in_processes: bool) -> str:
    """Gives what is wrong, or an empty text."""
    deadline = time.monotonic() + TIMEOUT
    while True:
        try:
            session = call(f"{driver}/session", "POST", {"capabilities": {}})["sessionId"]
            break
        except (urllib.error.URLError, ConnectionError):
            if time.monotonic() > deadline:
                return "WebDriver did not answer"
            time.sleep(0.2)
    base = f"{driver}/session/{session}"
    first = call(f"{base}/window", "GET")

    def open_tab(url: str) -> None:
        tab = call(f"{base}/window/new", "POST", {"type": "tab"})["handle"]
        call(f"{base}/window", "POST", {"handle": tab})
        call(f"{base}/url", "POST", {"url": url})

    open_tab(f"{page}leaving")
    # Closing a tab does not wait for its page (issue #1955), and the handler must be there.
    if not wait_for_title(base, "A page that says goodbye"):
        return "the page with the pagehide handler did not load"
    call(f"{base}/window", "DELETE")
    if not GONE.wait(TIMEOUT):
        return "the pagehide handler of a closed tab did not run"
    call(f"{base}/window", "POST", {"handle": first})

    # Two tabs of one site, one of them with last handlers that never end.
    call(f"{base}/url", "POST", {"url": f"{page}idle"})
    open_tab(f"{page}stuck")
    if not wait_for_title(base, "A page that does not let go"):
        return "the page with the endless last handlers did not load"
    call(f"{base}/window", "DELETE")
    call(f"{base}/window", "POST", {"handle": first})
    if not STUCK_STARTED.wait(TIMEOUT):
        return "the last handlers of a closed tab did not run"
    time.sleep(EXIT_COMPONENT_WAIT + 1)
    quiet, share = wait_for_share(pid, lambda share: share <= QUIET)
    if not quiet:
        return f"the last handlers of a closed tab go on: the program takes {share:.2f} of a processor"
    if call(f"{base}/execute/sync", "POST", {"script": "return 6 * 7", "args": []}) != 42:
        return "the other tab of the site no longer runs script"
    open_tab(page)

    busy, share = wait_for_share(pid, lambda share: share >= BUSY)
    if not busy:
        return f"the endless script did not run: the program took {share:.2f} of a processor"
    if in_processes and processor_share_of_the_first(pid) >= BUSY:
        return "the endless script runs in the first process, not in a content process"
    left = call(f"{base}/window", "DELETE")
    if left != [first]:
        return f"the tab was not closed: the windows are {left}"
    quiet, share = wait_for_share(pid, lambda share: share <= QUIET)
    if not quiet:
        return f"the script goes on after its tab was closed: the program takes {share:.2f} of a processor"
    return check_that_the_others_go_on(base, first, page) or check_that_observers_go_on(base, first, page)


def title_count(base: str) -> int:
    """The number that the script of the opening page has counted to."""
    return int(str(call(f"{base}/title", "GET")) or 0)


def check_that_the_others_go_on(base: str, first: str, page: str) -> str:
    """The first tab opens a second one, which runs on the same thread. Closing it must not end the first's."""
    call(f"{base}/window", "POST", {"handle": first})
    call(f"{base}/url", "POST", {"url": f"{page}opener"})
    deadline = time.monotonic() + TIMEOUT
    while len(handles := call(f"{base}/window/handles", "GET")) < 2:
        if time.monotonic() > deadline:
            return "the page did not open a second tab"
        time.sleep(0.2)
    second = next(handle for handle in handles if handle != first)
    call(f"{base}/window", "POST", {"handle": second})
    call(f"{base}/window", "DELETE")
    call(f"{base}/window", "POST", {"handle": first})
    # A thread that was told to exit is only signalled after a wait, so look after that time.
    time.sleep(EXIT_COMPONENT_WAIT + 1)
    # The script of the first tab still runs if its count still grows.
    before = title_count(base)
    time.sleep(1)
    if title_count(base) <= before:
        return "the tab that opened the closed one no longer runs script"
    return ""


def open_from(base: str, first: str, url: str) -> str:
    """Loads `url` in the first tab, and gives the handle of the tab that the page opens."""
    call(f"{base}/window", "POST", {"handle": first})
    before = call(f"{base}/window/handles", "GET")
    call(f"{base}/url", "POST", {"url": url})
    deadline = time.monotonic() + TIMEOUT
    while not (new := [handle for handle in call(f"{base}/window/handles", "GET") if handle not in before]):
        if time.monotonic() > deadline:
            return ""
        time.sleep(0.2)
    return new[0]


def wait_for_title(base: str, wanted: str) -> bool:
    deadline = time.monotonic() + TIMEOUT
    while call(f"{base}/title", "GET") != wanted:
        if time.monotonic() > deadline:
            return False
        time.sleep(0.2)
    return True


def check_that_observers_go_on(base: str, first: str, page: str) -> str:
    """Closing a tab with an endless `pagehide` must not leave the observers of the tab that opened it unnotified."""
    second = open_from(base, first, f"{page}watcher")
    if not second:
        return "the page did not open a second tab"
    call(f"{base}/window", "POST", {"handle": second})
    # The tab is closed after its page has loaded, so that its handler is there.
    if not wait_for_title(base, "A page that changes its opener and does not let go"):
        return "the second tab did not load"
    call(f"{base}/window", "DELETE")
    call(f"{base}/window", "POST", {"handle": first})
    if not wait_for_title(base, "heard 1"):
        return "the observer did not hear of what the closed page changed"
    call(f"{base}/execute/sync", "POST", {"script": "document.querySelector('div').append('later')", "args": []})
    if not wait_for_title(base, "heard 2"):
        return "the observer hears of nothing after the endless handler was ended"
    return ""


def main() -> int:
    arguments = sys.argv[1:]
    page = serve()
    port = free_port()
    with tempfile.TemporaryFile("w+") as log:
        program = subprocess.Popen(
            [arguments[0], "--headless", f"--webdriver={port}", *arguments[1:], "about:blank"],
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        try:
            problem = check(f"http://127.0.0.1:{port}", program.pid, page, "--multiprocess" in arguments)
            if not problem and program.poll() is not None:
                problem = f"servoshell ended with status {program.returncode}"
        except (OSError, urllib.error.URLError) as error:
            problem = f"WebDriver: {error}"
        finally:
            program.kill()
            program.wait()
        log.seek(0)
        output = log.read()
    for wrong in ("B855 FAIL", "panicked"):
        if not problem and wrong in output:
            problem = f"the log holds {wrong!r}"
    if not problem and "B855 START" not in output:
        problem = "the page did not say that its script started"
    if problem:
        print(output[-6000:])
        print(f"tab-close {arguments[1:]}: {problem}")
        return 1
    print(f"tab-close {arguments[1:]}: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
