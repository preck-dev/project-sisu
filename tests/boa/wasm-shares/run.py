# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Whose turn a WebAssembly compile is, with content processes (issue #2070). For a build on Boa, with
`preck-wasm-compiler` beside it, as `./mach build --features boa` leaves them. Linux and Windows.

    python3 tests/boa/wasm-shares/run.py target/debug/servoshell

A window that the person opened has a share of the compilers. A window that its page opens, in another process, has no
share of its own, also over two steps, with `noopener`, and when the first opener has been closed. The first process
says in its log which share each compile is in. Then a page opens windows that compile without end, and the person's
other tab still gets its module.

Last, a frame of another site in a page starts that site's shared worker, so the worker's manager begins in that page's
share; so does a window that the page opens on the site. When the person's own tab of the site connects, what the worker
compiles is in that tab's share. It stays there when a second tab of the person's connects, moves to a new tab that
connects once the first shows another site, and to the next one once that tab is closed. A window that a page of
another site opens does not get it from the person's tab, also when that tab has left.
"""

import http.server
import importlib.util
import os
import pathlib
import re
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error

# The helpers and the slow modules of the test beside this one.
SPEC = importlib.util.spec_from_file_location(
    "wasm_compile", pathlib.Path(__file__).parent.parent / "wasm-compile" / "run.py"
)
assert SPEC is not None and SPEC.loader is not None
wasm_compile = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(wasm_compile)

TIMEOUT = wasm_compile.TIMEOUT
ASKED = re.compile(r"A compile is asked for: process (\d+), share (\d+)")

# Three hosts, so three sites: each has a content process of its own.
HOSTS = ["127.0.0.1", "localhost", "127.0.0.2"]

# Set when the first window has been closed.
GO = threading.Event()
# Counts the windows that compile without end.
BUSY = threading.Semaphore(0)


def page(script: str) -> bytes:
    return f"""<!doctype html>
<title>running</title>
<script>
const small = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
const failed = error => {{ document.title = "FAIL " + error; }};
{script}
</script>
""".encode()


# Says that it runs to each page that connects, and compiles when asked to.
WORKER = b"""onconnect = event => {
    const port = event.ports[0];
    port.onmessage = () => WebAssembly.compile(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]))
        .then(() => port.postMessage("PASS"), error => port.postMessage("FAIL " + error));
    port.postMessage("runs");
};
"""


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        port = self.server.server_address[1]
        first, second, third = (f"http://{host}:{port}" for host in HOSTS)
        if self.path == "/go":
            GO.wait(TIMEOUT)
        pages = {
            # The person's window, which opens one of another site.
            "/first": f"""WebAssembly.compile(small).then(() => {{
                window.open("{second}/second");
                document.title = "PASS";
            }}, failed);""",
            # Which opens one more, when the first is closed.
            "/second": f"""WebAssembly.compile(small)
                .then(() => fetch("/go"))
                .then(() => window.open("{third}/third", "_blank", "noopener"))
                .catch(failed);""",
            "/third": "WebAssembly.compile(small).catch(failed);",
            "/person": """WebAssembly.compile(small).then(() => { document.title = "PASS"; }, failed);""",
            "/opens-user": f"""window.open("{second}/popup-uses-worker");""",
            # A window that a page opened, which has the site's worker compile.
            "/popup-uses-worker": """WebAssembly.compile(small).then(() => {
                const worker = new SharedWorker("/worker.js");
                worker.port.onmessage = event => { if (event.data === "PASS") navigator.sendBeacon("/busy"); };
                worker.port.postMessage("compile");
            }, failed);""",
            "/opens-busy": f"""window.open("{second}/busy");
                window.open("{third}/busy", "_blank", "noopener");""",
            # The first site's page, with a frame of the second, and a window on the second.
            "/frames-worker": f"""addEventListener("load", () => {{
                const frame = document.createElement("iframe");
                frame.src = "{second}/starts-worker";
                document.body.append(frame);
                addEventListener("message", () => {{
                    window.open("{second}/popup-of-site");
                    window.open("{third}/busy", "_blank", "noopener");
                }}, {{ once: true }});
            }});""",
            "/starts-worker": """const worker = new SharedWorker("/worker.js");
                worker.port.onmessage = () => parent.postMessage("started", "*");""",
            "/popup-of-site": """const worker = new SharedWorker("/worker.js");
                worker.port.onmessage = () => navigator.sendBeacon("/busy");""",
            # The person's own tab of the second site: compiles itself, then has the worker compile.
            "/uses-worker": """WebAssembly.compile(small).then(() => {
                const worker = new SharedWorker("/worker.js");
                worker.port.onmessage = event => { if (event.data !== "runs") document.title = event.data; };
                worker.port.postMessage("compile");
            }, failed);""",
            "/busy": wasm_compile.SHAPES
            + """const slow = table(400);
            setTimeout(() => {
                new WebAssembly.Module(slow);
                navigator.sendBeacon("/busy");
                for (;;) new WebAssembly.Module(slow);
            }, 100);""",
        }
        body = page(pages[self.path]) if self.path in pages else b""
        content_type = "text/html"
        if self.path == "/worker.js":
            body, content_type = WORKER, "text/javascript"
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self) -> None:
        BUSY.release()
        self.send_response(204)
        self.end_headers()

    def log_message(self, format: str, *args: object) -> None:
        pass


def serve() -> int:
    """Serves the pages on every host's address, on one port."""
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
    port = server.server_address[1]
    for one in [server, http.server.ThreadingHTTPServer(("127.0.0.2", port), Page)]:
        threading.Thread(target=one.serve_forever, daemon=True).start()
    return port


def asked(log: pathlib.Path, count: int) -> list[tuple[str, str]]:
    """The process and the share of the first `count` compiles that were asked for."""
    deadline = time.monotonic() + TIMEOUT
    while len(found := ASKED.findall(log.read_text(errors="replace"))) < count:
        if time.monotonic() > deadline:
            raise OSError(f"{len(found)} of {count} compiles were asked for")
        time.sleep(0.1)
    return found


def check(driver: str, port: int, log: pathlib.Path) -> str:
    """Gives what is wrong, or an empty text."""
    call = wasm_compile.call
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
    site = f"http://{HOSTS[0]}:{port}"

    def show(path: str) -> None:
        call(f"{base}/url", "POST", {"url": f"{site}{path}"})

    def new_tab() -> str:
        return call(f"{base}/window/new", "POST", {"type": "tab"})["handle"]

    first = call(f"{base}/window", "GET")
    show("/first")
    asked(log, 2)
    person = new_tab()
    call(f"{base}/window", "POST", {"handle": first})
    call(f"{base}/window", "DELETE")
    call(f"{base}/window", "POST", {"handle": person})
    GO.set()
    asked(log, 3)
    show("/person")
    if (title := wasm_compile.title_of(base)) != "PASS":
        return f"the person's second tab says {title!r}"
    processes, shares = zip(*asked(log, 4))
    if len(set(processes)) != 4:
        return f"the pages are not in processes of their own: {processes}"
    if len(set(shares[:3])) != 1:
        return f"a window that a page opened has a share of its own: {shares[:3]}"
    if shares[3] == shares[0]:
        return f"the person's second tab is in the share of the first: {shares}"

    opener = new_tab()
    call(f"{base}/window", "POST", {"handle": opener})
    show("/opens-busy")
    for _ in range(2):
        if not BUSY.acquire(timeout=TIMEOUT):
            return "the opened windows did not compile"
    call(f"{base}/window", "POST", {"handle": person})
    show("/person?")
    show("/person")
    if (title := wasm_compile.title_of(base)) != "PASS":
        return f"beside windows that compile without end, the person's tab says {title!r}"
    return check_worker(base, port, log)


def check_worker(base: str, port: int, log: pathlib.Path) -> str:
    """A worker that a frame of another site started moves to the share of its own site's tab."""
    call = wasm_compile.call

    def new_tab() -> str:
        handle = call(f"{base}/window/new", "POST", {"type": "tab"})["handle"]
        call(f"{base}/window", "POST", {"handle": handle})
        return handle

    new_tab()
    starter = dict(asked(log, 1))
    call(f"{base}/url", "POST", {"url": f"http://{HOSTS[0]}:{port}/frames-worker"})
    # The window on the worker's site has connected, and the window that compiles without end runs. One only: two
    # windows of one site can have one script thread, and the first would hold the second.
    for _ in range(2):
        if not BUSY.acquire(timeout=TIMEOUT):
            return "the frame's worker or the opened windows did not start"
    before = dict(ASKED.findall(log.read_text(errors="replace")))
    busy_shares = {share for process, share in before.items() if process not in starter}
    holder = new_tab()
    uses_worker = f"http://{HOSTS[1]}:{port}/uses-worker"
    call(f"{base}/url", "POST", {"url": uses_worker})
    # The tab's page and the worker's manager are the two that had asked for nothing before.
    deadline = time.monotonic() + TIMEOUT
    while len(new := {p: s for p, s in ASKED.findall(log.read_text(errors="replace")) if p not in before}) < 2:
        if time.monotonic() > deadline:
            return f"the tab's page and its worker did not both compile: {new}"
        time.sleep(0.1)
    if len(set(new.values())) != 1 or set(new.values()) & busy_shares:
        return f"the worker is not in the share of its own site's tab: {new}, the starter's {busy_shares}"
    if (title := wasm_compile.title_of(base)) != "PASS":
        return f"the worker of the site's own tab says {title!r}"

    # The page asked first, and then the worker that it asked to compile.
    worker = list(new)[1]
    holder_share = new[worker]

    def asks() -> int:
        return len(ASKED.findall(log.read_text(errors="replace")))

    def compiled_since(count: int) -> tuple[str, str]:
        """Gives the share of the one page and of the worker that have compiled since."""
        # The windows that compile without end go on asking: leave out all that had asked before.
        since = ASKED.findall(log.read_text(errors="replace"))[count:]
        found = {process: share for process, share in since if process == worker or process not in before}
        shares = [share for process, share in found.items() if process != worker]
        if worker not in found or len(shares) != 1:
            raise OSError(f"expected the page and the worker {worker} to compile: {found}")
        return shares[0], found[worker]

    def use_worker() -> tuple[str, str]:
        """Has this tab's page connect and the worker compile. Gives the share of the page and of the worker."""
        count = asks()
        call(f"{base}/url", "POST", {"url": uses_worker})
        if (title := wasm_compile.title_of(base)) != "PASS":
            raise OSError(f"a tab of the worker's site says {title!r}")
        return compiled_since(count)

    second = new_tab()
    page_share, worker_share = use_worker()
    if page_share == holder_share or worker_share != holder_share:
        return f"a second tab of the site took the worker: {worker_share}, the first tab's {holder_share}"

    call(f"{base}/window", "POST", {"handle": holder})
    call(f"{base}/url", "POST", {"url": f"http://{HOSTS[0]}:{port}/person"})
    if (title := wasm_compile.title_of(base)) != "PASS":
        return f"the first tab, on another site, says {title!r}"
    # A window that another site's page opens on the worker's site takes nothing from the holder, though it has left.
    new_tab()
    count = asks()
    call(f"{base}/url", "POST", {"url": f"http://{HOSTS[0]}:{port}/opens-user"})
    if not BUSY.acquire(timeout=TIMEOUT):
        return "the opened window did not have the worker compile"
    page_share, worker_share = compiled_since(count)
    if page_share == holder_share or worker_share != holder_share:
        return f"an opened window took the worker: {worker_share}, the person's tab's {holder_share}"
    call(f"{base}/window", "POST", {"handle": second})
    new_tab()
    page_share, worker_share = use_worker()
    if worker_share != page_share:
        return f"a tab that has left the site keeps the worker: {worker_share}, not {page_share}"

    # The new holder.
    call(f"{base}/window", "DELETE")
    call(f"{base}/window", "POST", {"handle": holder})
    new_tab()
    page_share, worker_share = use_worker()
    if worker_share != page_share:
        return f"a closed tab keeps the worker: {worker_share}, not {page_share}"
    return ""


def main() -> int:
    port = serve()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        webdriver = sock.getsockname()[1]
    with tempfile.TemporaryDirectory() as directory:
        log = pathlib.Path(directory) / "log"
        with log.open("w") as output:
            program = subprocess.Popen(
                [
                    sys.argv[1],
                    "--headless",
                    "--multiprocess",
                    f"--webdriver={webdriver}",
                    "--pref",
                    "dom_webassembly_boa_enabled=true",
                    # A frame of another site has shared workers only where the first site is excepted.
                    "--pref",
                    f"network_cookies_third_party_allowed_sites={HOSTS[0]}",
                    "about:blank",
                ],
                stdout=output,
                stderr=subprocess.STDOUT,
                env={**os.environ, "RUST_LOG": "preck_wasm_requests::service=debug"},
            )
            try:
                problem = check(f"http://127.0.0.1:{webdriver}", port, log)
                if not problem and program.poll() is not None:
                    problem = f"servoshell ended with status {program.returncode}"
            except (OSError, urllib.error.URLError) as error:
                problem = str(error)
            finally:
                GO.set()
                program.kill()
                program.wait()
        text = log.read_text(errors="replace")
    if not problem and "panicked" in text:
        problem = "the log holds 'panicked'"
    if problem:
        print(text[-6000:])
        print(f"wasm-shares: {problem}")
        return 1
    print("wasm-shares: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
