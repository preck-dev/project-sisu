#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""A proxy that writes down every answer of one visit, or gives the written ones without a network.

Usage: replay_proxy.py record|replay DIR PORT

The browser must accept any certificate. The recording holds other people's scripts: keep it private.
An answer is found by its address; if that is new, by the address with long tokens left out, in the
order of the recording. What was never recorded is answered with 404 and written to DIR/missing.txt.

Some pages give a frame a random name in its address and look for it in the answer. REPLAY_NAME is a regular
expression with one group that finds such a name in an address, like `/frame/([^/]+)/`: the answer then gets
the name of this visit in place of the recorded one.
"""

import collections
import gzip
import http.client
import json
import os
import re
import socketserver
import ssl
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler
from pathlib import Path

MODE, DIR, PORT = sys.argv[1], Path(sys.argv[2]), int(sys.argv[3])
DIR.mkdir(parents=True, exist_ok=True)
LOCK = threading.Lock()
NAME = re.compile(os.environ.get("REPLAY_NAME") or r"(?!)()")
HOP = {"connection", "keep-alive", "proxy-connection", "transfer-encoding", "content-length", "upgrade", "alt-svc"}
KEY = DIR.parent / "key.pem"
if not KEY.exists():
    subprocess.run(
        ["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "30", "-subj", "/CN=replay",
         "-keyout", str(KEY), "-out", str(DIR.parent / "cert.pem")],
        check=True, capture_output=True,
    )  # fmt: skip
TLS = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
TLS.load_cert_chain(DIR.parent / "cert.pem", KEY)
UP = ssl.create_default_context()


def plain(url: str) -> str:
    """The address without its query and with a star for each long token."""
    short = url.split("?")[0]
    if found := NAME.search(short):
        short = short[: found.start(1)] + "*" + short[found.end(1) :]
    return re.sub(r"[A-Za-z0-9_.:=%~-]{17,}", "*", short)


by_url: dict = collections.defaultdict(list)
by_plain: dict = collections.defaultdict(list)
used: collections.Counter = collections.Counter()
count = 0
if MODE == "replay":
    for note in sorted(DIR.glob("*.json")):
        entry = json.loads(note.read_text())
        entry["n"] = note.stem
        by_url[entry["method"], entry["url"]].append(entry)
        by_plain[entry["method"], plain(entry["url"])].append(entry)
    (DIR / "missing.txt").write_text("")
    (DIR / "served.txt").write_text("")


def pick(method: str, url: str) -> dict | None:
    with LOCK:
        for found in (by_url.get((method, url)), by_plain.get((method, plain(url)))):
            if found:
                entry = min(found, key=lambda e: (used[e["n"]], e["n"]))
                used[entry["n"]] += 1
                with open(DIR / "served.txt", "a", encoding="utf-8") as log:
                    log.write(f"{time.time():.3f} {entry['n']} {method} {url[:200]}\n")
                return entry
        with open(DIR / "missing.txt", "a", encoding="utf-8") as log:
            log.write(f"{time.time():.3f} {method} {url[:300]}\n")
        return None


def mend(entry: dict, url: str, data: bytes) -> bytes:
    """The answer with the random name that the browser gave the frame this time in place of the recorded one."""
    old, new = (NAME.search(u) for u in (entry["url"], url))
    if not old or not new or old[1] == new[1]:
        return data
    packed = data[:2] == b"\x1f\x8b"
    text = gzip.decompress(data) if packed else data
    text = text.replace(old[1].encode(), new[1].encode())
    return gzip.compress(text, 1) if packed else text


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    host = ""

    def log_message(self, *_: object) -> None:
        pass

    def do_CONNECT(self) -> None:
        self.send_response(200)
        self.end_headers()
        try:
            self.connection = TLS.wrap_socket(self.connection, server_side=True)
        except (ssl.SSLError, OSError):
            self.close_connection = True
            return
        self.host = self.path.removesuffix(":443")
        self.rfile = self.connection.makefile("rb", -1)
        self.wfile = socketserver._SocketWriter(self.connection)
        self.close_connection = False

    def answer(self) -> None:
        url = f"https://{self.host}{self.path}" if self.host else self.path
        size = int(self.headers.get("content-length") or 0)
        body = self.rfile.read(size) if size else b""
        if self.headers.get("transfer-encoding", "").lower() == "chunked":
            while piece := int(self.rfile.readline().split(b";")[0], 16):
                body += self.rfile.read(piece)
                self.rfile.readline()
            self.rfile.readline()
        if MODE == "replay":
            entry = pick(self.command, url)
            if entry is None:
                status, headers, data = 404, [], b""
            else:
                status, headers, data = entry["status"], entry["headers"], (DIR / f"{entry['n']}.body").read_bytes()
                data = mend(entry, url, data)
        else:
            status, headers, data = self.fetch(url, body)
        self.send_response_only(status)
        for name, value in headers:
            self.send_header(name, value)
        if status not in (204, 304):
            self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if self.command != "HEAD" and status not in (204, 304):
            self.wfile.write(data)

    def fetch(self, url: str, body: bytes) -> tuple:
        global count
        secure = url.startswith("https://")
        host, _, rest = url.split("://", 1)[1].partition("/")
        began = time.time()
        try:
            link = (
                http.client.HTTPSConnection(host, timeout=60, context=UP)
                if secure
                else http.client.HTTPConnection(host, timeout=60)
            )
            link.putrequest(self.command, "/" + rest, skip_host=True, skip_accept_encoding=True)
            for name, value in self.headers.items():
                if name.lower() == "accept-encoding":
                    value = "gzip"  # so that `mend` can read it
                if name.lower() not in HOP:
                    link.putheader(name, value)
            if body or self.command == "POST":
                link.putheader("Content-Length", str(len(body)))
            link.endheaders(body or None)
            answer = link.getresponse()
            data = answer.read()
            status = answer.status
            headers = [(n, v) for n, v in answer.getheaders() if n.lower() not in HOP]
            link.close()
        except Exception as error:  # noqa: BLE001 - written down as a failed answer
            status, headers, data = 502, [], str(error).encode()
        with LOCK:
            count += 1
            stem = f"{count:05}"
        (DIR / f"{stem}.body").write_bytes(data)
        (DIR / f"{stem}.sent").write_bytes(body)
        note = {
            "method": self.command,
            "url": url,
            "status": status,
            "headers": headers,
            "at": began,
            "took": time.time() - began,
        }
        (DIR / f"{stem}.json").write_text(json.dumps(note))
        return status, headers, data

    do_GET = do_POST = do_PUT = do_HEAD = do_OPTIONS = do_DELETE = do_PATCH = answer


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def handle_error(self, request, client_address) -> None:  # noqa: ANN001
        pass


with Server(("127.0.0.1", PORT), Handler) as server:
    server.serve_forever()
