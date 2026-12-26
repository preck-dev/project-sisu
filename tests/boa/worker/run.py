# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Starts and ends dedicated workers, and fails unless they run and end (issue #1827). Linux only.

    python3 tests/boa/worker/run.py target/debug/servoshell [servoshell options]

With `--multiprocess` the workers run in content processes, and the same must hold.

What a worker does is read from what it asks the test's server for, and whether it has ended from the names of the
threads of the program and of the processes it started (a worker's begins with "WW:").

1. A worker imports a script, and imports again with a value that this script gave it.
2. A worker in an endless loop is terminated: its thread must be gone within a second.
3. A page whose worker is in an endless loop is closed: the same.
4. A thousand workers, half of which close themselves and half of which are terminated at once: no thread of theirs
   may be left, and each of them says that no DOM object of its heap was left (a debug build's count).
5. A worker whose thread panics takes down its page, as a panic in the page's own script does, and nothing else:
   the program goes on, and a page of another site still starts workers. That worker too says that no DOM object was
   left, although the panic came out of its running script.
6. A module worker runs with what its static import brings, `importScripts` throws a `TypeError` there, and it ends
   with no DOM object left.
7. A module worker in an endless loop is terminated: its thread must be gone within a second.
"""

import collections
import http.server
import os
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Callable
from typing import IO

TIMEOUT = 600
# The seconds within which the thread of a worker that is ended must be gone.
END_LIMIT = 1.0
# The seconds the lines of the ended workers may take to reach the log: with `--multiprocess` the main process passes
# them on.
LOG_LIMIT = 5.0
BATCHES = 20
BATCH = 50
# The workers that end before the program is stopped: two endless ones, the thousand, the one that panics, the one
# after it, the module worker and the endless module worker.
ENDED = 2 + BATCHES * BATCH + 1 + 1 + 1 + 1

MAIN = """<!doctype html>
<title>Workers</title>
<script>
const BATCHES = 0, BATCH = 0;  // Filled in by the program.
const say = what => fetch("/said/" + what);
const heard = async (what, count = 1) => {
    while (Number(await (await fetch("/count/" + what)).text()) < count) {
        await new Promise(resolve => setTimeout(resolve, 20));
    }
};
// Long enough for a script to be in its loop.
const pause = () => new Promise(resolve => setTimeout(resolve, 500));

async function run() {
    new Worker("/imports.js");
    await heard("imported-42");

    const endless = new Worker("/endless.js?terminated");
    await heard("looping-terminated");
    await pause();
    endless.terminate();
    await say("terminate-called");
    await heard("terminate-checked");

    const child = window.open("/child");
    await heard("looping-closed");
    await pause();
    child.close();
    await say("close-called");
    await heard("close-checked");

    for (let batch = 1; batch <= BATCHES; batch++) {
        for (let i = 0; i < BATCH; i++) {
            if (i % 2) {
                new Worker("/closes.js");
            } else {
                new Worker("/endless.js?many").terminate();
            }
        }
        await heard("closes", batch * BATCH / 2);
    }
    await say("all-started");
    await heard("thousand-checked");

    // A page of another site, so that it has a script thread of its own: a worker's panic ends its page.
    window.open(`http://localhost:${location.port}/panics`, "_blank", "noopener");
    await heard("panicking");
    await say("panic-called");
    await heard("panic-checked");
    new Worker("/closes.js");
    await heard("closes", BATCHES * BATCH / 2 + 1);
    await say("after-panic");
    new Worker("/module.js", { type: "module" });
    await heard("module-42-TypeError");
    await say("module-ran");
    await heard("module-checked");

    const endlessModule = new Worker("/endless-module.js", { type: "module" });
    await heard("looping-module");
    await pause();
    endlessModule.terminate();
    await say("module-terminate-called");
}

run().catch(error => say("error-" + encodeURIComponent(error)));
</script>
""".replace("BATCHES = 0", f"BATCHES = {BATCHES}").replace("BATCH = 0", f"BATCH = {BATCH}")

FILES = {
    "/": ("text/html", MAIN),
    "/child": ("text/html", '<!doctype html><script>new Worker("/endless.js?closed");</script>'),
    "/panics": ("text/html", '<!doctype html><script>new Worker("/panics.js");</script>'),
    "/imports.js": (
        "text/javascript",
        'importScripts("/library.js"); importScripts("/said/imported-" + answer(typeof window));',
    ),
    "/library.js": ("text/javascript", 'function answer(window) { return window === "undefined" ? 42 : 0; }'),
    "/endless.js?terminated": ("text/javascript", 'importScripts("/said/looping-terminated"); for (;;) {}'),
    "/endless.js?closed": ("text/javascript", 'importScripts("/said/looping-closed"); for (;;) {}'),
    "/endless.js?many": ("text/javascript", "for (;;) {}"),
    "/closes.js": ("text/javascript", 'importScripts("/said/closes"); close();'),
    "/module.js": (
        "text/javascript",
        'import { answer } from "/module-library.js";'
        'let refused; try { importScripts("/library.js"); } catch (error) { refused = error.name; }'
        'fetch("/said/module-" + answer + "-" + refused).then(() => close());',
    ),
    "/module-library.js": ("text/javascript", "export const answer = 42;"),
    # `importScripts` is refused in a module worker, so a synchronous request says that the loop is next.
    "/endless-module.js": (
        "text/javascript",
        'const request = new XMLHttpRequest(); request.open("GET", "/said/looping-module", false);'
        "request.send(); for (;;) {}",
    ),
    "/panics.js": ("text/javascript", 'importScripts("/said/panicking"); ServoTestUtils.panic();'),
}

SAID: collections.Counter[str] = collections.Counter()
LOCK = threading.Lock()


def said(what: str) -> None:
    with LOCK:
        SAID[what] += 1


class Server(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        kind, body = "text/javascript", ""
        if self.path.startswith("/said/"):
            said(self.path.removeprefix("/said/"))
        elif self.path.startswith("/count/"):
            kind, body = "text/plain", str(SAID[self.path.removeprefix("/count/")])
        elif self.path in FILES:
            kind, body = FILES[self.path]
        else:
            self.send_error(404)
            return
        data = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(data)))
        try:
            self.end_headers()
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            pass  # A worker that was ended no longer reads its answer.

    def log_message(self, format: str, *args: object) -> None:
        pass


def family(pid: int) -> set[int]:
    """The process and each process below it."""
    parents = {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        try:
            with open(f"/proc/{name}/stat") as stat:
                # The parent is the 4th field of the line; the 2nd, the program's name, is in brackets.
                parents[int(name)] = int(stat.read().rsplit(")", 1)[1].split()[1])
        except (FileNotFoundError, ProcessLookupError):
            continue  # It has ended since the directory was read.
    members = {pid}
    while below := {child for child, parent in parents.items() if parent in members} - members:
        members |= below
    return members


def worker_threads(pid: int) -> int:
    count = 0
    for member in family(pid):
        try:
            tasks = os.listdir(f"/proc/{member}/task")
        except (FileNotFoundError, ProcessLookupError):
            continue
        for task in tasks:
            try:
                with open(f"/proc/{member}/task/{task}/comm") as comm:
                    count += comm.read().startswith("WW:")
            except (FileNotFoundError, ProcessLookupError):
                pass
    return count


def wait(program: subprocess.Popen[bytes], what: str, done: Callable[[], bool], limit: float = TIMEOUT) -> str:
    """Waits until `done`, and says after how long. Gives what is wrong, or an empty text."""
    deadline = time.monotonic() + limit
    while not done():
        errors = [name for name in list(SAID) if name.startswith("error-")]
        if errors:
            return f"the page failed: {errors[0]}"
        if program.poll() is not None:
            return f"servoshell ended with status {program.returncode}"
        if time.monotonic() > deadline:
            return f"{what} did not happen in {limit} s; the server has heard {dict(SAID)}"
        time.sleep(0.02)
    print(f"worker: {what} after {time.monotonic() - deadline + limit:.1f} s", flush=True)
    return ""


def check(program: subprocess.Popen[bytes]) -> str:
    def heard(what: str) -> Callable[[], bool]:
        return lambda: SAID[what] > 0

    # The first worker has no more to do, but lives as long as its page: its thread stays to the end. That it is
    # counted shows that the names of the threads tell.
    def only_the_first() -> bool:
        return worker_threads(program.pid) == 1

    problem = wait(program, "the imported script", heard("imported-42"))
    for how, called, checked in (
        ("terminate()", "terminate-called", "terminate-checked"),
        ("closing its page", "close-called", "close-checked"),
    ):
        problem = (
            problem
            or wait(program, f"the call of {how}", heard(called))
            or wait(program, f"the end of the endless worker after {how}", only_the_first, END_LIMIT)
        )
        said(checked)
    problem = (
        problem
        or wait(program, "the start of all workers", heard("all-started"))
        or wait(program, "the end of the thousand workers", only_the_first, 60)
    )
    said("thousand-checked")
    problem = (
        problem
        or wait(program, "the call of the panic", heard("panic-called"))
        or wait(program, "the end of the panicking worker", only_the_first, 30)
    )
    said("panic-checked")
    problem = (
        problem
        or wait(program, "a worker after the panic", heard("after-panic"))
        or wait(program, "the end of the worker after the panic", only_the_first, 30)
        or wait(program, "the module worker", heard("module-ran"))
        or wait(program, "the end of the module worker", only_the_first, 30)
    )
    said("module-checked")
    return (
        problem
        or wait(program, "the call of terminate() on a module worker", heard("module-terminate-called"))
        or wait(program, "the end of the endless module worker", only_the_first, END_LIMIT)
    )


CLEAN = "no DOM object was alive at the end of the thread"


def read_log(log: IO[bytes]) -> str:
    """The log so far. The program shares the file's offset, so it is read without moving it."""
    return os.pread(log.fileno(), os.fstat(log.fileno()).st_size, 0).decode(errors="replace")


def heaps(output: str) -> str:
    """What is wrong with what the workers said about their heaps as they ended, or an empty text."""
    left = [line for line in output.splitlines() if "still alive at the end of the thread" in line]
    if left:
        start = output.index(left[0])
        return f"{len(left)} workers ended with live DOM objects, the first:\n{output[start : start + 1500]}"
    clean = output.count(CLEAN)
    if clean < ENDED:
        return f"only {clean} of {ENDED} ended workers said that no DOM object was left"
    return ""


def main() -> int:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryFile("w+b") as log:
        program = subprocess.Popen(
            [
                sys.argv[1],
                "--headless",
                "--pref=dom_servo_helpers_enabled",
                *sys.argv[2:],
                f"http://127.0.0.1:{server.server_port}/",
            ],
            env={**os.environ, "RUST_LOG": "error,worker_teardown=debug"},
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        try:
            problem = check(program)
            # A worker's thread is gone before its line is in the log. A line that never comes is told by `heaps`.
            deadline = time.monotonic() + LOG_LIMIT
            while not problem and read_log(log).count(CLEAN) < ENDED and time.monotonic() < deadline:
                time.sleep(0.02)
        finally:
            program.kill()
            program.wait()
        output = read_log(log)
    if not problem and "panicked" in output:
        problem = "the log holds 'panicked'"
    problem = problem or heaps(output)
    if problem:
        print(output[-6000:])
        print(f"worker: {problem}")
        return 1
    print("worker: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
