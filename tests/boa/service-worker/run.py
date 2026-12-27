# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Starts and ends service workers, and fails unless they run and end (issue #1957). Linux only, a debug build.

    python3 tests/boa/service-worker/run.py target/debug/servoshell [servoshell options]

Service workers are switched on with their preference; `register()` also needs a storage key, which a client has only
with IndexedDB switched on (on both engines). With `--multiprocess` they run in a content process, and the
same must hold.

What a worker does is read from what it asks the test's server for, and whether it has ended from the names of the
threads of the program and of the processes it started (a service worker's begins with "SW:"). A service worker does
not end with its page: it ends here by the unregistering of its registration.

1. A worker is registered, imports a script and answers a message of the page. Its listener for `updatefound` reads
   `self.registration` again. Unregistered, its thread is gone.
2. A worker in an endless loop is unregistered: its thread is gone.
3. Fifty workers, one after the other, are registered and unregistered: no thread of theirs is left, and each of them
   says that no DOM object of its heap was left (a debug build's count).
4. A worker whose thread panics: its thread is gone, the program goes on and starts another one. That worker too says
   that no DOM object was left, although the panic came out of its running script.
5. A worker whose script came with a content security policy that allows no `eval` can use neither `eval` nor
   `Function` nor compile WebAssembly; one whose script came without a policy can use all three (issue #2115). With
   `--multiprocess` the latter gets a `RangeError` for WebAssembly for now: the broker turns the compiler away.
"""

import collections
import http.server
import os
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
from collections.abc import Callable

TIMEOUT = 600
# The seconds within which the threads of unregistered workers must be gone.
END_LIMIT = 10.0
MANY = 50
# Every worker that the program starts: the first, the endless one, the many, the one that panics, the one after it
# and the two of step 5.
STARTED = 2 + MANY + 2 + 2
# Says what `eval`, `Function` and the compiling of an empty WebAssembly module came to.
POLICY_WORKER = """
const tried = what => { try { what(); return "ran"; } catch (error) { return error.name; } };
const empty = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
fetch("/said/" + [
    "policy",
    location.search.slice(1),
    tried(() => eval("1")),
    tried(() => new Function("")),
    tried(() => new WebAssembly.Module(empty)),
].join(","));
"""

# A page does what the test's server tells it to, one command after the other, and says that it has.
PAGE = """<!doctype html>
<title>Service workers</title>
<script>
const say = what => fetch("/said/" + encodeURIComponent(what));
const registrations = new Map();
// Registers the script for a scope of its own, which holds no address that the page asks for.
async function register(script, name) {
    registrations.set(name, await navigator.serviceWorker.register(script, { scope: "/scope/" + name + "/" }));
    await say("registered " + name);
}
async function unregister(name) {
    await say("unregistered " + name + " " + await registrations.get(name).unregister());
}
async function obey() {
    for (let next = 0;; ) {
        const command = await (await fetch("/command?" + next)).text();
        if (command) {
            next++;
            await eval(command);
        } else {
            await new Promise(resolve => setTimeout(resolve, 20));
        }
    }
}
obey().catch(error => say("error-" + error));
</script>
"""

FILES = {
    "/worker.js": (
        "text/javascript",
        'self.registration.addEventListener("updatefound", () => self.registration && fetch("/said/found"));'
        'importScripts("/said/ran"); onmessage = event => fetch("/said/got-" + event.data);',
    ),
    "/endless.js": ("text/javascript", 'importScripts("/said/looping"); for (;;) {}'),
    "/many.js": ("text/javascript", 'importScripts("/said/ran-" + location.search.slice(1));'),
    "/panics.js": ("text/javascript", 'importScripts("/said/panicking"); ServoTestUtils.panic();'),
    "/policy.js": ("text/javascript", POLICY_WORKER),
}

SAID: collections.Counter[str] = collections.Counter()
COMMANDS: list[str] = []
LOCK = threading.Lock()


class Server(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        path, _, query = self.path.partition("?")
        kind, body = "text/javascript", ""
        if path.startswith("/said/"):
            with LOCK:
                SAID[urllib.parse.unquote(path.removeprefix("/said/"))] += 1
        elif path == "/command":
            kind, body = "text/plain", COMMANDS[int(query)] if int(query) < len(COMMANDS) else ""
        elif path == "/":
            kind, body = "text/html", PAGE
        elif path in FILES:
            kind, body = FILES[path]
        else:
            self.send_error(404)
            return
        data = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Cache-Control", "no-store")
        if path == "/policy.js" and query == "strict":
            self.send_header("Content-Security-Policy", "script-src 'self'")
        self.send_header("Content-Length", str(len(data)))
        try:
            self.end_headers()
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            pass  # A page or worker that was ended no longer reads its answer.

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
                    count += comm.read().startswith("SW:")
            except (FileNotFoundError, ProcessLookupError):
                pass
    return count


class Failed(Exception):
    pass


def wait(program: subprocess.Popen[bytes], what: str, done: Callable[[], bool], limit: float = TIMEOUT) -> None:
    deadline = time.monotonic() + limit
    while not done():
        errors = [said for said in list(SAID) if said.startswith("error-")]
        if errors:
            raise Failed(f"the page failed: {errors[0]}")
        if program.poll() is not None:
            raise Failed(f"servoshell ended with status {program.returncode}")
        if time.monotonic() > deadline:
            raise Failed(
                f"{what} did not happen in {limit} s; there are {worker_threads(program.pid)} worker threads and the "
                f"server has heard {dict(SAID)}"
            )
        time.sleep(0.02)


def check(program: subprocess.Popen[bytes]) -> None:
    def tell(command: str) -> None:
        COMMANDS.append(command)

    def heard(*whats: str) -> None:
        for what in whats:
            wait(program, what, lambda: SAID[what] > 0)

    def threads(count: int, when: str) -> None:
        wait(program, f"{count} worker threads {when}", lambda: worker_threads(program.pid) == count, END_LIMIT)

    def unregister(name: str) -> None:
        tell(f"unregister('{name}')")
        heard(f"unregistered {name} true")

    tell("register('/worker.js', 'first')")
    heard("registered first", "ran", "found")
    tell("(registrations.get('first').installing || registrations.get('first').active).postMessage('hello')")
    heard("got-hello")
    threads(1, "for one registration")
    unregister("first")
    threads(0, "after it was unregistered")

    tell("register('/endless.js', 'endless')")
    heard("registered endless", "looping")
    threads(1, "for the endless script")
    unregister("endless")
    threads(0, "after the endless worker was unregistered")

    for i in range(MANY):
        tell(f"register('/many.js?{i}', '{i}')")
    heard(*(f"ran-{i}" for i in range(MANY)))
    threads(MANY, "for the many")
    for i in range(MANY):
        unregister(str(i))
    threads(0, "after the many were unregistered")

    tell("register('/panics.js', 'panics')")
    heard("panicking")
    threads(0, "after the worker panicked, while it is registered")
    unregister("panics")
    tell("register('/many.js?after', 'after')")
    heard("ran-after")
    threads(1, "for the worker after the panic")
    unregister("after")
    threads(0, "after the worker after the panic was unregistered")

    # With `--multiprocess` the broker turns away a content process's request for a WebAssembly compiler, so the worker
    # without a policy gets a RangeError for WebAssembly there for now. `eval` and `Function` still run.
    allowed = "ran,ran,RangeError" if "--multiprocess" in sys.argv else "ran,ran,ran"
    for name, expected in (("none", allowed), ("strict", "EvalError,EvalError,CompileError")):
        tell(f"register('/policy.js?{name}', '{name}')")
        prefix = f"policy,{name},"
        wait(program, prefix, lambda: any(said.startswith(prefix) for said in list(SAID)))
        if SAID[prefix + expected] == 0:
            raise Failed(f"the worker with the policy '{name}' did not say {expected}: {dict(SAID)}")
        unregister(name)
        threads(0, f"after the worker with the policy '{name}' was unregistered")


def heaps(output: str) -> str:
    """What is wrong with what the workers said about their heaps as they ended, or an empty text."""
    left = [line for line in output.splitlines() if "still alive at the end of the thread" in line]
    if left:
        start = output.index(left[0])
        return f"{len(left)} workers ended with live DOM objects, the first:\n{output[start : start + 1500]}"
    clean = output.count("no DOM object was alive at the end of the thread")
    if clean != STARTED:
        return f"{clean} of {STARTED} ended workers said that no DOM object was left"
    return ""


def main() -> int:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryFile("w+b") as log:
        program = subprocess.Popen(
            [
                sys.argv[1],
                "--headless",
                "--pref=dom_serviceworker_enabled",
                "--pref=dom_indexeddb_enabled",
                "--pref=dom_servo_helpers_enabled",
                "--pref=dom_webassembly_boa_enabled",
                *sys.argv[2:],
                f"http://127.0.0.1:{server.server_port}/",
            ],
            env={**os.environ, "RUST_LOG": "error,worker_teardown=debug"},
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        problem = ""
        try:
            check(program)
            # The threads are gone from the list a moment before their last lines are written.
            time.sleep(1)
        except Failed as failure:
            problem = str(failure)
        finally:
            program.kill()
            program.wait()
        log.seek(0)
        output = log.read().decode(errors="replace")
    # The one panic of step 4 is reported once by the thread that panicked. Any other panic fails the test.
    if not problem and output.count("panicked at") > 1:
        problem = "the log holds more than the one panic of the test"
    problem = problem or heaps(output)
    if problem:
        print(output[-6000:])
        print(f"service worker: {problem}")
        return 1
    print("service worker: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
