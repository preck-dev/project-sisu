# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""WebAssembly is compiled off the page's thread (issue #1890), in a process of its own (issue #1990), also from a
`Response` (issue #1953). For a build on Boa, with `preck-wasm-compiler` beside it, as `./mach build --features boa`
leaves them.

    python3 tests/boa/wasm-compile/run.py target/debug/servoshell [--multiprocess --sandbox]

Options after the program are the browser's. No preference is set: `WebAssembly` is on by default (issue #1953).

The page compiles a module that takes long, and its timer must fire meanwhile. It also sees the ways a compile can
end through the promise forms, the streaming forms and `new WebAssembly.Module`, asks a page whose content
security policy forbids WebAssembly, and leaves a frame and closes a tab while they compile. At last a tab whose
workers compile without end stays open, and the other tab's module must get its turn. On Linux the browser is then
killed, and no compiler may live on.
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
// `count` times `i32.eqz`: a compiler reaches its limit of memory on it within seconds.
const chain = count => {
    const code = count + 5;
    const head = [0, 97, 115, 109, 1, 0, 0, 0, ...section(1, [1, 0x60, 1, 0x7f, 0]), ...section(3, [1, 0]),
        10, ...number(1 + number(code).length + code), 1, ...number(code), 0, 0x20, 0];
    const bytes = new Uint8Array(head.length + count + 2);
    bytes.set(head);
    bytes.fill(0x45, head.length, head.length + count);
    bytes.set([0x1a, 0x0b], head.length + count);
    return bytes;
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

    // Memories, tables, globals and references need no compiler in this process (issue #1990).
    const memory = new WebAssembly.Memory({ initial: 1 });
    memory.grow(1);
    if (memory.buffer.byteLength !== 131072) fail("Memory");
    const functions = new WebAssembly.Table({ element: "anyfunc", initial: 1 });
    functions.set(0, source.instance.exports.g);
    functions.get(0)();
    if (called !== 2) fail("Table");
    const held = {};
    const references = new WebAssembly.Table({ element: "externref", initial: 1 }, held);
    const global = new WebAssembly.Global({ value: "externref", mutable: true }, held);
    if (references.get(0) !== held || global.value !== held) fail("externref");
    called = 1;

    const bad = new Uint8Array([1, 2, 3]);
    await rejects(WebAssembly.compile(bad), WebAssembly.CompileError);
    await rejects(WebAssembly.instantiate(bad), WebAssembly.CompileError);
    const tooComplex = chain(7000000);
    await rejects(WebAssembly.compile(tooComplex), RangeError);
    await rejects(WebAssembly.instantiate(tooComplex), RangeError);
    try { new WebAssembly.Module(tooComplex); fail("the constructor took it"); } catch (error) {
        if (!(error instanceof RangeError)) fail("the constructor threw " + error);
    }

    // The streaming forms.
    const streamed = await WebAssembly.instantiateStreaming(fetch("/wasm/ok"), { m: { f: () => called++ } });
    streamed.instance.exports.g();
    if (called !== 2 || !(streamed.module instanceof WebAssembly.Module)) fail("instantiateStreaming");
    for (const source of [
        fetch("/wasm/ok"),
        fetch("/wasm/capitals"),
        new Response(small, { headers: { "Content-Type": "application/wasm" } }),
    ]) {
        if (!(await WebAssembly.compileStreaming(source) instanceof WebAssembly.Module)) fail("compileStreaming");
    }
    const used = await fetch("/wasm/ok");
    await used.arrayBuffer();
    for (const source of [
        fetch("/wasm/parameter"),
        fetch("/wasm/text"),
        fetch("/wasm/untyped"),
        fetch("/wasm/missing"),
        used,
        small,
    ]) {
        await rejects(WebAssembly.compileStreaming(source), TypeError);
    }
    await rejects(WebAssembly.instantiateStreaming(fetch("/wasm/ok")), TypeError);
    await rejects(WebAssembly.instantiateStreaming(fetch("/wasm/ok"), 1), TypeError);
    await rejects(WebAssembly.instantiateStreaming(fetch("/wasm/bad")), WebAssembly.CompileError);
    const reason = {};
    for (const call of ["compileStreaming", "instantiateStreaming"]) {
        try {
            await WebAssembly[call](Promise.reject(reason));
            fail(call + " took a rejected source");
        } catch (error) {
            if (error !== reason) fail(call + " rejected with " + error);
        }
    }

    // Tags and exceptions. `(module (import "m" "t" (tag (param i32))) (import "m" "f" (func))
    // (func (export "run") (result i32) …))`: the value that `f` threw with the tag, else -1.
    const catching = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 12, 3, 0x60, 1, 0x7f, 0, 0x60, 0, 0,
        0x60, 0, 1, 0x7f, 2, 14, 2, 1, 109, 1, 116, 4, 0, 0, 1, 109, 1, 102, 0, 1, 3, 2, 1, 2,
        7, 7, 1, 3, 114, 117, 110, 0, 1, 10, 18, 1, 16, 0, 0x02, 0x7f, 0x1f, 0x40, 1, 0, 0, 0, 0x10, 0, 0x0b,
        0x41, 0x7f, 0x0b, 0x0b]);
    const tag = new WebAssembly.Tag({ parameters: ["i32"] });
    let thrown = new WebAssembly.Exception(tag, [7]);
    const handled = await WebAssembly.instantiate(catching, { m: { t: tag, f: () => { throw thrown; } } });
    if (handled.instance.exports.run() !== 7) fail("Wasm did not catch the exception");
    thrown = new WebAssembly.Exception(new WebAssembly.Tag({ parameters: [] }), []);
    try { handled.instance.exports.run(); fail("caught by another tag"); } catch (error) {
        if (error !== thrown) fail("another object came out: " + error);
    }
    if (String(thrown) !== "[object WebAssembly.Exception]" || thrown.is(tag) || thrown.stack !== undefined)
        fail("the exception of another tag");
    // `(module (tag (export "t") (param i32)) (func (export "throw") i32.const 9 throw 0))`
    const throwing = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 8, 2, 0x60, 1, 0x7f, 0, 0x60, 0, 0,
        3, 2, 1, 1, 13, 3, 1, 0, 0, 7, 13, 2, 1, 116, 4, 0, 5, 116, 104, 114, 111, 119, 0, 0,
        10, 8, 1, 6, 0, 0x41, 9, 0x08, 0, 0x0b]);
    const thrower = (await WebAssembly.instantiate(throwing)).instance.exports;
    try { thrower.throw(); fail("nothing was thrown"); } catch (error) {
        if (!(error instanceof WebAssembly.Exception) || !error.is(thrower.t) || error.getArg(thrower.t, 0) !== 9)
            fail("not the exception of Wasm: " + error);
    }
    if (!(thrower.t instanceof WebAssembly.Tag)) fail("the exported tag");
    const jsTag = WebAssembly.JSTag;
    if (!(jsTag instanceof WebAssembly.Tag) || jsTag !== WebAssembly.JSTag) fail("JSTag");

    // A `new.target` of another realm whose `prototype` is no object: the prototype is that realm's.
    const other = document.body.appendChild(document.createElement("iframe"));
    const foreign = new other.contentWindow.Function();
    foreign.prototype = 1;
    for (const [name, args] of [["Module", [small]], ["CompileError", []], ["LinkError", []], ["RuntimeError", []]]) {
        const made = Reflect.construct(WebAssembly[name], args, foreign.bind());
        if (Object.getPrototypeOf(made) !== other.contentWindow.WebAssembly[name].prototype)
            fail("not the prototype of the other realm: " + name);
    }
    other.remove();
    if (Object.getPrototypeOf(WebAssembly) !== Object.prototype) fail("the prototype of the namespace");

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

# A tab with workers that each compile without end. It stays open.
BUSY = (
    """<!doctype html>
<title>busy</title>
<script>
const source = `"""
    + SHAPES.replace("`", "\\`")
    + """
const slow = table(400);
postMessage("started");
for (;;) new WebAssembly.Module(slow);
`;
const url = URL.createObjectURL(new Blob([source], { type: "text/javascript" }));
let started = 0;
for (let i = 0; i < 4; i++) {
    new Worker(url).onmessage = () => { if (++started === 4) navigator.sendBeacon("/started"); };
}
</script>
"""
).encode()

# One small module, while the tab above compiles.
QUICK = b"""<!doctype html>
<title>running</title>
<script>
const started = performance.now();
WebAssembly.compile(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0])).then(() => {
    console.log(`B1890 turn: a small module beside four busy workers took ${performance.now() - started} ms`);
    document.title = "PASS";
}, error => { document.title = "FAIL " + error; });
</script>
"""

# Its content security policy does not let it compile.
FORBIDDEN = b"""<!doctype html>
<title>running</title>
<script>
const small = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
(async () => {
    for (const compile of [
        () => WebAssembly.compile(small),
        () => WebAssembly.compileStreaming(fetch("/wasm/ok")),
        () => WebAssembly.instantiateStreaming(fetch("/wasm/ok")),
    ]) {
        try {
            await compile();
            document.title = "FAIL compiled by " + compile;
            return;
        } catch (error) {
            if (!(error instanceof WebAssembly.CompileError)) {
                document.title = "FAIL " + compile + " rejected with " + error;
                return;
            }
        }
    }
    document.title = "PASS";
})();
</script>
"""

# (module (import "m" "f" (func)) (func (export "g") call 0))
SMALL = bytes.fromhex(
    "0061736d01000000"  # header
    "010401600000"  # one type: no arguments, no results
    "020701016d01660000"  # import m.f
    "03020100"  # one function
    "070501016700 01"  # export it as g
    "0a0601040010000b"  # which calls the import
)

# What `/wasm/<name>` answers with: status, `Content-Type`, body.
RESPONSES = {
    "ok": (200, "application/wasm", SMALL),
    "capitals": (200, "Application/WASM", SMALL),
    "parameter": (200, "application/wasm;charset=utf-8", SMALL),
    "text": (200, "text/plain", SMALL),
    "untyped": (200, None, SMALL),
    "missing": (404, "application/wasm", SMALL),
    "bad": (200, "application/wasm", b"\x01\x02\x03"),
}

# Set when a page above has begun to compile.
STARTED = threading.Event()


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        status, kind = 200, "text/html"
        body = {"/waiting": WAITING, "/forbidden": FORBIDDEN, "/busy": BUSY, "/quick": QUICK}.get(self.path, PAGE)
        if self.path.startswith("/wasm/"):
            status, kind, body = RESPONSES[self.path.removeprefix("/wasm/")]
        self.send_response(status)
        if kind is not None:
            self.send_header("Content-Type", kind)
        if self.path == "/forbidden":
            self.send_header("Content-Security-Policy", "script-src 'unsafe-inline'")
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


def compilers_of(parent: int) -> list[int]:
    """The compiler processes that `parent` has started and that run. Linux only."""
    found = []
    for entry in os.listdir("/proc"):
        try:
            with open(f"/proc/{int(entry)}/stat") as file:
                name, rest = file.read().split("(", 1)[1].rsplit(")", 1)
        except (ValueError, OSError):
            continue
        state, ppid = rest.split()[:2]
        # The kernel keeps 15 bytes of a name.
        if name == "preck-wasm-compiler"[:15] and int(ppid) == parent and state != "Z":
            found.append(int(entry))
    return found


def runs(pid: int) -> bool:
    try:
        with open(f"/proc/{pid}/stat") as file:
            return file.read().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError:
        return False


def left_behind(program: subprocess.Popen) -> str:
    """Kills the browser while the busy tab compiles. Gives what is wrong, or an empty text."""
    deadline = time.monotonic() + TIMEOUT
    while not (compilers := compilers_of(program.pid)):
        if time.monotonic() > deadline:
            return "no compiler runs beside the busy tab"
        time.sleep(0.05)
    program.kill()
    program.wait()
    deadline = time.monotonic() + 1
    while any(map(runs, compilers)):
        if time.monotonic() > deadline:
            return "a compiler lived on after the browser was killed"
        time.sleep(0.05)
    return ""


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

    call(f"{base}/url", "POST", {"url": f"{page}forbidden"})
    title = title_of(base)
    if title != "PASS":
        return f"the page that may not compile says {title!r}"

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

    STARTED.clear()
    busy = call(f"{base}/window/new", "POST", {"type": "tab"})["handle"]
    call(f"{base}/window", "POST", {"handle": busy})
    call(f"{base}/url", "POST", {"url": f"{page}busy"})
    if not STARTED.wait(TIMEOUT):
        return "the workers did not start to compile"
    call(f"{base}/window", "POST", {"handle": first})
    call(f"{base}/url", "POST", {"url": f"{page}quick"})
    title = title_of(base)
    if title != "PASS":
        return f"beside a tab whose workers compile, the page says {title!r}"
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
                *sys.argv[2:],
                "about:blank",
            ],
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        try:
            problem = check(f"http://127.0.0.1:{port}", f"http://127.0.0.1:{server.server_port}/")
            if not problem and program.poll() is not None:
                problem = f"servoshell ended with status {program.returncode}"
            if not problem and sys.platform == "linux":
                problem = left_behind(program)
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
