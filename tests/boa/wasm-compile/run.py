# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""WebAssembly is compiled off the page's thread (issue #1890). For a build on Boa.

    python3 tests/boa/wasm-compile/run.py target/debug/servoshell

The page compiles a module that takes long, and its timer must fire meanwhile. It also sees the ways a compile can
end through the promise forms and through `new WebAssembly.Module`, and leaves a frame and closes a tab while they
compile.
"""

import http.server
import json
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

TIMEOUT = 300

SHAPES = """
const number = value => {
    const bytes = [];
    for (; value >= 128; value >>>= 7) bytes.push(value & 127 | 128);
    bytes.push(value);
    return bytes;
};
const section = (id, content) => [id, ...number(content.length), ...content];
// A function of `i32` with `count` locals and this body.
const module = (count, body) => {
    const code = [1, ...number(count), 0x7f, ...body, 0x0b];
    return new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0,
        ...section(1, [1, 0x60, 1, 0x7f, 0]),
        ...section(3, [1, 0]),
        ...section(10, [1, ...number(code.length), ...code])]);
};
// A `br_table` to each of `count` nested blocks, with `count` locals alive across it: the slow shape of the note.
const table = count => {
    const body = [];
    const local = (opcode, index) => body.push(opcode, ...number(index));
    for (let i = 1; i <= count; i++) { local(0x20, 0); local(0x20, 0); body.push(0x6a); local(0x21, i); }
    for (let i = 0; i < count; i++) body.push(0x02, 0x40);
    local(0x20, 0);
    body.push(0x0e, ...number(count));
    for (let i = 0; i <= count; i++) body.push(...number(i % count));
    for (let i = 0; i < count; i++) { body.push(0x0b); local(0x20, i + 1); local(0x21, (i + 7) % count + 1); }
    local(0x20, 0);
    for (let i = 1; i <= count; i++) { local(0x20, i); body.push(0x6a); }
    body.push(0x1a);
    return module(count, body);
};
"""

PAGE = (
    """<!doctype html>
<title>running</title>
<body>
<script>
"""
    + SHAPES
    + """
const fail = what => { document.title = "FAIL " + what; throw new Error(what); };
const rejects = async (promise, type) => {
    try { await promise; } catch (error) {
        if (error instanceof type) return;
        fail("rejected with " + error);
    }
    fail("not rejected with " + type.name);
};
(async () => {
    // (module (import "m" "f" (func)) (func (export "g") call 0))
    const small = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 0x60, 0, 0, 2, 7, 1, 1, 109, 1, 102, 0, 0,
        3, 2, 1, 0, 7, 5, 1, 1, 103, 0, 1, 10, 6, 1, 4, 0, 0x10, 0, 0x0b]);
    let called = 0;
    const source = await WebAssembly.instantiate(small, { m: { f: () => called++ } });
    source.instance.exports.g();
    if (called !== 1 || !(source.module instanceof WebAssembly.Module)) fail("instantiate");
    if (!(await WebAssembly.compile(small) instanceof WebAssembly.Module)) fail("compile");
    new WebAssembly.Module(small);
    await rejects(WebAssembly.instantiate(small), TypeError);

    const bad = new Uint8Array([1, 2, 3]);
    await rejects(WebAssembly.compile(bad), WebAssembly.CompileError);
    await rejects(WebAssembly.instantiate(bad), WebAssembly.CompileError);
    const tooComplex = table(5000);
    await rejects(WebAssembly.compile(tooComplex), RangeError);
    await rejects(WebAssembly.instantiate(tooComplex), RangeError);
    try { new WebAssembly.Module(tooComplex); fail("the constructor took it"); } catch (error) {
        if (!(error instanceof RangeError)) fail("the constructor threw " + error);
    }

    // A frame that is removed while its module is compiled: nothing comes of its promise, and nothing breaks.
    const frame = document.body.appendChild(document.createElement("iframe"));
    frame.contentWindow.WebAssembly.compile(table(300)).then(() => fail("the removed frame was told"));
    frame.remove();

    const slow = table(400);
    let ticks = 0;
    const timer = setInterval(() => ticks++, 10);
    const started = performance.now();
    const compiled = WebAssembly.compile(slow);
    const returned = performance.now() - started;
    await compiled;
    const taken = performance.now() - started;
    clearInterval(timer);
    console.log(`B1890 compile: the call took ${returned} ms, the module ${taken} ms, ${ticks} ticks`);
    if (ticks < 3) fail(`the timer fired ${ticks} times in ${taken} ms`);
    if (returned > taken / 2) fail(`the call held the page for ${returned} of ${taken} ms`);
    document.title = "PASS";
})().catch(error => { if (!document.title.startsWith("FAIL")) document.title = "FAIL " + error; });
</script>
"""
).encode()

# Compiles without end while the script waits. Its tab is closed.
WAITING = (
    """<!doctype html>
<title>waiting</title>
<script>
"""
    + SHAPES
    + """
const slow = table(400);
setTimeout(() => {
    navigator.sendBeacon("/started");
    for (;;) new WebAssembly.Module(slow);
}, 100);
</script>
"""
).encode()

# Set when the page above has begun to compile.
STARTED = threading.Event()


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        body = WAITING if self.path == "/waiting" else PAGE
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self) -> None:
        STARTED.set()
        self.send_response(204)
        self.end_headers()

    def log_message(self, format: str, *args: object) -> None:
        pass


def call(url: str, method: str, body: object = None) -> object:
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(url, data=data, method=method, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
        return json.load(response)["value"]


def title_of(base: str) -> str:
    deadline = time.monotonic() + TIMEOUT
    while (title := str(call(f"{base}/title", "GET"))) in ("running", "") and time.monotonic() < deadline:
        time.sleep(0.2)
    return title


def check(driver: str, page: str) -> str:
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
    call(f"{base}/url", "POST", {"url": page})
    title = title_of(base)
    if title != "PASS":
        return f"the page says {title!r}"

    tab = call(f"{base}/window/new", "POST", {"type": "tab"})["handle"]
    call(f"{base}/window", "POST", {"handle": tab})
    call(f"{base}/url", "POST", {"url": f"{page}waiting"})
    if not STARTED.wait(TIMEOUT):
        return "the second tab did not start to compile"
    call(f"{base}/window", "DELETE")
    call(f"{base}/window", "POST", {"handle": first})
    # The closed tab is interrupted after a wait, while it waits for a compile. The first tab goes on.
    call(f"{base}/url", "POST", {"url": f"{page}again"})
    title = title_of(base)
    if title != "PASS":
        return f"after a tab was closed while it compiled, the page says {title!r}"
    return ""


def main() -> int:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    with tempfile.TemporaryFile("w+") as log:
        program = subprocess.Popen(
            [
                sys.argv[1],
                "--headless",
                f"--webdriver={port}",
                "--pref",
                "dom_webassembly_boa_enabled=true",
                "about:blank",
            ],
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        try:
            problem = check(f"http://127.0.0.1:{port}", f"http://127.0.0.1:{server.server_port}/")
            if not problem and program.poll() is not None:
                problem = f"servoshell ended with status {program.returncode}"
        except (OSError, urllib.error.URLError) as error:
            problem = f"WebDriver: {error}"
        finally:
            program.kill()
            program.wait()
        log.seek(0)
        output = log.read()
    if not problem and "panicked" in output:
        problem = "the log holds 'panicked'"
    for line in output.splitlines():
        if "B1890" in line:
            print(line)
    if problem:
        print(output[-6000:])
        print(f"wasm-compile: {problem}")
        return 1
    print("wasm-compile: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
