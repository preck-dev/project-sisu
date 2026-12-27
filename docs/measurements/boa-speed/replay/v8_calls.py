#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""How often each function runs in V8 on a replayed visit.

Usage: v8_calls.py RECORDING URL OUT.json SECONDS

Drives Chromium (--jitless) over its debugging pipe and asks for exact counts (Profiler.startPreciseCoverage)
in every page, frame and worker from their first script on. The output holds the first 60 letters of each
function: keep it private.
"""

import json
import os
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

recording, url, out, seconds = sys.argv[1:]
with socket.socket() as free:
    free.bind(("127.0.0.1", 0))
    port = free.getsockname()[1]
proxy = subprocess.Popen(
    [sys.executable, str(Path(__file__).with_name("replay_proxy.py")), "replay", recording, str(port)]
)
time.sleep(1)
scratch = tempfile.mkdtemp(prefix="v8calls-")
to_read, to_write = os.pipe()
from_read, from_write = os.pipe()


def pipes() -> None:
    # The two may be 3 or 4 themselves: move them out of the way first.
    a, b = os.dup2(to_read, 100), os.dup2(from_write, 101)
    os.dup2(a, 3)
    os.dup2(b, 4)


browser = subprocess.Popen(
    ["/usr/bin/chromium", "--headless=new", "--no-sandbox", "--disable-gpu", "--window-size=1280,900", "--no-first-run",
     "--disable-background-networking", f"--user-data-dir={scratch}", "--ignore-certificate-errors", "--js-flags=--jitless",
     f"--proxy-server=http://127.0.0.1:{port}", "--remote-debugging-pipe", "about:blank"],
    preexec_fn=pipes, close_fds=False, start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
)  # fmt: skip
os.close(to_read)
os.close(from_write)
os.set_blocking(from_read, False)
number, buffer, answers, sessions = 0, b"", {}, {}
parsed: dict[str, int] = {}
again: set[str] = set()
gone: set[str] = set()


def send(method: str, session: str | None = None, **params: object) -> int:
    global number
    number += 1
    message = {"id": number, "method": method, "params": params}
    if session:
        message["sessionId"] = session
    os.write(to_write, json.dumps(message).encode() + b"\0")
    return number


def turn() -> None:
    """Reads what has come, and starts the counting in each new target."""
    global buffer
    try:
        while piece := os.read(from_read, 1 << 20):
            buffer += piece
    except BlockingIOError:
        pass
    *whole, buffer = buffer.split(b"\0")
    for text in whole:
        message = json.loads(text)
        if "id" in message:
            answers[message["id"]] = message
        elif message["method"] == "Target.attachedToTarget":
            session, info = message["params"]["sessionId"], message["params"]["targetInfo"]
            sessions[session] = info
            send("Target.setAutoAttach", session, autoAttach=True, waitForDebuggerOnStart=True, flatten=True)
            send("Profiler.enable", session)
            send("Profiler.startPreciseCoverage", session, callCount=True, detailed=False)
            send("Debugger.enable", session)
            send("Debugger.setSkipAllPauses", session, skip=True)
            send("Runtime.runIfWaitingForDebugger", session)
        elif message["method"] == "Target.detachedFromTarget":
            gone.add(message["params"]["sessionId"])
        elif message["method"] == "Debugger.scriptParsed":
            parsed[message["sessionId"]] = parsed.get(message["sessionId"], 0) + 1
            if message["sessionId"] not in again and sessions[message["sessionId"]]["type"] == "iframe":
                # The frame has moved to a process of its own since: ask there again, at its first script.
                again.add(message["sessionId"])
                send("Profiler.enable", message["sessionId"])
                send("Profiler.startPreciseCoverage", message["sessionId"], callCount=True, detailed=False)


def wait(which: int, limit: float = 120) -> dict:
    end = time.time() + limit
    while which not in answers and time.time() < end:
        turn()
        time.sleep(0.01)
    return answers.pop(which, {"error": "no answer"})


wait(send("Target.setAutoAttach", autoAttach=True, waitForDebuggerOnStart=True, flatten=True))
time.sleep(1)
turn()
page = next(s for s, i in sessions.items() if i["type"] == "page")
send("Page.enable", page)
send("Page.navigate", page, url=url)
end = time.time() + float(seconds)
counts: dict[tuple, dict] = {}  # session and script: functions
sources: dict[tuple, str] = {}


def take(session: str) -> None:
    """Adds what ran since the last time: each asking sets the counts back. A frame that is gone has been asked before."""
    for script in wait(send("Profiler.takePreciseCoverage", session), 20).get("result", {}).get("result", []):
        key = (session, script["scriptId"])
        found = counts.setdefault(key, {"url": script["url"][:150], "functions": {}})["functions"]
        if key not in sources:
            answer = wait(send("Debugger.getScriptSource", session, scriptId=script["scriptId"]), 20)
            sources[key] = answer.get("result", {}).get("scriptSource", "")
        for function in script["functions"]:
            top = function["ranges"][0]
            place = (function["functionName"], top["startOffset"], top["endOffset"])
            found[place] = found.get(place, 0) + top["count"]


asked = time.time()
while time.time() < end:
    turn()
    time.sleep(0.02)
    if time.time() - asked > 1:
        for session, info in list(sessions.items()):
            if info["type"] in ("page", "iframe", "worker") and session not in gone:
                take(session)
        asked = time.time()
result = []
for session, info in sessions.items():
    rows = []
    for (of, number), script in counts.items():
        if of == session:
            source = sources[of, number]
            rows += [
                (n, name, script["url"], b - a, source[a : a + 60])
                for (name, a, b), n in script["functions"].items()
                if n
            ]
    if rows:
        rows.sort(key=lambda r: -r[0])
        result.append({"type": info["type"], "calls": sum(r[0] for r in rows), "functions": rows})
        print(info["type"], "calls", sum(r[0] for r in rows), "functions", len(rows))
if os.environ.get("SOURCES"):  # whole functions with their calls, for questions about their form: private
    whole = []
    for (of, number), script in counts.items():
        source = sources[of, number]
        whole += [(n, source[a:b]) for (_, a, b), n in script["functions"].items() if n > 1000 and b - a < 20000]
    Path(os.environ["SOURCES"]).write_text(json.dumps(whole))
Path(out).write_text(json.dumps(result))
os.killpg(browser.pid, signal.SIGKILL)
proxy.terminate()
