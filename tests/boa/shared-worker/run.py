# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Starts and ends shared workers, classic and module, and fails unless they are shared and end (issues #1887 and
#1951). Linux only, a debug build.

    python3 tests/boa/shared-worker/run.py target/debug/servoshell [servoshell options]

With `--multiprocess` the workers run in content processes, and the same must hold.

What a page or a worker does is read from what it asks the test's server for, and whether a worker has ended from the
names of the threads of the program and of the processes it started (a shared worker's begins with "SWW:").

1. Two pages connect to the worker of one name, and one of them also to a worker of another name: there are two
   workers, and each connection has a port of its own, to which the worker answers.
2. One of the pages is closed: both workers that the other holds stay, and still answer it.
3. The other page is closed too: the threads are gone.
4. The only page of a worker in an endless loop is closed: its thread is gone.
5. A hundred shared workers, half of which close themselves and half of which end with their page: no thread of theirs
   is left, and each of them says that no DOM object of its heap was left (a debug build's count).
6. A shared worker whose thread panics: its thread is gone, the program goes on and starts another shared worker.
   That worker too says that no DOM object was left, although the panic came out of its running script.
7. Two pages connect to a module worker of one name: it is one worker, with what its static import brings, in which
   `importScripts` throws a `TypeError`, and it ends with the last of its pages.
8. A connection of the other type than the running worker's, classic or module, gets an `error` event.
9. A module worker whose script is missing, is not JavaScript, does not parse or imports what is missing gets an
   `error` event, and its thread is gone while the page is open.
10. The page of a module worker is closed while an import of the worker is still on its way, and the page of one that
    is in an endless loop: the threads are gone.

11. A classic shared worker and a dedicated module worker call `import()`: they get what it brings, and each says
    that no DOM object of its heap was left (issue #1969).

Steps 1 to 4 and 7 to 10 hold on SpiderMonkey's build too, which says nothing about heaps and so fails at the end.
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
# The seconds within which the threads of workers whose last page is closed must be gone.
END_LIMIT = 10.0
# The same for a worker that panics: its thread first writes the panic with its backtrace, which in this build takes
# long on a machine that runs other checks beside this one (issue #2232).
PANIC_LIMIT = 120.0
# The seconds for which the workers of a page that is still open must stay.
STAY = 2.0
MANY = 100
# The scripts that make a module worker fail: missing, not JavaScript, a syntax error and a missing import.
BROKEN = ("/missing.js", "/text.js", "/syntax.js", "/no-import.js")
# Every worker that the program starts: two shared by name, the endless one, the many, the one that panics and the
# one after it; then the module worker, the classic one of step 8, the broken ones, the two of step 10 and the two of
# step 11, one of which is not shared.
STARTED = 3 + MANY + 2 + 2 + len(BROKEN) + 2 + 2

# A page does what the test's server tells it to, one command after the other, and says that it has.
PAGE = """<!doctype html>
<title>Shared workers</title>
<script>
const say = what => fetch("/said/" + encodeURIComponent(what));
const ports = new Map();
// A port of this page to the worker of the script and the name: what it hears, the server hears.
function connect(script, name) {
    const port = new SharedWorker(script, name).port;
    port.onmessage = message => say(location.search.slice(1) + " heard " + message.data);
    ports.set(name, port);
}
// A connection whose `error` event the server hears of.
function start(script, name, type) {
    const worker = new SharedWorker(script, { name, type });
    worker.onerror = () => say(location.search.slice(1) + " failed " + name);
    worker.port.onmessage = message => say(location.search.slice(1) + " heard " + message.data);
    ports.set(name, worker.port);
}
async function obey() {
    for (let next = 0;; ) {
        const command = await (await fetch("/command" + location.search + "&" + next)).text();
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

# Each connection is told its number among the worker's connections, the worker's name and whether the event's
# `source` is its port; each message is told back with the number of the port it came through.
SHARED = """
let connections = 0;
onconnect = event => {
    const port = event.ports[0], number = ++connections;
    port.onmessage = message => port.postMessage(`${name} echoes ${message.data} on ${number}`);
    port.postMessage(`${name} connection ${number} source ${event.source === port}`);
};
"""

# As SHARED, and each connection is told what the imports brought and what `importScripts` threw.
MODULE = """
import { fixed } from "/library.js";
let connections = 0, refused = "nothing";
try { importScripts("/library.js"); } catch (error) { refused = error.name; }
onconnect = event => {
    const port = event.ports[0], number = ++connections;
    port.postMessage(`${name} connection ${number} ${fixed} ${refused}`);
};
"""

# The two workers of step 11: a classic shared one and a dedicated module one that call `import()`.
IMPORTS = """
onconnect = async event => {
    const { fixed } = await import("/library.js");
    event.ports[0].postMessage(`imports ${fixed}`);
};
"""
IMPORTS_MODULE = """
const { fixed } = await import("/library.js");
fetch("/said/" + encodeURIComponent(`dedicated ${fixed}`));
"""

FILES = {
    "/imports.js": ("text/javascript", IMPORTS),
    "/imports-module.js": ("text/javascript", IMPORTS_MODULE),
    "/module.js": ("text/javascript", MODULE),
    "/library.js": ("text/javascript", "export const fixed = 'fixed';"),
    "/text.js": ("text/plain", "onconnect = () => {};"),
    "/syntax.js": ("text/javascript", "export const = ;"),
    "/no-import.js": ("text/javascript", 'import "/missing.js";'),
    "/waits.js": ("text/javascript", 'import "/never.js";'),
    "/loops.js": ("text/javascript", 'import "/loop-library.js";'),
    "/loop-library.js": (
        "text/javascript",
        'const request = new XMLHttpRequest(); request.open("GET", "/said/module-looping", false); '
        "request.send(); for (;;) {}",
    ),
    "/shared.js": ("text/javascript", SHARED),
    "/endless.js": ("text/javascript", 'importScripts("/said/looping"); for (;;) {}'),
    "/panics.js": ("text/javascript", 'importScripts("/said/panicking"); ServoTestUtils.panic();'),
    "/many.js": (
        "text/javascript",
        "onconnect = e => { e.ports[0].postMessage(name); if (name.endsWith('closes')) close(); };",
    ),
}

SAID: collections.Counter[str] = collections.Counter()
COMMANDS: dict[str, list[str]] = collections.defaultdict(list)
LOCK = threading.Lock()


class Server(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        path, _, query = self.path.partition("?")
        kind, body = "text/javascript", ""
        if path.startswith("/said/"):
            with LOCK:
                SAID[urllib.parse.unquote(path.removeprefix("/said/"))] += 1
        elif path == "/command":
            page, _, number = query.partition("&")
            commands = COMMANDS[page]
            kind, body = "text/plain", commands[int(number)] if int(number) < len(commands) else ""
        elif path == "/never.js":
            with LOCK:
                SAID["never asked"] += 1
            time.sleep(TIMEOUT)
            return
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
                    count += comm.read().startswith("SWW:")
            except (FileNotFoundError, ProcessLookupError):
                pass
    return count


class Failed(Exception):
    pass


def wait(program: subprocess.Popen[bytes], what: str, done: Callable[[], bool], limit: float = TIMEOUT) -> None:
    deadline = time.monotonic() + limit
    while not done():
        errors = [said for said in list(SAID) if "error-" in said]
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
    def tell(page: str, command: str) -> None:
        COMMANDS[page].append(command)

    def open_page(page: str) -> None:
        tell("first", f"window.open('/?{page}'); null")

    def close_page(page: str) -> None:
        tell(page, "window.close()")

    def heard(*whats: str) -> None:
        for what in whats:
            wait(program, what, lambda: SAID[what] > 0)

    def threads(count: int, when: str, limit: float = END_LIMIT) -> None:
        wait(program, f"{count} worker threads {when}", lambda: worker_threads(program.pid) == count, limit)

    open_page("a")
    tell("a", "connect('/shared.js', 'x')")
    heard("a heard x connection 1 source true")
    open_page("b")
    tell("b", "connect('/shared.js', 'x'); connect('/shared.js', 'y')")
    heard("b heard x connection 2 source true", "b heard y connection 1 source true")
    threads(2, "for two names")
    tell("a", "ports.get('x').postMessage('a')")
    tell("b", "ports.get('x').postMessage('b')")
    heard("a heard x echoes a on 1", "b heard x echoes b on 2")

    close_page("a")
    time.sleep(STAY)
    threads(2, "after one of two pages was closed")
    tell("b", "ports.get('x').postMessage('again'); ports.get('y').postMessage('again')")
    heard("b heard x echoes again on 2", "b heard y echoes again on 1")
    close_page("b")
    threads(0, "after the last page was closed")

    open_page("c")
    tell("c", "connect('/endless.js', 'endless')")
    heard("looping")
    threads(1, "for the endless script")
    close_page("c")
    threads(0, "after the page of the endless worker was closed")

    open_page("d")
    tell(
        "d",
        f"for (let i = 0; i < {MANY}; i++) connect('/many.js', i + (i % 2 ? ' closes' : ' stays'))",
    )
    heard(*(f"d heard {i}{' closes' if i % 2 else ' stays'}" for i in range(MANY)))
    threads(MANY // 2, "after half of the many closed themselves", 60)
    close_page("d")
    threads(0, "after the page of the many was closed", 60)

    open_page("e")
    tell("e", "connect('/panics.js', 'panics')")
    heard("panicking")
    threads(0, "after the worker panicked, while its page is open", PANIC_LIMIT)
    tell("e", "connect('/many.js', 'after stays')")
    heard("e heard after stays")
    threads(1, "for the worker after the panic")
    close_page("e")
    threads(0, "after the page of the worker after the panic was closed")

    open_page("f")
    tell("f", "start('/module.js', 'm', 'module')")
    heard("f heard m connection 1 fixed TypeError")
    open_page("g")
    tell("g", "start('/module.js', 'm', 'module')")
    heard("g heard m connection 2 fixed TypeError")
    threads(1, "for the module worker of two pages")
    tell("f", "start('/module.js', 'm', 'classic')")
    heard("f failed m")
    tell("g", "start('/many.js', 'k stays', 'classic')")
    heard("g heard k stays")
    tell("g", "start('/many.js', 'k stays', 'module')")
    heard("g failed k stays")
    threads(2, "after a connection of the other type to each")
    close_page("f")
    time.sleep(STAY)
    threads(2, "after one of the two pages of the module worker was closed")
    close_page("g")
    threads(0, "after the last page of the module worker was closed")

    open_page("h")
    for script in BROKEN:
        tell("h", f"start('{script}', '{script}', 'module')")
        heard(f"h failed {script}")
    threads(0, "after the module workers failed, while their page is open")
    tell("h", "start('/waits.js', 'waits', 'module')")
    heard("never asked")
    threads(1, "for the worker whose import is on its way")
    close_page("h")
    threads(0, "after the page of the worker that waits was closed")

    open_page("i")
    tell("i", "start('/loops.js', 'loops', 'module')")
    heard("module-looping")
    threads(1, "for the endless module")
    close_page("i")
    threads(0, "after the page of the endless module worker was closed")

    open_page("j")
    tell("j", "start('/imports.js', 'imports', 'classic')")
    heard("j heard imports fixed")
    tell("j", "new Worker('/imports-module.js', { type: 'module' }); null")
    heard("dedicated fixed")
    close_page("j")
    threads(0, "after the page of the workers that import was closed")
    # The dedicated worker's thread is not counted; it says what it left before it ends.
    time.sleep(STAY)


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
                "--pref=dom_servo_helpers_enabled",
                *sys.argv[2:],
                f"http://127.0.0.1:{server.server_port}/?first",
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
    # The program says once that the thread of step 6 panicked. Any other panic fails the test.
    if not problem and "panicked" in output.replace("SharedWorker thread panicked", "", 1):
        problem = "the log holds 'panicked'"
    problem = problem or heaps(output)
    if problem:
        print(output[-6000:])
        print(f"shared worker: {problem}")
        return 1
    print("shared worker: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
