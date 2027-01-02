#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The leak test of the proxy design (docs/design/proxy.md, XT1 to XT4; Linux).

Usage: python3 etc/ci/check_proxy_leaks.py [servoshell, default target/debug/servoshell]
       python3 etc/ci/check_proxy_leaks.py --window [preck-shell, default target/debug/preck-shell]
       python3 etc/ci/check_proxy_leaks.py --self-test

A fake proxy only shows what reaches it, and a leak is what does not. So the browser runs under `strace -f`, which sees
every process and library in it, and a run with a proxy fails when anything connects or sends to an internet address
that is not the proxy's, or asks a resolver. A page tries one thing after another (`ROWS`), each with a destination name
of its own that ends in `.invalid` (or `.onion`), so that only the fake proxy can answer for it.

So that the test can fail, a control run without a proxy must show a lookup of the name of every row that can make one.
The runs: the control; an HTTP proxy named by the environment and a SOCKS5 proxy named by the preferences, which must
also be asked for every such name; a proxy that is not there and one that goes away after the page (XT3); settings that
cannot be read (XT4); and an `.onion` address opened as the page, with and without a proxy.

With `--window` it runs the browser window instead, which needs a display: the cases of XT3 and XT4 that only the window
has (its settings file in the profile, and the words of its page for a load that failed), with a control that a window
without a proxy looks the page's name up.

On a system that asks its resolver over a local socket (systemd-resolved, for one) a trace shows no names, so no run
can prove anything. The control finds this out, and the test ends there with `NOT_POSSIBLE_HERE`, which is a failure.

It needs `strace` and a build with GStreamer on a system with its HLS plugin. `OUT` names a folder that keeps the traces
and the browser's output; without it a temporary one is used.
"""

import base64
import hashlib
import os
import re
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass


@dataclass(frozen=True)
class Row:
    """One thing that the page does, named after the destination that it does it to."""

    name: str
    # Whether the control run must show a lookup of the name. If not, `why` says why it makes none.
    looked_up: bool = True
    # Whether a proxy must be asked for the name.
    asked: bool = True
    why: str = ""


PRECONNECT_WHY = "the engine does nothing for it (M11 of the design)"
ONION_WHY = "an .onion name is never given to the system's resolver (XP8)"
# Both are a TODO in the engine. When it comes to fetch them, the test fails here and the row is to be turned on.
SVG_IMAGE_WHY = "the engine does not fetch the image of an SVG <image>"
OBJECT_WHY = "the engine does not fetch the data of an <object>"
ROWS = [
    Row("page.invalid", looked_up=False, why="the control maps the page's name to the local server (HOST_FILE)"),
    # Elements.
    Row("frame.invalid"),
    Row("script.invalid"),
    Row("module.invalid"),
    Row("style.invalid"),
    Row("import.invalid"),
    Row("background.invalid"),
    Row("font.invalid"),
    Row("image.invalid"),
    Row("svg-image.invalid", looked_up=False, asked=False, why=SVG_IMAGE_WHY),
    Row("object.invalid", looked_up=False, asked=False, why=OBJECT_WHY),
    Row("video.invalid"),
    Row("audio.invalid"),
    Row("poster.invalid"),
    Row("track.invalid"),
    Row("icon.invalid"),
    Row("preload.invalid"),
    Row("prefetch-link.invalid"),
    Row("form.invalid"),
    # APIs.
    Row("fetch.invalid"),
    Row("secure.invalid"),
    Row("xhr.invalid"),
    Row("preflight.invalid"),
    Row("redirect.invalid"),
    Row("beacon.invalid"),
    Row("events.invalid"),
    Row("dynamic-import.invalid"),
    Row("worker.invalid"),
    Row("worker-socket.invalid"),
    Row("shared-worker.invalid"),
    Row("report.invalid"),
    Row("revalidate.invalid"),
    Row("ws.invalid"),
    Row("wss.invalid"),
    # The second playlist of the HLS video: only an HTTP client inside GStreamer would fetch it (XP13).
    Row("hls-second.invalid", looked_up=False, asked=False, why="GStreamer fetches nothing by itself (XP13)"),
    Row("webrtc.invalid", looked_up=False, asked=False, why="WebRTC gathers nothing (M10 of the design, XP12)"),
    # The datagrams of calls (net::datagrams). Step 2 of docs/design/calls.md lets a page ask; until then this row
    # cannot fail, and components/net/tests/datagrams.rs tests the refusal with a proxy.
    Row("datagram.invalid", looked_up=False, asked=False, why="no page can ask for a datagram socket yet"),
    Row("preconnect.invalid", looked_up=False, asked=False, why=PRECONNECT_WHY),
    Row("dns-prefetch.invalid", looked_up=False, asked=False, why=PRECONNECT_WHY),
    Row("frame.onion", looked_up=False, why=ONION_WHY),
    Row("socket.onion", looked_up=False, why=ONION_WHY),
    Row("preconnect.onion", looked_up=False, asked=False, why=PRECONNECT_WHY),
    Row("dns-prefetch.onion", looked_up=False, asked=False, why=PRECONNECT_WHY),
]

# What the page logs when it has run for long enough.
DONE = "LEAK-TEST done"
# The page counts that time from its own start. What it started late can still be on its way then: a sent form is
# fetched by a new content process. So the control and the runs with a proxy go on until what they are judged by has
# been seen, for this many seconds at most.
ARRIVAL_LIMIT = 60

PAGE = """<!doctype html><meta charset=utf-8><title>Leak test</title>
<script>
setTimeout(() => console.log('LEAK-TEST done'), 8000);
function step(name, what) {
  try {
    const result = what();
    if (result && result.catch) result.catch(e => console.log('LEAK-TEST ' + name + ': ' + e));
  } catch (e) { console.log('LEAK-TEST ' + name + ': ' + e); }
}
</script>
<link rel=stylesheet href="http://style.invalid/a.css">
<link rel=icon href="http://icon.invalid/a.png">
<link rel=preload as=fetch href="http://preload.invalid/a">
<link rel=prefetch href="http://prefetch-link.invalid/a">
<link rel=preconnect href="http://preconnect.invalid/">
<link rel=dns-prefetch href="//dns-prefetch.invalid/">
<link rel=preconnect href="http://preconnect.onion/">
<link rel=dns-prefetch href="//dns-prefetch.onion/">
<style>
@import url("http://import.invalid/a.css");
@font-face { font-family: far; src: url("http://font.invalid/a.woff"); }
body { background-image: url("http://background.invalid/a.png"); }
p { font-family: far; }
</style>
<p>text in the far font</p>
<iframe src="http://frame.invalid/a"></iframe>
<iframe src="http://frame.onion/a"></iframe>
<iframe src="/report-frame"></iframe>
<script src="http://script.invalid/a.js" async></script>
<script type=module src="http://module.invalid/a.js"></script>
<img src="http://image.invalid/a.png">
<svg width=10 height=10><image href="http://svg-image.invalid/a.png" width=10 height=10 /></svg>
<object data="http://object.invalid/a.png" type="image/png"></object>
<video muted autoplay src="http://video.invalid/a.webm"></video>
<audio muted autoplay src="http://audio.invalid/a.ogg"></audio>
<video poster="http://poster.invalid/a.png"></video>
<video id=hls muted autoplay></video>
<iframe name=target></iframe>
<form id=form method=post action="http://form.invalid/a" target=target><input name=a value=b></form>
<script>
// A track is fetched only when its mode is on and it has a media element as its parent, and from another origin
// only when that element has `crossorigin`.
step('track', () => {
  const video = document.createElement('video');
  video.crossOrigin = 'anonymous';
  const track = document.createElement('track');
  track.src = 'http://track.invalid/a.vtt';
  video.append(track);
  document.body.append(video);
  track.track.mode = 'hidden';
});
step('form', () => document.getElementById('form').submit());
step('fetch', () => fetch('http://fetch.invalid/a', {mode: 'no-cors'}));
step('secure', () => fetch('https://secure.invalid/a', {mode: 'no-cors'}));
step('xhr', () => { const r = new XMLHttpRequest(); r.open('GET', 'http://xhr.invalid/a'); r.send(); });
step('preflight', () => fetch('http://preflight.invalid/a', {headers: {'X-Leak': '1'}}));
step('redirect', () => fetch('/redirect', {mode: 'no-cors'}));
step('beacon', () => navigator.sendBeacon('http://beacon.invalid/a', 'a'));
step('events', () => new EventSource('http://events.invalid/a'));
step('dynamic-import', () => import('http://dynamic-import.invalid/a.js'));
step('worker', () => new Worker('/worker.js'));
step('shared-worker', () => new SharedWorker('/shared-worker.js'));
// The second request is answered from the cache, and the engine asks again behind it.
step('revalidate', () => fetch('/revalidate').then(r => r.text())
  .then(() => new Promise(done => setTimeout(done, 2000)))
  .then(() => fetch('/revalidate')));
step('ws', () => new WebSocket('ws://ws.invalid/a'));
step('wss', () => new WebSocket('wss://wss.invalid/a'));
step('onion socket', () => new WebSocket('ws://socket.onion/a'));
step('hls', () => { document.getElementById('hls').src = '/first.m3u8'; });
step('webrtc', async () => {
  const peer = new RTCPeerConnection({iceServers: [{urls: 'stun:webrtc.invalid:3478'}]});
  peer.createDataChannel('a');
  await peer.setLocalDescription(await peer.createOffer());
});
</script>
"""

WORKER = """fetch('http://worker.invalid/a', {mode: 'no-cors'}).catch(() => {});
new WebSocket('ws://worker-socket.invalid/a');
"""
SHARED_WORKER = "fetch('http://shared-worker.invalid/a', {mode: 'no-cors'}).catch(() => {});\n"
PLAYLIST = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100000\nhttp://hls-second.invalid/second.m3u8\n"


class Server:
    """A server on this computer that is an HTTP proxy, a SOCKS5 proxy and, asked directly, a site.

    It answers for every destination itself and connects to none.
    """

    def __init__(self, close_after_page: bool = False) -> None:
        # Every destination that was asked for, and (name, path) of every request.
        self.asked: set[str] = set()
        self.requests: list[tuple[str, str]] = []
        self.close_after_page = close_after_page
        self.revalidations = 0
        self.socket = socket.socket()
        self.socket.bind(("127.0.0.1", 0))
        self.socket.listen(128)
        self.port = self.socket.getsockname()[1]
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self) -> None:
        while True:
            try:
                connection, _ = self.socket.accept()
            except OSError:
                return
            threading.Thread(target=self.serve, args=(connection,), daemon=True).start()

    def close(self) -> None:
        """After this a connection to the port is refused."""
        try:
            self.socket.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.socket.close()

    def serve(self, connection: socket.socket) -> None:
        with connection:
            try:
                connection.settimeout(20)
                first = connection.recv(65536)
                if first[:1] == b"\x05":
                    self.socks(connection)
                else:
                    self.http(connection, first)
            except OSError:
                # The browser gave the connection up.
                pass

    def socks(self, connection: socket.socket) -> None:
        connection.sendall(b"\x05\x00")
        request = connection.recv(65536)
        if request[3:4] != b"\x03":
            # Not a name (XP5). Note it so that the run can say so.
            self.asked.add("(a SOCKS5 request without a name)")
            return
        host = request[5 : 5 + request[4]].decode()
        self.asked.add(host)
        connection.sendall(b"\x05\x00\x00\x01\x00\x00\x00\x00\x00\x00")
        self.http(connection, connection.recv(65536), host)

    def http(self, connection: socket.socket, data: bytes, tunnel: str = "") -> None:
        if data[:1] == b"\x16":
            # TLS inside a tunnel. The name was noted, and there is nothing to answer with.
            return
        while b"\r\n\r\n" not in data:
            more = connection.recv(65536)
            if not more:
                return
            data += more
        head = data.split(b"\r\n\r\n")[0].decode(errors="replace")
        method, target = head.split("\r\n")[0].split(" ")[:2]
        if method == "CONNECT":
            host = target.rsplit(":", 1)[0]
            self.asked.add(host)
            connection.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
            self.http(connection, connection.recv(65536), host)
            return
        headers = {}
        for line in head.split("\r\n")[1:]:
            key, _, value = line.partition(":")
            headers[key.lower()] = value.strip()
        if target.startswith("http://"):
            host, _, path = target[len("http://") :].partition("/")
            host, path = host.rsplit(":", 1)[0], "/" + path
            self.asked.add(host)
        else:
            host, path = tunnel or headers.get("host", "").rsplit(":", 1)[0], target
        self.requests.append((host, path))
        self.answer(connection, method, host, path, headers)

    def answer(self, connection: socket.socket, method: str, host: str, path: str, headers: dict[str, str]) -> None:
        if headers.get("upgrade", "").lower() == "websocket":
            key = headers.get("sec-websocket-key", "") + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
            accept = base64.b64encode(hashlib.sha1(key.encode()).digest()).decode()
            connection.sendall(
                f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                f"Sec-WebSocket-Accept: {accept}\r\n\r\n".encode()
            )
            time.sleep(1)
            return
        status, more, body = "200 OK", "", "x"
        kind = "text/plain"
        if method == "OPTIONS":
            status, body = "204 No Content", ""
        elif path == "/page":
            kind, body = "text/html", PAGE
            if self.close_after_page:
                self.close()
        elif path == "/redirect":
            status, more = "302 Found", "Location: http://redirect.invalid/a\r\n"
        elif path == "/revalidate":
            self.revalidations += 1
            if self.revalidations == 1:
                more = "Cache-Control: max-age=0, stale-while-revalidate=60\r\n"
            else:
                status, more = "302 Found", "Location: http://revalidate.invalid/a\r\n"
        elif path == "/report-frame":
            kind = "text/html"
            more = "Content-Security-Policy: img-src 'none'; report-uri http://report.invalid/a\r\n"
            body = "<img src=/blocked.png>"
        elif path == "/worker.js":
            kind, body = "text/javascript", WORKER
        elif path == "/shared-worker.js":
            kind, body = "text/javascript", SHARED_WORKER
        elif path == "/first.m3u8":
            kind, body = "application/vnd.apple.mpegurl", PLAYLIST
        elif path.endswith(".js"):
            kind, body = "text/javascript", ""
        elif path.endswith(".css"):
            kind, body = "text/css", ""
        content = body.encode()
        connection.sendall(
            f"HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {len(content)}\r\n"
            "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: x-leak\r\n"
            f"{more}Connection: close\r\n\r\n".encode()
            + content
        )


@dataclass
class Trace:
    """What a trace says about the network."""

    # Every internet address that something connected or sent to, as (address, port).
    addresses: set[tuple[str, int]]
    # Every name in a DNS query.
    names: set[str]
    # Local sockets of resolvers that something connected to.
    resolvers: set[str]


STRING = re.compile(r'"((?:\\x[0-9a-f]{2})*)"')
INTERNET = re.compile(
    r"sa_family=AF_INET6?, sin6?_port=htons\((\d+)\).*?"
    r'(?:inet_addr\(|inet_pton\(AF_INET6, )"((?:\\x[0-9a-f]{2})*)"'
)
LOCAL = re.compile(r'sa_family=AF_UNIX, sun_path=@?"((?:\\x[0-9a-f]{2})*)"')
RESOLVER_SOCKETS = ("/nscd/", "/systemd/resolve/", "/avahi-daemon/")


def unhex(text: str) -> bytes:
    return bytes.fromhex(text.replace("\\x", ""))


def query_name(packet: bytes) -> str:
    """The name that a DNS query asks for, or nothing when the bytes are not a query with one question."""
    # Flags without the response bit and with the opcode of an ordinary query, one question, no answer.
    if len(packet) < 17 or packet[2] & 0xF8 or packet[4:8] != b"\x00\x01\x00\x00":
        return ""
    labels, at = [], 12
    while at < len(packet) and packet[at]:
        length = packet[at]
        if length > 63:
            return ""
        labels.append(packet[at + 1 : at + 1 + length].decode("ascii", "replace"))
        at += 1 + length
    return ".".join(labels).lower() if at < len(packet) else ""


def read_trace(lines: list[str]) -> Trace:
    """Read the output of `strace -f -xx` for `connect`, `sendto`, `sendmsg` and `sendmmsg`."""
    calls: list[str] = []
    unfinished: dict[str, str] = {}
    for line in lines:
        process, _, call = line.rstrip("\n").partition(" ")
        call = call.lstrip()
        if call.endswith("<unfinished ...>"):
            unfinished[process] = call[: -len("<unfinished ...>")]
        elif call.startswith("<..."):
            calls.append(unfinished.pop(process, "") + call.partition("resumed>")[2])
        else:
            calls.append(call)
    calls += unfinished.values()

    trace = Trace(set(), set(), set())
    for call in calls:
        if not call.startswith(("connect(", "sendto(", "sendmsg(", "sendmmsg(")):
            continue
        for port, address in INTERNET.findall(call):
            trace.addresses.add((unhex(address).decode(), int(port)))
        # A socket of a resolver that is not there was not asked anything.
        if call.startswith("connect(") and re.search(r"= (0$|-1 EINPROGRESS)", call):
            for path in LOCAL.findall(call):
                name = unhex(path).decode(errors="replace")
                if any(part in name for part in RESOLVER_SOCKETS):
                    trace.resolvers.add(name)
        if not call.startswith("connect("):
            for text in STRING.findall(call):
                name = query_name(unhex(text))
                if name:
                    trace.names.add(name)
    return trace


def asked_name(names: set[str], row: str) -> bool:
    """Whether the name was looked up, also with a search domain of the system behind it."""
    return any(name == row or name.startswith(row + ".") for name in names)


def leaks(trace: Trace, allowed: set[tuple[str, int]]) -> list[str]:
    """What the trace holds that a run with a proxy, or with none to use, must not."""
    found = [f"connected or sent to {address}:{port}" for address, port in sorted(trace.addresses - allowed)]
    found += [f"a resolver was asked for {name}" for name in sorted(trace.names)]
    found += [f"a resolver was connected to at {path}" for path in sorted(trace.resolvers)]
    return found


def control_failures(trace: Trace, rows: list[Row]) -> list[str]:
    """XT2: each row that can make a lookup made one, and each row that cannot did not."""
    failures = []
    for row in rows:
        looked_up = asked_name(trace.names, row.name)
        if row.looked_up and not looked_up:
            failures.append(f"no lookup of {row.name}, so the other runs would pass without having tried it")
        if not row.looked_up and looked_up:
            failures.append(f"{row.name} was looked up, although {row.why}")
    failures += [f"{name} was looked up, although {ONION_WHY}" for name in sorted(trace.names) if ".onion" in name]
    return failures


# The exit status of a test that could not be made on this system. It is not 0: nothing was shown.
NOT_POSSIBLE_HERE = 2


def not_possible_here(trace: Trace, names: list[str]) -> bool:
    """Whether the control could not see its own lookups: a resolver was asked over a local socket, and none of `names`
    was in a DNS query."""
    return bool(trace.resolvers) and not any(asked_name(trace.names, name) for name in names)


def report_not_possible(trace: Trace) -> int:
    print(f"not possible here: this system resolves names over a local socket ({', '.join(sorted(trace.resolvers))}),")
    print("    so a trace shows no lookup and no run could fail. Nothing was tested.", flush=True)
    return NOT_POSSIBLE_HERE


def proxy_failures(asked: set[str], rows: list[Row]) -> list[str]:
    """Each row reached the proxy, and each row that makes no request did not."""
    failures = [f"the proxy was not asked for {row.name}" for row in rows if row.asked and row.name not in asked]
    failures += [
        f"the proxy was asked for {row.name}, although {row.why}" for row in rows if not row.asked and row.name in asked
    ]
    names = {row.name for row in rows}
    failures += [f"the proxy was asked for {name}, which is no row" for name in sorted(asked - names)]
    return failures


def all_looked_up(trace_path: str) -> bool:
    """Whether the trace, as far as it is written, holds every lookup that the control expects."""
    with open(trace_path, errors="replace") as written:
        names = read_trace(written.readlines()).names
    return all(asked_name(names, row.name) for row in ROWS if row.looked_up)


def all_asked(asked: set[str]) -> bool:
    """Whether the proxy has been asked for every name that it must be asked for."""
    return all(row.name in asked for row in ROWS if row.asked)


def run(
    binary: str,
    folder: str,
    case: str,
    url: str,
    env: dict[str, str],
    prefs: list[str],
    until_done: bool,
    arrived: Callable[[], bool] = lambda: True,
) -> tuple[Trace, str, list[str]]:
    """Run the browser on `url` until the page is done and `arrived` says that what the run is judged by is there, or
    for a fixed time. Returns the trace, the output and what went wrong with the run itself."""
    trace_path = os.path.join(folder, f"{case}.strace")
    output_path = os.path.join(folder, f"{case}.out")
    environment = {
        key: value for key, value in os.environ.items() if not key.lower().endswith("_proxy") and key != "HOST_FILE"
    }
    environment.update(env)
    command = ["strace", "-f", "-qq", "-xx", "-s", "512", "-e", "trace=connect,sendto,sendmsg,sendmmsg"]
    command += ["-o", trace_path, binary, "--headless", "--multiprocess", "--window-size", "400x300"]
    for pref in ["dom_webrtc_enabled=true", *prefs]:
        command += ["--pref", pref]
    command.append(url)

    ended_early = False
    with open(output_path, "w") as output:
        browser = subprocess.Popen(
            command, env=environment, stdout=output, stderr=subprocess.STDOUT, start_new_session=True
        )
        deadline = time.monotonic() + (90 if until_done else 12)
        while time.monotonic() < deadline:
            if browser.poll() is not None:
                ended_early = True
                break
            with open(output_path, errors="replace") as written:
                if until_done and DONE in written.read():
                    # What the last steps started gets the time to show.
                    time.sleep(3)
                    # What never comes fails the run when it is judged.
                    limit = time.monotonic() + ARRIVAL_LIMIT
                    while not arrived() and browser.poll() is None and time.monotonic() < limit:
                        time.sleep(0.5)
                    break
            time.sleep(0.5)
        # `strace` ignores this and ends, with its file complete, when the browser's processes have.
        for stop in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.killpg(browser.pid, stop)
                browser.wait(15)
            except ProcessLookupError:
                break
            except subprocess.TimeoutExpired:
                continue
        browser.wait()

    with open(output_path, errors="replace") as written:
        text = written.read()
    with open(trace_path, errors="replace") as written:
        trace = read_trace(written.readlines())
    problems = []
    if ended_early:
        problems.append(f"the browser ended by itself with status {browser.returncode}")
    if until_done and DONE not in text:
        problems.append("the page did not get to the end")
    return trace, text, problems


def report(case: str, failures: list[str], output: str) -> bool:
    print(f"{case}: {'FAILED' if failures else 'ok'}", flush=True)
    for failure in failures:
        print(f"    {failure}")
    if failures:
        print(f"    The end of the browser's output:\n{output[-3000:]}", flush=True)
    return bool(failures)


def check(binary: str, folder: str) -> int:
    failed = False
    page = "http://page.invalid/page"

    # XT2, the control: no proxy.
    site = Server()
    hosts = os.path.join(folder, "hosts")
    with open(hosts, "w") as file:
        file.write("127.0.0.1 page.invalid\n")
    trace, output, problems = run(
        binary,
        folder,
        "control",
        f"http://page.invalid:{site.port}/page",
        {"HOST_FILE": hosts},
        [],
        True,
        lambda: all_looked_up(os.path.join(folder, "control.strace")),
    )
    if not_possible_here(trace, [row.name for row in ROWS if row.looked_up]):
        return report_not_possible(trace)
    problems += control_failures(trace, ROWS)
    if not any(path == "/first.m3u8" for _, path in site.requests):
        problems.append("the video did not fetch the HLS playlist, so its second one was not tried")
    failed |= report("control without a proxy", problems, output)

    def environment_proxy(port: int) -> tuple[dict[str, str], list[str]]:
        address = f"http://127.0.0.1:{port}"
        return {"http_proxy": address, "https_proxy": address}, []

    def preference_proxy(port: int) -> tuple[dict[str, str], list[str]]:
        return {}, ["network_proxy_mode=manual", f"network_proxy_url=socks5://127.0.0.1:{port}"]

    kinds = [("HTTP proxy", "http", environment_proxy), ("SOCKS5 proxy", "socks5", preference_proxy)]
    for title, short, settings in kinds:
        # XT1.
        proxy = Server()
        trace, output, problems = run(
            binary, folder, short, page, *settings(proxy.port), True, lambda: all_asked(proxy.asked)
        )
        problems += leaks(trace, {("127.0.0.1", proxy.port)}) + proxy_failures(proxy.asked, ROWS)
        if not any(path == "/first.m3u8" for _, path in proxy.requests):
            problems.append("the video did not fetch the HLS playlist, so its second one was not tried")
        failed |= report(title, problems, output)

        # XT3: the proxy serves the page and is gone after it.
        proxy = Server(close_after_page=True)
        trace, output, problems = run(binary, folder, f"{short}-gone", page, *settings(proxy.port), True)
        problems += leaks(trace, {("127.0.0.1", proxy.port)})
        if proxy.requests != [("page.invalid", "/page")]:
            problems.append(f"the proxy was to serve the page and nothing else, and served {proxy.requests}")
        failed |= report(f"{title} that goes away after the page", problems, output)

        # XT3: nothing listens. The port stays taken, so that nothing else gets it.
        with socket.socket() as dead:
            dead.bind(("127.0.0.1", 0))
            port = dead.getsockname()[1]
            trace, output, problems = run(binary, folder, f"{short}-down", page, *settings(port), False)
        problems += leaks(trace, {("127.0.0.1", port)})
        if ("127.0.0.1", port) not in trace.addresses:
            problems.append("nothing tried the proxy, so nothing was tested")
        failed |= report(f"{title} that is not there", problems, output)

    # XT4: settings that cannot be read. The page is a file, so that it loads and tries every row.
    local = os.path.join(folder, "page.html")
    with open(local, "w") as file:
        file.write(PAGE)
    proxy = Server()
    unreadable = [
        ("socks", "manual", f"socks://127.0.0.1:{proxy.port}"),
        ("https", "manual", f"https://127.0.0.1:{proxy.port}"),
        ("no-host", "manual", f"http://:{proxy.port}"),
        ("unknown-mode", "automatic", f"http://127.0.0.1:{proxy.port}"),
    ]
    for short, mode, address in unreadable:
        prefs = [f"network_proxy_mode={mode}", f"network_proxy_url={address}"]
        trace, output, problems = run(binary, folder, f"unreadable-{short}", "file://" + local, {}, prefs, True)
        problems += leaks(trace, set())
        failed |= report(f"settings that cannot be read ({mode}, {address})", problems, output)

    # An .onion address as the page itself.
    onion = "http://top.onion/page"
    trace, output, problems = run(binary, folder, "onion-direct", onion, {}, [], False)
    problems += leaks(trace, set())
    failed |= report("an .onion page without a proxy", problems, output)
    for title, short, settings in kinds:
        proxy = Server()
        trace, output, problems = run(binary, folder, f"onion-{short}", onion, *settings(proxy.port), False)
        problems += leaks(trace, {("127.0.0.1", proxy.port)})
        if "top.onion" not in proxy.asked:
            problems.append("the proxy was not asked for top.onion")
        failed |= report(f"an .onion page with the {title}", problems, output)

    return 1 if failed else 0


# The words of the window for a load that the proxy made fail (`preck/shell/src/strings/settings.rs`), as it prints
# them on standard error when it shows the page.
UNREADABLE_WORDS = "preck-shell: Your settings cannot be read, so the browser does not know whether you use a proxy."
DOWN_WORDS = "preck-shell: The proxy did not answer."


def run_window(
    binary: str, folder: str, case: str, settings: str, env: dict[str, str], words: str
) -> tuple[Trace, str, list[str]]:
    """Run the window with a profile whose settings file holds `settings`, until it prints `words` or for a fixed
    time. An empty `words` waits for the fixed time."""
    profile = os.path.join(folder, case)
    os.makedirs(profile, exist_ok=True)
    with open(os.path.join(profile, "settings.json"), "w") as file:
        file.write(settings)
    trace_path = os.path.join(folder, f"{case}.strace")
    output_path = os.path.join(folder, f"{case}.out")
    environment = {
        key: value for key, value in os.environ.items() if not key.lower().endswith("_proxy") and key != "HOST_FILE"
    }
    environment.update(env)
    command = ["strace", "-f", "-qq", "-xx", "-s", "512", "-e", "trace=connect,sendto,sendmsg,sendmmsg"]
    command += ["-o", trace_path, binary, "--profile", profile, "http://page.invalid/page"]

    ended_early = False
    with open(output_path, "w") as output:
        browser = subprocess.Popen(
            command, env=environment, stdout=output, stderr=subprocess.STDOUT, start_new_session=True
        )
        deadline = time.monotonic() + (90 if words else 20)
        while time.monotonic() < deadline:
            if browser.poll() is not None:
                ended_early = True
                break
            with open(output_path, errors="replace") as written:
                if words and words in written.read():
                    time.sleep(3)
                    break
            time.sleep(0.5)
        for stop in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.killpg(browser.pid, stop)
                browser.wait(15)
            except ProcessLookupError:
                break
            except subprocess.TimeoutExpired:
                continue
        browser.wait()

    with open(output_path, errors="replace") as written:
        text = written.read()
    with open(trace_path, errors="replace") as written:
        trace = read_trace(written.readlines())
    problems = []
    if ended_early:
        problems.append(f"the window ended by itself with status {browser.returncode}")
    if words and words not in text:
        problems.append(f"the window did not show: {words}")
    return trace, text, problems


def settings_file(values: str) -> str:
    return '{"form": 1, "mode": "user-friendly", "values": {' + values + "}}"


def check_window(binary: str, folder: str) -> int:
    failed = False

    # The control: a window without a proxy asks for the page's name, so the runs below can fail.
    trace, output, problems = run_window(
        binary, folder, "window-control", settings_file('"network.proxy": "none"'), {}, ""
    )
    if not_possible_here(trace, ["page.invalid"]):
        return report_not_possible(trace)
    if not asked_name(trace.names, "page.invalid"):
        problems.append("the window without a proxy did not look the page's name up")
    failed |= report("window, control without a proxy", problems, output)

    # XT4: a settings file that cannot be read, also where the environment names a proxy.
    proxy = Server()
    address = f"http://127.0.0.1:{proxy.port}"
    unreadable = [
        ("not-json", "this is not JSON", {}),
        ("unknown-value", settings_file('"network.proxy": "automatic"'), {}),
        ("environment", "this is not JSON", {"http_proxy": address, "https_proxy": address}),
    ]
    for short, settings, env in unreadable:
        trace, output, problems = run_window(binary, folder, f"window-{short}", settings, env, UNREADABLE_WORDS)
        problems += leaks(trace, set())
        failed |= report(f"window, settings that cannot be read ({short})", problems, output)

    # XT3: a proxy that is set in the settings and is not there.
    with socket.socket() as dead:
        dead.bind(("127.0.0.1", 0))
        port = dead.getsockname()[1]
        for kind in ["http", "socks5"]:
            values = f'"network.proxy": "manual", "network.proxy_server": "{kind}://127.0.0.1:{port}"'
            trace, output, problems = run_window(
                binary, folder, f"window-{kind}-down", settings_file(values), {}, DOWN_WORDS
            )
            problems += leaks(trace, {("127.0.0.1", port)})
            if ("127.0.0.1", port) not in trace.addresses:
                problems.append("nothing tried the proxy, so nothing was tested")
            failed |= report(f"window, {kind} proxy that is not there", problems, output)

    return 1 if failed else 0


def self_test() -> int:
    """The reading of a trace and the judging of it, on made-up input."""

    def hexed(data: bytes) -> str:
        return "".join(f"\\x{byte:02x}" for byte in data)

    def query(name: str) -> str:
        labels = b"".join(bytes([len(label)]) + label.encode() for label in name.split("."))
        return hexed(b"\xab\xcd\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00" + labels + b"\x00\x00\x01\x00\x01")

    def internet(address: str, port: int) -> str:
        return f'{{sa_family=AF_INET, sin_port=htons({port}), sin_addr=inet_addr("{hexed(address.encode())}")}}'

    def local(path: str) -> str:
        return f'{{sa_family=AF_UNIX, sun_path="{hexed(path.encode())}"}}'

    far = hexed(b"2001:db8::1")
    trace = read_trace(
        [
            f"10    connect(5, {internet('127.0.0.1', 4000)}, 16) = 0\n",
            f"11    connect(6, {internet('192.0.2.7', 80)}, 16 <unfinished ...>\n",
            "10    <... connect resumed>) = 0\n",
            "11    <... connect resumed>) = -1 ENETUNREACH (Network is unreachable)\n",
            f"12    connect(7, {{sa_family=AF_INET6, sin6_port=htons(443), sin6_flowinfo=htonl(0), "
            f'inet_pton(AF_INET6, "{far}", &sin6_addr), sin6_scope_id=0}}, 28) = 0\n',
            f'13    sendmmsg(8, [{{msg_hdr={{msg_name=NULL, msg_iov=[{{iov_base="{query("one.invalid")}", '
            f'iov_len=30}}]}}}}, {{msg_hdr={{msg_iov=[{{iov_base="{query("two.invalid.search")}"}}]}}}}], 2, 0) = 2\n',
            f'14    sendto(9, "{query("frame.onion")}", 29, 0, {internet("192.0.2.53", 53)}, 16) = 29\n',
            f"15    connect(3, {local('/var/run/nscd/socket')}, 110) = -1 ENOENT (No such file or directory)\n",
            f"16    connect(3, {local('/run/systemd/resolve/io.systemd.Resolve')}, 42) = 0\n",
            f'17    sendto(4, "{hexed(b"GET http://three.invalid/ HTTP/1.1")}", 34, 0, NULL, 0) = 34\n',
        ]
    )
    expected = Trace(
        {("127.0.0.1", 4000), ("192.0.2.7", 80), ("2001:db8::1", 443), ("192.0.2.53", 53)},
        {"one.invalid", "two.invalid.search", "frame.onion"},
        {"/run/systemd/resolve/io.systemd.Resolve"},
    )
    rows = [Row("one.invalid"), Row("two.invalid"), Row("four.invalid"), Row("frame.onion", looked_up=False)]
    nothing = Trace(set(), set(), set())
    checks = [
        ("the trace is read", trace == expected),
        ("an address that is not the proxy's is a leak", len(leaks(trace, {("127.0.0.1", 4000)})) == 7),
        ("a silent run has no leak", leaks(nothing, set()) == []),
        ("a silent row and an .onion lookup fail the control", len(control_failures(trace, rows)) == 3),
        ("a control with no lookup fails", len(control_failures(nothing, rows)) == 3),
        (
            "lookups over a local socket only make the test impossible here",
            not_possible_here(Trace(set(), set(), trace.resolvers), ["one.invalid"]),
        ),
        ("a lookup that was seen does not", not not_possible_here(trace, ["one.invalid"])),
        ("a control that asked no resolver at all does not", not not_possible_here(nothing, ["one.invalid"])),
        (
            "a row that does not reach the proxy, and one that should not, fail",
            len(proxy_failures({"one.invalid", "no.invalid"}, [Row("one.invalid", asked=False), Row("two.invalid")]))
            == 3,
        ),
    ]
    failures = [name for name, passed in checks if not passed]
    for name in failures:
        print(f"self-test failed: {name}: {trace}", file=sys.stderr)
    return 1 if failures else 0


def main() -> int:
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    if sys.argv[1:2] == ["--window"]:
        binary = os.path.abspath(sys.argv[2] if len(sys.argv) > 2 else "target/debug/preck-shell")
        with tempfile.TemporaryDirectory() as temporary:
            folder = os.path.abspath(os.environ.get("OUT", temporary))
            os.makedirs(folder, exist_ok=True)
            return check_window(binary, folder)
    binary = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "target/debug/servoshell")
    if all(subprocess.run(["gst-inspect-1.0", "--exists", name]).returncode for name in ("hlsdemux2", "hlsdemux")):
        print("This system's GStreamer has no HLS plugin, so the HLS row could not fail.", file=sys.stderr)
        return 1
    if "OUT" in os.environ:
        folder = os.path.abspath(os.environ["OUT"])
        os.makedirs(folder, exist_ok=True)
        return check(binary, folder)
    with tempfile.TemporaryDirectory() as folder:
        return check(binary, folder)


if __name__ == "__main__":
    sys.exit(main())
