# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Whether a page of the browser window has `WebAssembly` (issue #2131). For a build of `preck-shell` on Boa. A release
build (made with `PRECK_RELEASE_TAG` set) has it only with content processes
and the lockdown (`--sandbox`); any other build has it.

    python3 tests/boa/wasm-release/run.py target/debug/preck-shell absent|present [--multiprocess --sandbox]

Options after the word are the browser's. A page asks in its window and in a worker, tells the answers to a server of
this script, and the window takes a picture and ends. No preference is set. Linux needs a display (`xvfb-run`).
"""

import http.server
import os
import subprocess
import sys
import tempfile
import threading
import urllib.parse

TIMEOUT = 240

# The image holds back the page's `load`, and so the picture and the end of the program, until the worker has answered.
PAGE = b"""<!doctype html>
<title>WebAssembly</title>
<script>
const worker = new Worker(URL.createObjectURL(
    new Blob(["postMessage(typeof WebAssembly)"], { type: "text/javascript" })));
worker.onmessage = event => fetch(`/answer?window=${typeof WebAssembly}&worker=${event.data}`);
</script>
<img src="/wait">
"""

ANSWERED = threading.Event()
ANSWERS: dict[str, str] = {}


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        url = urllib.parse.urlsplit(self.path)
        body = b""
        if url.path == "/":
            body = PAGE
        elif url.path == "/answer":
            ANSWERS.update(urllib.parse.parse_qsl(url.query))
            ANSWERED.set()
        elif url.path == "/wait":
            ANSWERED.wait(TIMEOUT)
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: object) -> None:
        pass


def main() -> int:
    if len(sys.argv) < 3 or sys.argv[2] not in ("absent", "present"):
        print(__doc__)
        return 2
    program, expected, options = os.path.abspath(sys.argv[1]), sys.argv[2], sys.argv[3:]
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        command = [
            program,
            *options,
            "--profile",
            os.path.join(folder, "profile"),
            f"http://127.0.0.1:{server.server_port}/",
            "--screenshot",
            os.path.join(folder, "picture.png"),
        ]
        try:
            status = subprocess.run(command, timeout=TIMEOUT).returncode
        except subprocess.TimeoutExpired:
            status = "none: it did not end"
    name = " ".join([expected, *options])
    wanted = "undefined" if expected == "absent" else "object"
    if status != 0 or ANSWERS != {"window": wanted, "worker": wanted}:
        print(f"wasm-release ({name}): FAIL, exit status {status}, the page says {ANSWERS}")
        return 1
    print(f"wasm-release ({name}): PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
