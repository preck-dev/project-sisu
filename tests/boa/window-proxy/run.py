# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Loads the pages of this folder from two origins in a servoshell (issues #625, #626, #632, #854, #1011, #1012,
#1040, #1243, #1392, #1449, #1671, #1820, #1866, #1867, #1868, #1975, #1997,
#2030, #2056, #2057, #2120 and #2679). The Boa build loads all of them; the SpiderMonkey build loads named.html, scripts.html,
dictionaries.html and ports.html, which are about code that both engines share, and wasm-frames.html, open.html,
circles.html, returning.html and third-thread.html, whose
lines say what the Boa build is to do as SpiderMonkey does. It loads module-errors.html too: the engine tests are
built with Boa only.
blobs.html runs on SpiderMonkey too, in components/servo/tests/multiprocess/blob_slices_collected.rs.

    python3 tests/boa/window-proxy/run.py target/debug/servoshell [page ...]

Fails unless every line that a page logs with its tag says PASS, there are as many as below, and the last is DONE.
A page is left as soon as DONE is logged, unless the program is told to end by itself (`--exit`).
"""

import functools
import http.server
import os
import re
import subprocess
import sys
import threading
import urllib.parse
from pathlib import Path

# The page, the tag of its lines, how many of them say PASS and what servoshell is given for it.
PAGES = [
    ("index.html", "W625", 87, []),
    ("named.html", "W632", 43, []),
    ("scripts.html", "W1866", 10, []),
    ("ports.html", "W1868", 6, []),
    ("module-errors.html", "W2362", 5, []),
    ("dictionaries.html", "W1975", 6, []),
    ("imports.html", "W1820", 8, []),
    ("prototypes.html", "W1011", 18, []),
    ("circles.html", "W2030", 50, []),
    ("caches.html", "W1040", 7, []),
    ("late-interfaces.html", "W2679", 47, []),
    ("open.html", "W1243", 16, []),
    ("settings.html", "W854", 27, ["--pref", "dom_testbinding_enabled=true"]),
    ("incumbent.html", "W1449", 3, ["--pref", "dom_testbinding_enabled=true"]),
    ("rejections.html", "W1449", 1, []),
    ("leaving.html", "W1449", 1, ["--multiprocess", "--exit"]),
    ("console.html", "W1867", 3, []),
    ("formatted-date.html", "W1997", 3, ["--pref=dom_testutils_enabled"]),
    ("messages.html", "W1821", 16, []),
    ("cross-origin.html", "W1821", 29, []),
    ("navigation.html", "W1821", 28, []),
    ("returning.html", "W2057", 10, []),
    ("returning.html", "W2057", 10, ["--multiprocess"]),
    ("third-thread.html", "W2056", 16, ["--pref=dom_servo_helpers_enabled", "--pref=dom_testutils_enabled"]),
    (
        "third-thread.html",
        "W2056",
        16,
        ["--pref=dom_servo_helpers_enabled", "--pref=dom_testutils_enabled", "--multiprocess"],
    ),
    ("freed.html", "W1671", 3, ["--pref=dom_testutils_enabled", "--pref=dom_webgl2_enabled"]),
    ("freed.html", "W1671", 3, ["--pref=dom_testutils_enabled", "--pref=dom_webgl2_enabled", "--multiprocess"]),
    (
        "wasm-frames.html",
        "W2120",
        2,
        ["--pref=dom_testutils_enabled", "--pref=dom_webassembly_boa_enabled"],
    ),
    (
        "blobs.html",
        "W1392",
        60,
        [
            "--pref=dom_testutils_enabled",
            "--pref=dom_servo_helpers_enabled",
            "--pref=dom_testing_html_input_element_select_files_enabled",
        ],
    ),
]
# The query of a page that wants one in place of the other origin: for blobs.html the path of a file that begins with
# the ten digits, which it reads as a chosen file.
QUERIES = {"blobs.html": urllib.parse.quote(str(Path(__file__).resolve().parent / "digits.txt"))}
# What the WebGL thread is to be told to delete while a page runs, no more and no less. The page lets go of 100 objects
# of each kind (two shaders for a program), of 100 vertex arrays whose buffers it has deleted before, and of 100
# textures whose context is that of a removed frame.
DELETED = {
    "W1671": {
        "Buffer": 200,
        "Framebuffer": 100,
        "Program": 100,
        "Query": 100,
        "Renderbuffer": 100,
        "Sampler": 100,
        "Shader": 200,
        "Sync": 100,
        "Texture": 200,
        "TransformFeedback": 100,
        "VertexArray": 200,
    }
}
WEBGL_LOG = "webgl::webgl_thread=trace"
WEBGL_COMMAND = re.compile(r"processing WebGLCommand\((WebGLContextId\(\d+\)), (\w+)")
WEBGL_CONTEXT_GOES = re.compile(r"processing RemoveContext\((WebGLContextId\(\d+\))\)")
TIMEOUT = 240
# How the program's own hook writes a panic.
PANIC = re.compile(r"\(thread .*, at ")


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:
        pass


def serve() -> str:
    """Serves this folder on a free port of 127.0.0.1 until the program ends, and gives its address."""
    handler = functools.partial(Quiet, directory=str(Path(__file__).parent))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}/"


def deleted_as_expected(log: list[str], expected: dict[str, int]) -> bool:
    """Whether the WebGL thread's log has the deletions expected, one context that went, and nothing for it after."""
    deleted: dict[str, int] = {}
    gone = set()
    late = []
    for line in log:
        if match := WEBGL_CONTEXT_GOES.search(line):
            gone.add(match[1])
        elif match := WEBGL_COMMAND.search(line):
            if match[1] in gone:
                late.append(line)
            if match[2].startswith("Delete"):
                kind = match[2].removeprefix("Delete")
                deleted[kind] = deleted.get(kind, 0) + 1
    if deleted == expected and len(gone) == 1 and not late:
        return True
    print(f"deleted: {deleted}\nexpected: {expected}\ncontexts gone: {len(gone)}, expected 1\nsent after: {late[:5]}")
    return False


def load(servoshell: str, address: str, tag: str, expected: int, options: list[str]) -> bool:
    program = subprocess.Popen(
        [servoshell, "--headless", *options, address],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        env={**os.environ, "RUST_LOG": WEBGL_LOG} if tag in DELETED else None,
    )
    timer = threading.Timer(TIMEOUT, program.kill)
    timer.start()
    log = []
    done = False
    for line in program.stdout:
        log.append(line)
        if tag in line:
            print(line, end="")
        if f"{tag} DONE" in line:
            done = True
            # With `--exit` the program ends by itself, and what it says while it ends counts.
            if "--exit" not in options:
                break
    timer.cancel()
    program.kill()
    program.wait()

    lines = [line for line in log if tag in line]
    passes = sum(f"{tag} PASS" in line for line in lines)
    failed = any(f"{tag} FAIL" in line or "panicked" in line or PANIC.search(line) for line in log)
    if tag in DELETED and not deleted_as_expected(log, DELETED[tag]):
        failed = True
    if done and not failed and passes == expected:
        return True
    # A panic's message is above a backtrace that is longer than the end of the log that is printed.
    panic = next((at for at, line in enumerate(log) if "panicked" in line or "ERROR" in line), None)
    if panic is not None:
        print("".join(log[panic : panic + 5]))
    print("".join(log[-60:]))
    print(f"window-proxy, {tag}: done={done} failed={failed} passes={passes}, expected {expected}")
    return False


def main() -> int:
    here, other = serve(), serve()
    pages = [entry for entry in PAGES if not sys.argv[2:] or entry[0] in sys.argv[2:]]
    results = [
        load(sys.argv[1], f"{here}{page}?{QUERIES.get(page, other)}", tag, passes, options)
        for page, tag, passes, options in pages
    ]
    return 0 if results and all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
