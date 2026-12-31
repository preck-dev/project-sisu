# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Issue 2485: private memory, time to open a tab and a frame, and the idlharness tests, before and after.

Usage: late-measure.py measure|mutants|fork-mutants
`measure` wants target/release/servoshell-before and -after.
"""

import functools
import http.server
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

RESULTS = Path(os.environ.get("JOB_RESULTS", "job-results")).resolve()
ROOT = Path.cwd()
DRIVER = "http://127.0.0.1:7000"
PAGE = """<!doctype html><meta charset=utf-8><title>page</title><div id=a class=b><a href=x>x</a><ul></ul>
<form><input name=q value=1><button>b</button></form><canvas width=10 height=10></canvas></div><script>
const a = document.getElementById('a'); const u = a.querySelector('ul');
for (let i = 0; i < 50; i++) { const l = document.createElement('li'); l.textContent = i; l.classList.add('c');
  l.dataset.n = i; l.style.color = 'red'; l.addEventListener('click', () => {}); u.appendChild(l); }
u.querySelectorAll('li').forEach(l => l.getBoundingClientRect()); getComputedStyle(a).color;
new URL('/x?y=1', location).searchParams.get('y'); new FormData(a.querySelector('form')).get('q');
a.querySelector('canvas').getContext('2d').fillRect(0, 0, 5, 5); localStorage.setItem('k', 'v');
new MutationObserver(() => {}).observe(a, {childList: true}); history.length; navigator.userAgent;
fetch('/blank.html').then(r => r.text()); setTimeout(() => performance.now(), 0);
</script>"""


def serve() -> str:
    folder = ROOT / "late-pages"
    folder.mkdir(exist_ok=True)
    (folder / "page.html").write_text(PAGE)
    (folder / "blank.html").write_text("<!doctype html><title>blank</title>")

    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *args: object) -> None:
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(folder)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_address[1]}"


def call(method: str, path: str, body: object = None) -> object:
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(DRIVER + path, data, {"Content-Type": "application/json"}, method=method)
    with urllib.request.urlopen(request, timeout=120) as answer:
        return json.load(answer)["value"]


class Browser:
    def __init__(self, side: str) -> None:
        program = ROOT / "target" / "release" / f"servoshell-{side}"
        self.log = open(RESULTS / f"servoshell-{side}.log", "ab")
        self.process = subprocess.Popen([program, "-z", "--webdriver=7000", "about:blank"],
                                        stdout=self.log, stderr=subprocess.STDOUT)  # fmt: skip
        for _ in range(100):
            try:
                self.session = "/session/" + call("POST", "/session", {"capabilities": {}})["sessionId"]
                return
            except OSError:
                time.sleep(0.2)
        raise RuntimeError("no WebDriver")

    def new_tab(self) -> None:
        handle = call("POST", self.session + "/window/new", {"type": "tab"})["handle"]
        call("POST", self.session + "/window", {"handle": handle})

    def go(self, url: str) -> None:
        call("POST", self.session + "/url", {"url": url})

    def script(self, script: str) -> object:
        return call("POST", self.session + "/execute/async", {"script": script, "args": []})

    def close(self) -> None:
        self.process.kill()
        self.process.wait()
        self.log.close()


def private_mib(pid: int) -> float:
    total = 0
    for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
        if line.startswith(("Private_Clean:", "Private_Dirty:")):
            total += int(line.split()[1])
    for task in Path(f"/proc/{pid}/task").iterdir():
        for child in (task / "children").read_text().split():
            total += private_mib(int(child)) * 1024
    return total / 1024


def settled(pid: int) -> float:
    looks = [private_mib(pid)]
    for _ in range(30):
        time.sleep(2)
        looks.append(private_mib(pid))
        if len(looks) > 3 and max(looks[-3:]) - min(looks[-3:]) < 0.01 * looks[-1]:
            break
    return looks[-1]


def memory(side: str, base: str, tabs: int, page: str) -> float:
    browser = Browser(side)
    try:
        for tab in range(tabs):
            if tab:
                browser.new_tab()
            if page != "about:blank":
                browser.go(base + page)
        time.sleep(10)
        return settled(browser.process.pid)
    finally:
        browser.close()


FRAMES = """const done = arguments[arguments.length - 1];
(async () => { const t = performance.now();
  for (let i = 0; i < 100; i++) await new Promise(r => { const f = document.createElement('iframe');
    f.onload = r; f.src = '/blank.html'; document.body.appendChild(f); });
  done((performance.now() - t) / 100); })();"""


def times(side: str, base: str) -> dict[str, float]:
    browser = Browser(side)
    try:
        browser.go(base + "/blank.html")
        frame = browser.script(FRAMES)
        browser.go(base + "/blank.html")
        opened = []
        for _ in range(40):
            start = time.perf_counter()
            browser.new_tab()
            browser.script("const d = arguments[0]; document.body; d(1);")
            opened.append((time.perf_counter() - start) * 1000)
        return {"frame_ms": frame, "tab_ms": statistics.median(opened)}
    finally:
        browser.close()


def idlharness(side: str) -> dict[str, str]:
    tests = sorted(
        str(path.relative_to(ROOT))
        for path in (ROOT / "tests/wpt/tests").rglob("*idlharness*")
        if re.search(r"(\.(any|window|worker)\.js|\.html)$", path.name)
        and not {"resources", "support"} & set(path.parts)
    )
    shutil.copy(ROOT / f"target/release/servoshell-{side}", ROOT / "target/release/servoshell")
    log = RESULTS / f"idlharness-{side}.raw"
    with open(RESULTS / f"idlharness-{side}.log", "wb") as out:
        subprocess.run(["timeout", "2400", "./mach", "test-wpt", "--release", "--processes", "4",
                        "--log-raw", str(log), *tests], stdout=out, stderr=subprocess.STDOUT, check=False)  # fmt: skip
    found = {}
    for line in log.read_text().splitlines():
        entry = json.loads(line)
        if entry.get("action") == "test_status":
            found[f"{entry['test']} :: {entry['subtest']}"] = entry["status"]
        elif entry.get("action") == "test_end":
            found[entry["test"]] = entry["status"]
    print(f"idlharness {side}: {len(tests)} files, {len(found)} results", flush=True)
    return found


def say(text: str) -> None:
    print(text, flush=True)
    with open(RESULTS / "summary.md", "a") as out:
        out.write(text + "\n")


def measure() -> None:
    subprocess.run("echo never | sudo tee /sys/kernel/mm/transparent_hugepage/enabled", shell=True, check=False)
    base = serve()
    values: dict[tuple[str, str], list[float]] = {}
    for side in ("before", "after", "after", "before", "before", "after"):
        for name, tabs, page in (("empty, 1 tab", 1, "about:blank"), ("empty, 10 tabs", 10, "about:blank"),
                                 ("page, 10 tabs", 10, "/page.html")):  # fmt: skip
            values.setdefault((name, side), []).append(memory(side, base, tabs, page))
        for name, value in times(side, base).items():
            values.setdefault((name, side), []).append(value)
        say(f"run of {side} done: " + json.dumps({k[0]: round(v[-1], 2) for k, v in values.items() if k[1] == side}))
    say("\n| figure (private MiB, ms) | before: median (min-max) | after: median (min-max) |\n| --- | --- | --- |")
    for name in dict.fromkeys(key[0] for key in values):
        cells = [f"{statistics.median(v):.2f} ({min(v):.2f}-{max(v):.2f})"
                 for v in (values[name, "before"], values[name, "after"])]  # fmt: skip
        say(f"| {name} | {cells[0]} | {cells[1]} |")
    compare()


def compare() -> None:
    before, after = idlharness("before"), idlharness("after")
    good = ("PASS", "OK")
    worse = sorted(k for k, v in before.items() if v in good and after.get(k) not in good)
    better = sorted(k for k, v in after.items() if v in good and before.get(k) not in good)
    say(f"\nidlharness: passing before {sum(v in good for v in before.values())} of {len(before)}, after "
        f"{sum(v in good for v in after.values())} of {len(after)}; passed before only: {len(worse)}, "
        f"after only: {len(better)}")  # fmt: skip
    for key in worse[:60]:
        say(f"- before only: {key} (after: {after.get(key)})")


INTERFACE = "preck/js/src/boa/dom/interface.rs"
BROWSER_MUTANTS = {
    "made at once": (INTERFACE, "late::defer(&prototype, Box::new(members));",
                     "late::defer(&prototype, Box::new(members));\n"
                     "        let _ = prototype.has_own_property(boa_engine::js_string!(\"x\"), cx.boa_context());"),
    "condition ignored": (INTERFACE, "if skipped.next_if_eq(&&row).is_some() {\n                continue;",
                          "if skipped.next_if_eq(&&row).is_some() {"),
    "array method not used": (INTERFACE, "array_methods.next().cloned()", "Some(boa_engine::JsValue::undefined())"),
}  # fmt: skip
LATE = "core/engine/src/object/late.rs"
FORK_MUTANTS = {
    "not ordinary to the host": ("core/engine/src/object/jsobject.rs", " || self.is::<super::late::Late>()", ""),
    "not completed": ("core/engine/src/object/jsobject.rs", "super::late::make(&self.clone().upcast());", ""),
    "new ones after": (LATE, "    pending.make(object);\n    for (key, property) in there {\n"
                             "        object.insert_property(key, property);\n    }\n",
                       "    for (key, property) in there {\n        object.insert_property(key, property);\n    }\n"
                       "    pending.make(object);\n"),
    **{f"no {name}": (LATE, f"    __{name}__: {name},\n", "")
       for name in ("get_own_property", "define_own_property", "has_property", "get", "try_get", "set",
                    "delete", "own_property_keys", "prevent_extensions")},
}  # fmt: skip


def mutants(folder: Path, table: dict[str, tuple[str, str, str]], command: list[str]) -> None:
    for name, (file, old, new) in {"unchanged": (None, "", ""), **table}.items():
        text = (folder / file).read_text() if file else ""
        if file:
            assert text.count(old) == 1, name
            (folder / file).write_text(text.replace(old, new))
        log = RESULTS / f"mutant-{name.replace(' ', '-')}.log"
        with open(log, "wb") as out:
            status = subprocess.run(["timeout", "3000", *command], cwd=folder, stdout=out,
                                    stderr=subprocess.STDOUT, check=False).returncode  # fmt: skip
        failed = re.findall(r"^test (\S+) \.\.\. FAILED|^error(?:\[\w+\])?: (.*)", log.read_text(), re.M)
        say(f"- {name}: exit {status} {[a or b for a, b in failed][:4]}")
        if file:
            (folder / file).write_text(text)


if __name__ == "__main__":
    RESULTS.mkdir(parents=True, exist_ok=True)
    if sys.argv[1] == "measure":
        measure()
    elif sys.argv[1] == "idlharness":
        compare()
    elif sys.argv[1] == "mutants":
        mutants(ROOT, BROWSER_MUTANTS, ["cargo", "test", "-p", "preck-js", "--test", "dom_late_members"])
    else:
        mutants(ROOT.parent / "boa", FORK_MUTANTS,
                ["cargo", "test", "-p", "boa_engine", "--features", "annex-b,float16", "--lib", "late::"])  # fmt: skip
