# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Script time of our own test page on Windows' process heap, Boa beside SpiderMonkey (issue #2561).

Run as a job by hand on Windows, from the root of the repository. It builds servoshell twice with the release
profile (no recorded profile), then visits the page with both programs in turns."""

import http.server
import json
import os
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

ROOT = Path.cwd()
OUT = Path(os.environ.get("JOB_RESULTS", "job-results"))
TABS = 6
ROUNDS = 10

# Our own page: many small objects, strings, arrays and closures, then most of them replaced at random,
# so that the heap has holes. The seed is fixed.
PAGE = b"""<!doctype html><title>busy</title><script>
let seed = 7;
const random = n => (seed = (seed * 48271) % 2147483647) % n;
function record(i) {
  const r = {id: i, name: "item " + i + " " + "x".repeat(random(40)), tags: [i % 7, "t" + (i % 13)],
             at: {x: i % 640, y: i % 480}};
  if (i % 4 === 0) r.press = () => r.at.x + i;
  if (i % 16 === 0) r.data = new Array(8 + random(120)).fill(i);
  return r;
}
setTimeout(() => {
  const t0 = performance.now();
  const kept = [];
  for (let i = 0; i < 60000; i++) kept.push(record(i));
  const t1 = performance.now();
  for (let round = 0; round < 3; round++)
    for (let j = 0; j < 30000; j++) kept[random(kept.length)] = record(j);
  const t2 = performance.now();
  for (let i = 0; i < kept.length; i++) if (random(3) !== 0) kept[i] = null;
  window.kept = kept;
  document.title = JSON.stringify({build: t1 - t0, churn: t2 - t1});
}, 50);
</script>"""


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        self.send_response(200)
        self.send_header("content-type", "text/html")
        self.send_header("content-length", str(len(PAGE)))
        self.end_headers()
        self.wfile.write(PAGE)

    def log_message(self, *args: object) -> None:
        pass


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def call(base: str, method: str, path: str, body: dict | None = None) -> object:
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(base + path, data, {"content-type": "application/json"}, method=method)
    with urllib.request.urlopen(request, timeout=900) as answer:
        return json.load(answer)["value"]


def visit(program: Path, page: str) -> dict:
    """Seconds of script time on the page, summed over the tabs."""
    port = free_port()
    scratch = tempfile.mkdtemp()
    log = open(OUT / "browser.log", "ab")
    process = subprocess.Popen(
        [str(program), "--headless", "--window-size=1280x800", f"--config-dir={scratch}", f"--webdriver={port}",
         "about:blank"], stdout=log, stderr=log)  # fmt: skip
    try:
        for _ in range(600):
            with socket.socket() as s:
                if s.connect_ex(("127.0.0.1", port)) == 0:
                    break
            time.sleep(0.1)
        base = f"http://127.0.0.1:{port}"
        session = call(base, "POST", "/session", {"capabilities": {}})["sessionId"]
        base += f"/session/{session}"
        result = {"build": 0.0, "churn": 0.0}
        for tab in range(TABS):
            if tab:
                handle = call(base, "POST", "/window/new", {"type": "tab"})["handle"]
                call(base, "POST", "/window", {"handle": handle})
            call(base, "POST", "/url", {"url": page})
            for _ in range(3000):
                title = call(base, "GET", "/title")
                if title.startswith("{"):
                    break
                time.sleep(0.2)
            for key, value in json.loads(title).items():
                result[key] += value / 1000
        result["both"] = result["build"] + result["churn"]
        return result
    finally:
        process.kill()
        process.wait()
        log.close()
        shutil.rmtree(scratch, ignore_errors=True)


def build(name: str, features: str) -> Path:
    subprocess.run(f"mach.bat build --release --media-stack dummy {features}", shell=True, check=True)
    release = ROOT / "target" / "release"
    program = release / f"servoshell-{name}.exe"
    shutil.copy(release / "servoshell.exe", program)
    return program


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    programs = {"Boa": build("boa", ""), "SpiderMonkey": build("sm", "--features spidermonkey")}

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    page = f"http://127.0.0.1:{server.server_address[1]}/"
    runs = {name: [] for name in programs}
    for turn in range(ROUNDS):
        for name in list(programs) if turn % 2 == 0 else list(programs)[::-1]:
            result = visit(programs[name], page)
            print(turn, name, json.dumps(result), flush=True)
            runs[name].append(result)
            (OUT / "runs.json").write_text(json.dumps(runs))

    lines = [f"Seconds, median (smallest to largest) of {ROUNDS} runs in turns, {TABS} tabs.", ""]
    lines += ["| | Boa | SpiderMonkey |", "| --- | ---: | ---: |"]
    for key, label in (("build", "build the objects"), ("churn", "replace them"), ("both", "both")):
        cells = []
        for name in programs:
            values = [r[key] for r in runs[name]]
            cells.append(f"{statistics.median(values):.2f} ({min(values):.2f} to {max(values):.2f})")
        lines.append(f"| {label} | {' | '.join(cells)} |")
    (OUT / "summary.md").write_text("\n".join(lines) + "\n")
    print("\n".join(lines))


if __name__ == "__main__":
    sys.exit(main())
