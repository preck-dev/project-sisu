# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Fails unless a script deep in a recursion through native code leaves stack for layout (issue #1872).

    python3 tests/boa/stack/run.py target/debug/servoshell [servoshell options]

A page recurses through a getter and through event listeners, and at the bottom asks for the width of an element
with many ancestors, so that layout runs on what is left of the thread's stack. Many depths are tried, so that with
a stack that is too small one of them ends the process of the page.
"""

import http.server
import os
import subprocess
import sys
import tempfile
import threading
import time

TIMEOUT = 300
# The end of a content process is told in a warning of the constellation, which is not in the log by default.
LOG = "error,servo_constellation=warn"

PAGE = b"""<!doctype html>
<title>Stack</title>
<div id="host"></div>
<script>
const host = document.getElementById("host");
let inner = host;
for (let i = 0; i < 300; i++) inner = inner.appendChild(document.createElement("div"));
inner.textContent = "x";

let left = 0, width = 100;
const layout = () => { host.style.width = (width = width == 100 ? 200 : 100) + "px"; host.offsetWidth; };
const object = { get x() { return left-- > 0 ? this.x : layout(); } };
host.addEventListener("deeper", () => left-- > 0 ? host.dispatchEvent(new Event("deeper")) : layout());
// The deepest that is tried, and how to start. Listeners inside each other end at `limits::NATIVE_DEPTH_LIMIT` of
// `preck-js`, 200, and the layout at the bottom takes a few of those.
const recursions = {
    getter: [2500, () => object.x],
    event: [180, () => host.dispatchEvent(new Event("deeper"))],
};

async function run() {
    for (const [name, [deepest, recurse]] of Object.entries(recursions)) {
        for (let depth = 0; depth <= deepest; depth += 20) {
            left = depth;
            recurse();
            if (left != -1) throw new Error(name + " stopped at " + depth);
        }
        await fetch("/said/" + name);
    }
    await fetch("/said/done");
}
// An exception in a listener does not reach the caller, so `left` tells whether the bottom was reached.
run().catch(error => fetch("/said/error-" + encodeURIComponent(error.message)));
</script>
"""

SAID: list[str] = []


class Server(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        if self.path.startswith("/said/"):
            SAID.append(self.path.removeprefix("/said/"))
        data = PAGE if self.path == "/" else b""
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, format: str, *args: object) -> None:
        pass


def main() -> int:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryFile("w+b") as log:
        program = subprocess.Popen(
            [sys.argv[1], "--headless", *sys.argv[2:], f"http://127.0.0.1:{server.server_port}/"],
            stdout=log,
            stderr=subprocess.STDOUT,
            env={**os.environ, "RUST_LOG": LOG},
        )
        problem = ""
        deadline = time.monotonic() + TIMEOUT
        try:
            while not problem and "done" not in SAID:
                log.seek(0)
                # A content process that ends does not end the program.
                if b"content process of this page ended unexpectedly" in log.read():
                    problem = "the content process ended"
                elif any(said.startswith("error-") for said in SAID):
                    problem = "the page failed"
                elif program.poll() is not None:
                    problem = f"servoshell ended with status {program.returncode}"
                elif time.monotonic() > deadline:
                    problem = f"the page was not done in {TIMEOUT} s"
                time.sleep(0.2)
        finally:
            program.kill()
            program.wait()
        log.seek(0)
        output = log.read().decode(errors="replace")
    if problem:
        print(output[-6000:])
        print(f"stack: {problem}; the server has heard {SAID}")
        return 1
    print("stack: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
