#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""With a proxy set, nothing of the browser window goes past it, on Windows (docs/releasing.md, step 17).

Usage: python etc/ci/check_proxy_windows.py target\\debug\\preck-shell.exe RESULTS_FOLDER
       python etc/ci/check_proxy_windows.py --self-test

It needs an administrator on a Windows that nothing else uses: it clears the Security log and the log of the DNS
client, turns the audit of the firewall's connections on and captures the computer's packets. Each run is recorded
three ways: the firewall's log (event 5156, and 5157 for a blocked one) names the program of every connection, the
log of the DNS client (event 3006) names the program that asked for a name, and `pktmon` holds the packets that
left the computer, whoever sent them. A fourth record, Windows' trace of calls between processes, says which programs
had Windows search for a proxy (the name `wpad`): a service makes that lookup, so the other three name only the service.

The page and its rows are those of `check_proxy_leaks.py`, and after them a download. A second page is an HTTPS page
for the certificate checks, with a certificate of an authority made for this run (`openssl`), which is in the
computer's store of roots while the script runs. Only that certificate names the hosts of its revocation, so no service
of Windows has a reason to look one up: a lookup of them comes from the browser's check. A third run only starts the
browser and closes it, and a fourth starts it at a `file:` address of another computer (rule XP16), for which Windows
itself would look the computer up and connect. Each is run without a proxy (the control, which must show the lookups and
direct connections, or nothing here proves anything; that of the HTTPS page must also fail when it is judged as a run
with a proxy), with an HTTP proxy and with a SOCKS5 proxy, both set in the settings of the profile. A run with no
browser shows what the computer does by itself. `report.txt` in RESULTS_FOLDER holds every run; the captures are not
kept. A lookup that a service of Windows made is named with the service; which program had it make the lookup, these
records cannot show, and the report says so. A packet can hold a logged name in another form: with a DNS suffix of the
computer behind it, or as a NetBIOS name. It counts as logged then, but never for a name of the browser, of the pages,
of a test or `wpad`.
"""

import atexit
import csv
import hashlib
import io
import ipaddress
import os
import re
import shutil
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
import time
import xml.etree.ElementTree as ElementTree
from dataclasses import dataclass, field

import check_proxy_leaks as linux  # pyrefly: ignore[missing-import]

# The HTTPS page, and the hosts that only its certificate names, to ask whether it is revoked.
CERT_HOST = "certificate.invalid"
OCSP_HOST = f"ocsp.{CERT_HOST}"
CRL_HOST = f"crl.{CERT_HOST}"
CERT_HOSTS = (CERT_HOST, OCSP_HOST, CRL_HOST)
# What the page asks of another server. Without a proxy its name is mapped to an address that nothing answers on
# (RFC 5737), so that a connection of the program leaves the computer.
ELSEWHERE_HOST = "elsewhere.invalid"
ELSEWHERE_ADDRESS = "192.0.2.1"
CERT_PAGE = f"<!doctype html><title>Certificate</title><script>fetch('https://{ELSEWHERE_HOST}/')</script>"
# Programs that look names up for other programs, beside those that hold services.
ACTS_FOR_OTHERS = ("svchost.exe", "system", "lsass.exe")
# A file of a computer that does not exist, and the ports of Windows' file sharing.
FILE_HOST = "share.invalid"
FILE_ADDRESS = f"file://{FILE_HOST}/a.txt"
SHARING_PORTS = (139, 445)
DOWNLOAD_HOST = "download.invalid"
DOWNLOAD_BODY = b"the downloaded file\n" * 1000
# After the rows of the Linux test: say that the page got that far, and then ask for a file.
MORE_OF_THE_PAGE = f"""<script>
setTimeout(() => fetch('/done'), 10000);
setTimeout(() => {{ location.href = 'http://{DOWNLOAD_HOST}/file.bin'; }}, 14000);
</script>
"""
# The rows that nothing is required of, neither way. The job builds with the dummy media player, which reports an error
# at once, so their fetch can be given up before it reaches the proxy (neither did in the recorded runs). A lookup or a
# direct connection by the program for them is a leak like any other.
DUMMY_PLAYER_WHY = "the dummy media player gives up before the fetch is sure to be made"
NOT_TRIED = {"video.invalid": DUMMY_PLAYER_WHY, "audio.invalid": DUMMY_PLAYER_WHY}
# Every other row of the Linux test, and the download: the control must look each up as that test says, and the proxy of
# a run with one must be asked for it, or the run would pass without having tried it.
TRIED = [row for row in linux.ROWS if row.name not in NOT_TRIED] + [linux.Row(DOWNLOAD_HOST)]
# The audit subcategory "Filtering Platform Connection"; by its number, which is the same in every language.
AUDIT = "{0CCE9226-69AE-11D9-BED3-505054503030}"
DNS_LOG = "Microsoft-Windows-DNS-Client/Operational"
PROGRAM = "preck-shell.exe"
# The programs of GitHub's runner and of the machine under it, whose missed records another run may make up for.
# Never a program that acts for others (`svchost.exe`, `system`): it would speak for the browser too.
RUNNER_PROGRAMS = ("hosted-compute-agent", "windowsazureguestagent.exe", "waappagent.exe")
# Its name ends in a number that differs from machine to machine.
RUNNER_PREFIX = "provjobd.exe"
# The service that searches for a proxy ("WinHTTP Web Proxy Auto-Discovery"), as the trace of calls names it, and the
# name that it looks up, alone or with a search domain of the computer behind it.
SEARCH_SERVICE = "3473dd4d-2e88-4006-9cba-22570909dd10"
SEARCH_NAME = "wpad"
CALLS_SESSION = "preck-proxy-calls"


@dataclass(frozen=True)
class Connection:
    """An event 5156 or 5157."""

    pid: int
    program: str
    outbound: bool
    protocol: int
    address: str
    port: int
    blocked: bool = False


@dataclass(frozen=True)
class Query:
    """A name that the DNS client was asked for (event 3006)."""

    pid: int
    name: str


@dataclass(frozen=True)
class Packet:
    """What a packet of the capture was sent to, and the name it asked for when it is a DNS query."""

    protocol: int
    address: str
    port: int
    name: str
    opens: bool


@dataclass
class Record:
    """What one run recorded."""

    connections: list[Connection] = field(default_factory=list)
    queries: list[Query] = field(default_factory=list)
    packets: list[Packet] = field(default_factory=list)
    # The program's processes, and the process of this test, which is the proxy.
    program_pids: set[int] = field(default_factory=set)
    proxy_pid: int = 0
    # From the trace of calls: the programs that had Windows search for a proxy, how many calls to any service the
    # program began, and how many events the trace lost (None: it does not say).
    searchers: set[str] = field(default_factory=set)
    program_calls: int = 0
    calls_lost: int | None = None
    # The program of each process, and the services of those that hold some.
    programs: dict[int, str] = field(default_factory=dict)
    services: dict[int, str] = field(default_factory=dict)
    # The DNS suffixes of the computer.
    suffixes: set[str] = field(default_factory=set)


def events(xml: str):
    """The events of `wevtutil qe /f:xml`, which writes one element after another, as (id, process, data)."""
    space = "{http://schemas.microsoft.com/win/2004/08/events/event}"
    for event in ElementTree.fromstring(f"<all>{xml}</all>"):
        system = event.find(space + "System")
        assert system is not None, "an event without its System element"
        execution = system.find(space + "Execution")
        data = {item.get("Name"): item.text or "" for item in event.iter(space + "Data")}
        pid = int(execution.get("ProcessID", "0")) if execution is not None else 0
        yield int(system.findtext(space + "EventID", "")), pid, data


def read_connections(xml: str) -> list[Connection]:
    found = []
    for number, _, data in events(xml):
        if number not in (5156, 5157):
            continue
        outbound = data["Direction"] == "%%14593"
        found.append(
            Connection(
                int(data["ProcessID"]),
                data["Application"].rsplit("\\", 1)[-1].lower(),
                outbound,
                int(data["Protocol"]),
                data["DestAddress"],
                int(data["DestPort"]),
                number == 5157,
            )
        )
    return found


def read_queries(xml: str) -> list[Query]:
    return [
        Query(pid, data["QueryName"].lower().rstrip("."))
        for number, pid, data in events(xml)
        if number == 3006 and data.get("QueryName")
    ]


def read_calls(xml: str) -> tuple[list[tuple[int, str]], int | None]:
    """The (process, interface) of each call that a client began (event 5 of Microsoft-Windows-RPC), and how many events
    the trace lost. `tracerpt` writes a hundred thousand events for a run, so they are not parsed as XML."""
    calls = []
    for event in re.split(r"<Event[ >]", xml)[1:]:
        if not re.search(r"<EventID[^>]*>\s*5\s*<", event):
            continue
        pid = re.search(r'ProcessID="(\d+)"', event)
        interface = re.search(r'Name="InterfaceUuid"[^>]*>\s*\{?([0-9A-Fa-f-]{36})', event)
        if pid and interface:
            calls.append((int(pid[1]), interface[1].lower()))
    lost = re.search(r'Name="EventsLost"[^>]*>\s*(\d+)', xml)
    return calls, int(lost[1]) if lost else None


def read_packet(frame: bytes) -> Packet | None:
    """One Ethernet frame with TCP or UDP in it."""
    if len(frame) < 14:
        return None
    kind, at = struct.unpack_from("!H", frame, 12)[0], 14
    if kind == 0x8100:
        kind, at = struct.unpack_from("!H", frame, 16)[0], 18
    if kind == 0x0800 and len(frame) >= at + 20:
        protocol = frame[at + 9]
        address = str(ipaddress.ip_address(frame[at + 16 : at + 20]))
        at += (frame[at] & 0x0F) * 4
    elif kind == 0x86DD and len(frame) >= at + 40:
        protocol = frame[at + 6]
        address = str(ipaddress.ip_address(frame[at + 24 : at + 40]))
        at += 40
    else:
        return None
    if protocol not in (6, 17) or len(frame) < at + (14 if protocol == 6 else 8):
        return None
    port = struct.unpack_from("!H", frame, at + 2)[0]
    if protocol == 6:
        # A SYN without an ACK: this packet opens a connection.
        return Packet(protocol, address, port, "", frame[at + 13] & 0x12 == 0x02)
    return Packet(protocol, address, port, linux.query_name(frame[at + 8 :]), False)


def read_capture(data: bytes) -> list[Packet]:
    """The packets of a pcapng file, as `pktmon etl2pcap` writes it."""
    found: list[Packet] = []
    at, order, links = 0, "<", []
    while at + 12 <= len(data):
        kind = struct.unpack_from(order + "I", data, at)[0]
        if kind == 0x0A0D0D0A:
            order = "<" if data[at + 8 : at + 12] == b"\x4d\x3c\x2b\x1a" else ">"
            links = []
        length = struct.unpack_from(order + "I", data, at + 4)[0]
        if length < 12:
            break
        if kind == 1:
            links.append(struct.unpack_from(order + "H", data, at + 8)[0])
        elif kind == 6:
            interface, size = struct.unpack_from(order + "I", data, at + 8)[0], 0
            size = struct.unpack_from(order + "I", data, at + 20)[0]
            if interface < len(links) and links[interface] == 1:
                packet = read_packet(data[at + 28 : at + 28 + size])
                if packet:
                    found.append(packet)
        at += length
    # pktmon records a packet at each part of the network stack that it passes.
    return list(dict.fromkeys(found))


def is_loopback(address: str) -> bool:
    return ipaddress.ip_address(address.split("%")[0]).is_loopback


def is_test_name(name: str) -> bool:
    """A name that only the proxy of this test can answer, also with a search domain of the system behind it."""
    return any(label in ("invalid", "onion") for label in name.split("."))


def of_the_program(record: Record) -> tuple[list[Connection], set[str]]:
    """The connections that the firewall names the program for, and the names the program asked for."""
    connections = [c for c in record.connections if c.program == PROGRAM]
    pids = record.program_pids | {c.pid for c in connections}
    return connections, {q.name for q in record.queries if q.pid in pids}


def plain_address(address: str) -> str:
    return str(ipaddress.ip_address(address.split("%")[0]))


def is_search_name(name: str) -> bool:
    return name.split(".")[0] == SEARCH_NAME


def asked_by(record: Record, name: str) -> str:
    """Who the log of the DNS client names for a lookup, to put behind a finding; nothing if it does not name the
    lookup. A service looks names up for other programs, and no record here says for which."""
    described, for_others = set(), False
    for q in record.queries:
        if q.name == name and q.pid != record.proxy_pid:
            program = record.programs.get(q.pid, f"process {q.pid}, not seen in the list")
            services = record.services.get(q.pid, "")
            described.add(f"{program} (services: {services})" if services else program)
            for_others |= bool(services) or program in ACTS_FOR_OTHERS
    if not described:
        return ""
    unknown = "; which program had it look the name up cannot be known" if for_others else ""
    return f": asked by {', '.join(sorted(described))}{unknown}"


def unlogged(record: Record) -> list[tuple[object, str]]:
    """What the capture holds and no log gives a program, so that it could be the program's: a name or a
    (protocol, address, port), each with its finding. Every lookup of `wpad` is one, also from the DNS client's log:
    the process that the log names is the service, whoever had it search."""
    connections = {(c.protocol, plain_address(c.address), c.port) for c in record.connections}
    names = {q.name for q in record.queries}
    looked_up = names | {p.name for p in record.packets}
    found: list[tuple[object, str]] = [
        (name, f"{name} was looked up, to search for a proxy") for name in sorted(looked_up) if is_search_name(name)
    ]
    for p in record.packets:
        # An opening of a TCP connection, or QUIC.
        to = (p.protocol, p.address, p.port)
        if (p.opens or (p.protocol, p.port) == (17, 443)) and to not in connections:
            found.append((to, f"no log names who sent protocol {p.protocol} to {p.address} port {p.port}"))
        if p.name and p.name not in names and not is_search_name(p.name):
            found.append((p.name, f"no log names who asked for {p.name}"))
    return found


def is_runner_program(program: str) -> bool:
    return program in RUNNER_PROGRAMS or program.startswith(RUNNER_PREFIX)


def of_the_runner(runs: list[tuple[str, Record, dict[int, str]]], pages: set[str]) -> dict[object, str]:
    """The names and (protocol, address, port) that a log of some run gives a program of the runner, each with that
    program and run. A record of Windows can miss one there that it holds in another run. Nothing is taken that is a
    name of the pages (`pages`, a test name, or one that the browser or the proxy asked for in any run), an address
    that either of them connected to, an inbound connection, file sharing or QUIC. Nor is `wpad`: `of_windows` judges
    it by its own run."""
    ours: set[str] = set()
    names_of_pages = set(pages)
    for _, record, _ in runs:
        pids = record.program_pids | {record.proxy_pid} | {c.pid for c in record.connections if c.program == PROGRAM}
        ours |= {plain_address(c.address) for c in record.connections if c.pid in pids}
        names_of_pages |= {q.name for q in record.queries if q.pid in pids}
    found: dict[object, str] = {}
    for case, record, names in runs:
        for q in record.queries:
            program = names.get(q.pid, "")
            of_a_page = is_test_name(q.name) or any(linux.asked_name({q.name}, host) for host in names_of_pages)
            if is_runner_program(program) and not of_a_page and not is_search_name(q.name):
                found.setdefault(q.name, f"{program} in {case}")
        for c in record.connections:
            address = plain_address(c.address)
            never = c.port in SHARING_PORTS or (c.protocol, c.port) == (17, 443)
            if is_runner_program(c.program) and c.outbound and not never and address not in ours:
                found.setdefault((c.protocol, address, c.port), f"{c.program} in {case}")
    return found


def of_windows(record: Record, pages: set[str]) -> dict[object, str]:
    """The lookups of `wpad`, logged or captured, that Windows made by itself. The log of the DNS client must give the
    name to another process than the program and the proxy, and the trace of calls must show that no program had Windows
    search for a proxy in this run, but for those of the runner. A service that asked counts as anybody: it may have
    acted for the browser. The trace counts only if it lost nothing and holds calls of the program."""
    own = record.program_pids | {record.proxy_pid}
    logged = any(is_search_name(q.name) and q.pid not in own for q in record.queries)
    asked = any(not is_runner_program(program) for program in record.searchers)
    if not logged or asked or record.calls_lost != 0 or not record.program_calls:
        return {}
    return {
        name: "Windows itself, no program had it search for a proxy"
        for name in {q.name for q in record.queries} | {p.name for p in record.packets}
        if is_search_name(name) and not any(linux.asked_name({name}, host) for host in pages)
    }


def netbios_name(name: str) -> str:
    """The name in a NetBIOS query (32 letters from `a` to `p`, half a byte each), without its last byte, which says
    what kind of name it is; nothing if `name` is not of that form."""
    if len(name) != 32 or not set(name) <= set("abcdefghijklmnop"):
        return ""
    half = [ord(letter) - ord("a") for letter in name]
    raw = bytes(half[at] * 16 + half[at + 1] for at in range(0, 32, 2))
    return raw[:15].decode("ascii", "replace").rstrip(" ").lower()


def of_logged(record: Record, runs: list[tuple[str, Record, dict[int, str]]], pages: set[str]) -> dict[object, str]:
    """The captured names that are a name of this run's DNS client log in another form, each with that name and who
    asked for it: with a DNS suffix of the computer behind it, or as a NetBIOS name. Never a test name, `wpad`, a name
    of the pages (`pages`) or one that the browser or the proxy asked for in any run, in either form."""
    never = set(pages)
    for _, other, _ in runs:
        never |= of_the_program(other)[1] | {q.name for q in other.queries if q.pid == other.proxy_pid}

    def stays(name: str) -> bool:
        return is_test_name(name) or is_search_name(name) or any(linux.asked_name({name}, host) for host in never)

    found: dict[object, str] = {}
    for p in record.packets:
        short = netbios_name(p.name) if (p.protocol, p.port) == (17, 137) else ""
        for name in sorted({q.name for q in record.queries}):
            for suffix in record.suffixes:
                if p.name == f"{name}.{suffix}" and not stays(p.name):
                    found[p.name] = f"{name}, with the suffix {suffix} behind it{asked_by(record, name)}"
            # NetBIOS has only the first label of a longer name, so that of a name above stays too.
            if short == name and not stays(name) and not any(short == host.split(".")[0][:15] for host in never):
                found[p.name] = f"{short} in its NetBIOS form{asked_by(record, name)}"
    return found


def unnamed(record: Record, runner: dict[object, str]) -> list[str]:
    return [finding for what, finding in unlogged(record) if what not in runner]


def passed(record: Record, runner: dict[object, str]) -> list[str]:
    """What `unnamed` let through, to be read in the report."""
    return sorted({f"{finding}; named for {runner[what]}" for what, finding in unlogged(record) if what in runner})


def leaks(record: Record, proxy: tuple[str, int], hosts: set[str], runner: dict[object, str]) -> list[str]:
    """What a run with a proxy recorded and must not have. `hosts` are the names that the program asked for without a
    proxy on the real page: its hosts and those of their certificates, which only the proxy may look up now.
    `runner` is what `of_the_runner` found in all the runs, and `of_windows` and `of_logged` in this one."""
    connections, names = of_the_program(record)
    found = []
    if PROGRAM in record.searchers:
        found.append("the program had Windows search for a proxy")
    # Without a sound trace, nothing shows that it did not.
    if record.calls_lost is None:
        found.append("the trace of calls does not say how many events it lost")
    elif record.calls_lost:
        found.append(f"events that the trace of calls lost: {record.calls_lost}")
    if not record.program_calls:
        found.append("the trace of calls holds no call of the program")
    for c in connections:
        if not is_loopback(c.address):
            direction = "to" if c.outbound else "from"
            blocked = " (blocked by the firewall)" if c.blocked else ""
            found.append(f"the program: protocol {c.protocol} {direction} {c.address} port {c.port}{blocked}")
    found += [f"the program asked for the name {name}" for name in sorted(names)]
    asked = {q.name for q in record.queries if is_test_name(q.name)}
    asked |= {p.name for p in record.packets if is_test_name(p.name)}
    found += [f"a name of the page was looked up: {name}{asked_by(record, name)}" for name in sorted(asked - names)]
    others = {q.name for q in record.queries if q.pid != record.proxy_pid}
    real = {name for name in others - names - asked if any(linux.asked_name({name}, host) for host in hosts)}
    found += [
        f"{name} was looked up by another process than the proxy{asked_by(record, name)}" for name in sorted(real)
    ]
    found += unnamed(record, runner)
    # File sharing is the system's, so the firewall names no program of the browser for it.
    opened = [(c.address, c.port) for c in record.connections if c.outbound and c.protocol == 6]
    opened += [(p.address, p.port) for p in record.packets if p.opens]
    found += [
        f"a connection of file sharing was opened to {address} port {port}"
        for address, port in opened
        if port in SHARING_PORTS and not is_loopback(address)
    ]
    if connections and not any((c.address, c.port) == proxy for c in connections):
        found.append("the program connected, but not to the proxy")
    return sorted(set(found))


def control_failures(record: Record, page: str) -> list[str]:
    """What the run without a proxy must show, or the runs with one would pass by seeing nothing."""
    connections, names = of_the_program(record)
    failures = []
    if page == "page":
        failures += linux.control_failures(linux.Trace(set(), names, set()), TRIED)
        if not any(linux.asked_name({p.name}, row.name) for p in record.packets for row in TRIED if row.looked_up):
            failures.append("the capture holds no query for a name of the page")
    if page == "https":
        if not names & {OCSP_HOST, CRL_HOST}:
            failures.append("the DNS client's log does not show the program asking whether the certificate is revoked")
        direct = {(c.address, c.port) for c in connections if c.outbound and not is_loopback(c.address)}
        if not any(port == 443 for _, port in direct):
            failures.append("the firewall's log shows no direct connection of the program to port 443")
        if not any(p.opens and (p.address, p.port) in direct for p in record.packets):
            failures.append("the capture holds no opening of a connection that the firewall's log gives the program")
        # Without a proxy, Windows' certificate check fetches from inside the program, and searches for a proxy first.
        if PROGRAM not in record.searchers:
            failures.append("the trace of calls does not show the program having Windows search for a proxy")
    if page == "file":
        # Any process: the system looks the computer up, not the program.
        asked = {q.name for q in record.queries} | {p.name for p in record.packets}
        if not linux.asked_name(asked, FILE_HOST):
            failures.append(f"nothing looked {FILE_HOST} up")
    return failures


def shows_the_check(findings: list[str]) -> bool:
    """Whether the findings of `leaks` hold the program's own lookup for the certificate. They must, when `leaks` is
    given the run of the HTTPS page without a proxy, in which the program asks past any proxy."""
    return any(f"the program asked for the name {host}" in findings for host in (OCSP_HOST, CRL_HOST))


def proxy_failures(asked: set[str]) -> list[str]:
    """Each row of the page reached the proxy, and each row that makes no request did not."""
    return linux.proxy_failures(asked - NOT_TRIED.keys(), TRIED)


class Server(linux.Server):
    """The proxy and site of the Linux test, which also sends a file and the page with the certificate."""

    def __init__(self, context: ssl.SSLContext) -> None:
        self.context = context
        super().__init__()

    def serve(self, connection: socket.socket) -> None:
        connection.settimeout(20)
        try:
            # Asked directly for the HTTPS page, without a proxy.
            direct = connection.recv(1, socket.MSG_PEEK) == b"\x16"
        except OSError:
            direct = False
        if direct:
            with connection:
                self.secure(connection)
        else:
            super().serve(connection)

    def secure(self, connection: socket.socket) -> None:
        """Answer one request for the page with the certificate, over TLS."""
        try:
            with self.context.wrap_socket(connection, server_side=True) as tls:
                self.http(tls, tls.recv(65536), CERT_HOST)
        except OSError:
            # The browser gave the connection up.
            pass

    def socks(self, connection: socket.socket) -> None:
        connection.sendall(b"\x05\x00")
        request = connection.recv(65536)
        if request[3:4] != b"\x03":
            self.asked.add("(a SOCKS5 request without a name)")
            return
        host = request[5 : 5 + request[4]].decode()
        self.asked.add(host)
        connection.sendall(b"\x05\x00\x00\x01\x00\x00\x00\x00\x00\x00")
        if host == CERT_HOST:
            self.secure(connection)
        else:
            self.http(connection, connection.recv(65536), host)

    def http(self, connection: socket.socket, data: bytes, tunnel: str = "") -> None:
        words = data.split(b"\r\n")[0].decode(errors="replace").split(" ")
        if not tunnel and words[0] == "CONNECT" and words[1].rpartition(":")[0] == CERT_HOST:
            self.asked.add(CERT_HOST)
            connection.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
            self.secure(connection)
            return
        super().http(connection, data, tunnel)

    def answer(self, connection: socket.socket, method: str, host: str, path: str, headers: dict[str, str]) -> None:
        if host == CERT_HOST:
            kind, more, body = "text/html", "", CERT_PAGE.encode()
        elif path == "/page":
            kind, more, body = "text/html", "", (linux.PAGE + MORE_OF_THE_PAGE).encode()
        elif host == DOWNLOAD_HOST:
            kind, body = "application/octet-stream", DOWNLOAD_BODY
            more = 'Content-Disposition: attachment; filename="file.bin"\r\n'
        else:
            super().answer(connection, method, host, path, headers)
            return
        connection.sendall(
            f"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {len(body)}\r\n"
            f"{more}Connection: close\r\n\r\n".encode()
            + body
        )


def command(*words: str, check: bool = True) -> str:
    done = subprocess.run(words, capture_output=True, stdin=subprocess.DEVNULL)
    if check and done.returncode:
        raise RuntimeError(f"{' '.join(words)}: {done.returncode}: {(done.stdout + done.stderr)[-500:]!r}")
    return done.stdout.decode("utf-8", "replace")


def certificate(folder: str) -> tuple[str, str, str]:
    """Make an authority and a certificate of CERT_HOST signed by it. Returns the files of the authority, of the
    certificate and of its key. The certificate names OCSP_HOST and CRL_HOST."""
    openssl = shutil.which("openssl") or os.path.join(
        os.environ.get("ProgramFiles", ""), "Git", "usr", "bin", "openssl.exe"
    )
    files = {name: os.path.join(folder, name) for name in ("ca.pem", "ca.key", "leaf.pem", "leaf.key", "csr", "ext")}
    # Each run has an authority of its own, by name too: Windows keeps what it learnt about a chain.
    subject = f"/CN=Preck proxy check {os.urandom(8).hex()}"
    new = (openssl, "req", "-newkey", "rsa:2048", "-nodes")
    command(*new, "-x509", "-days", "2", "-subj", subject, "-keyout", files["ca.key"], "-out", files["ca.pem"])
    command(*new, "-subj", f"/CN={CERT_HOST}", "-keyout", files["leaf.key"], "-out", files["csr"])
    with open(files["ext"], "w") as file:
        file.write(
            f"basicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:{CERT_HOST}\n"
            f"authorityInfoAccess=OCSP;URI:http://{OCSP_HOST}/\ncrlDistributionPoints=URI:http://{CRL_HOST}/ca.crl\n"
        )
    signer = ("-CA", files["ca.pem"], "-CAkey", files["ca.key"], "-set_serial", "2")
    made = ("-in", files["csr"], "-out", files["leaf.pem"], "-extfile", files["ext"], "-days", "2")
    command(openssl, "x509", "-req", *signer, *made)
    return files["ca.pem"], files["leaf.pem"], files["leaf.key"]


def read_services(listed: str) -> dict[int, str]:
    """The services of each process that holds some, from `tasklist /SVC /FO CSV /NH`."""
    return {
        int(row[1]): row[2] for row in csv.reader(io.StringIO(listed)) if len(row) > 2 and row[2] not in ("", "N/A")
    }


def services() -> dict[int, str]:
    return read_services(command("tasklist", "/SVC", "/FO", "CSV", "/NH"))


def read_suffixes(listed: str) -> set[str]:
    """The suffixes, from one to a line."""
    return {line.strip().strip(".").lower() for line in listed.splitlines()} - {""}


def suffixes() -> set[str]:
    """The DNS suffixes of the computer: its search list, those of its network adapters and its own domain."""
    asked = (
        "(Get-DnsClientGlobalSetting).SuffixSearchList; (Get-DnsClient).ConnectionSpecificSuffix; "
        "[System.Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().DomainName"
    )
    return read_suffixes(command("powershell", "-NoProfile", "-NonInteractive", "-Command", asked))


def processes() -> dict[int, str]:
    listed = command("tasklist", "/FO", "CSV", "/NH")
    return {int(row[1]): row[0].lower() for row in csv.reader(io.StringIO(listed)) if len(row) > 1}


def start_calls(trace: str) -> None:
    # One that an earlier run left behind.
    command("logman", "stop", CALLS_SESSION, "-ets", check=False)
    provider = ("-p", "Microsoft-Windows-RPC", "0xffffffffffffffff", "4")
    buffers = ("-bs", "1024", "-nb", "64", "256")
    command("logman", "create", "trace", CALLS_SESSION, *provider, "-o", trace, *buffers, "-ets")


def stop_calls(trace: str) -> tuple[list[tuple[int, str]], int | None]:
    command("logman", "stop", CALLS_SESSION, "-ets")
    written = f"{trace}.xml"
    command("tracerpt", trace, "-o", written, "-of", "XML", "-lr", "-y")
    with open(written, "rb") as file:
        data = file.read()
    os.remove(written)
    os.remove(trace)
    return read_calls(data.decode("utf-16" if data[:2] in (b"\xff\xfe", b"\xfe\xff") else "utf-8", "replace"))


def recorded(folder: str, case: str, act) -> tuple[Record, dict[int, str]]:
    """Record all four ways while `act` runs. `act` adds the processes it sees to the dictionary it is given."""
    names = processes()
    held = services()
    computer_suffixes = suffixes()
    command("ipconfig", "/flushdns")
    # Certificate lists and answers that Windows keeps would hide that it fetches them.
    command("certutil", "-urlcache", "*", "delete", check=False)
    command("wevtutil", "cl", "Security")
    command("wevtutil", "cl", DNS_LOG)
    trace = os.path.join(folder, f"{case}.etl")
    calls_trace = os.path.join(folder, f"{case}-calls.etl")
    start_calls(calls_trace)
    command("pktmon", "start", "--capture", "--pkt-size", "0", "--file-size", "1024", "--file-name", trace)
    try:
        act(names)
        # The firewall's events are written a moment after what they report.
        time.sleep(3)
    finally:
        command("pktmon", "stop")
    calls, lost = stop_calls(calls_trace)
    wanted = "*[System[(EventID=5156 or EventID=5157)]]"
    record = Record(
        connections=read_connections(command("wevtutil", "qe", "Security", f"/q:{wanted}", "/f:xml")),
        queries=read_queries(command("wevtutil", "qe", DNS_LOG, "/f:xml")),
        proxy_pid=os.getpid(),
    )
    capture = os.path.join(folder, f"{case}.pcapng")
    command("pktmon", "etl2pcap", trace, "--out", capture)
    with open(capture, "rb") as file:
        record.packets = read_capture(file.read())
    names.update(processes())
    held.update(services())
    for connection in record.connections:
        names.setdefault(connection.pid, connection.program)
    record.program_pids = {pid for pid, name in names.items() if name == PROGRAM}
    record.searchers = {
        names.get(pid, f"process {pid}, not seen in the list") for pid, service in calls if service == SEARCH_SERVICE
    }
    record.program_calls = sum(pid in record.program_pids for pid, _ in calls)
    record.calls_lost = lost
    record.programs, record.services = names, held
    record.suffixes = computer_suffixes | suffixes()
    return record, names


def browser(binary: str, folder: str, case: str, values: str, address: str, server, env: dict[str, str]):
    """What to do in one run: start the window, let the page do its work, close the window."""
    problems: list[str] = []
    profile = os.path.join(folder, case)
    downloads = os.path.join(profile, "downloads")
    os.makedirs(downloads, exist_ok=True)
    with open(os.path.join(profile, "settings.json"), "w") as file:
        file.write(linux.settings_file(values))

    def act(names: dict[int, str]) -> None:
        words = [binary, "--profile", profile, "--downloads-folder", downloads]
        with open(os.path.join(folder, f"{case}.out"), "w") as output:
            window = subprocess.Popen(words + ([address] if address else []), env=env, stdout=output, stderr=output)
            end = time.monotonic() + (45 if address else 20)
            while time.monotonic() < end and window.poll() is None:
                names.update(processes())
                time.sleep(0.5)
            if window.poll() is not None:
                problems.append(f"the window ended by itself with status {window.returncode}")
                return
            # Without /F this asks the window to close, as its close button does.
            command("taskkill", "/PID", str(window.pid), check=False)
            try:
                window.wait(30)
            except subprocess.TimeoutExpired:
                problems.append("the window did not close and was ended")
                command("taskkill", "/F", "/T", "/PID", str(window.pid), check=False)
                window.wait(30)

    def after() -> list[str]:
        if address.endswith("/page"):
            if not any(path == "/done" for _, path in server.requests):
                problems.append("the page did not get to the end")
            downloaded = os.path.join(downloads, "file.bin")
            if server.asked and DOWNLOAD_HOST in server.asked:
                if not os.path.exists(downloaded) or os.path.getsize(downloaded) != len(DOWNLOAD_BODY):
                    problems.append("the download did not arrive")
        return problems

    return act, after


def described(record: Record, names: dict[int, str]) -> list[str]:
    """Everything a run recorded, one line each."""
    connections = sorted(
        {
            (c.program, c.protocol, "out" if c.outbound else "in", c.address, c.port)
            for c in record.connections
            # What other programs say over this computer itself cannot leave it.
            if c.program == PROGRAM or not is_loopback(c.address)
        }
    )
    lines = [f"  firewall: {p} protocol {n} {d} {a} port {port}" for p, n, d, a, port in connections]
    lines += sorted(
        {
            f"  DNS client: {names.get(q.pid, q.pid)}"
            f"{f' (services: {record.services[q.pid]})' if q.pid in record.services else ''} asked for {q.name}"
            for q in record.queries
        }
    )
    lines += sorted({f"  capture: DNS query for {p.name}" for p in record.packets if p.name})
    lines += sorted({f"  capture: connection opened to {p.address} port {p.port}" for p in record.packets if p.opens})
    udp = {(p.address, p.port) for p in record.packets if p.protocol == 17 and p.port != 53}
    lines += [f"  capture: UDP to {a} port {port}" for a, port in sorted(udp)]
    lines += [f"  calls: {program} had Windows search for a proxy" for program in sorted(record.searchers)]
    lines.append(f"  calls: {record.program_calls} of the program to any service; events lost: {record.calls_lost}")
    return lines


def measure(binary: str, results: str) -> int:
    command("auditpol", "/set", f"/subcategory:{AUDIT}", "/success:enable", "/failure:enable")
    command("wevtutil", "sl", "Security", "/ms:536870912")
    command("wevtutil", "sl", DNS_LOG, "/e:true", "/ms:536870912")
    report = open(os.path.join(results, "report.txt"), "w", encoding="utf-8")

    def say(line: str) -> None:
        print(line, flush=True)
        report.write(line + "\n")
        report.flush()

    failed = []
    # The names that the program asks for without a proxy on the real page.
    hosts: set[str] = set()
    runs: list[tuple[str, Record, dict[int, str]]] = []
    judged = []
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        authority, leaf, key = certificate(folder)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(leaf, key)
        with open(authority) as file:
            thumbprint = hashlib.sha1(ssl.PEM_cert_to_DER_cert(file.read())).hexdigest()
        command("certutil", "-addstore", "-f", "Root", authority)
        # Removed when the script ends; a run that is killed leaves a root whose key was deleted with the folder.
        atexit.register(command, "certutil", "-delstore", "Root", thumbprint, check=False)
        record, names = recorded(folder, "idle", lambda names: time.sleep(45))
        say("== no browser")
        say(f"  the computer's DNS suffixes: {', '.join(sorted(record.suffixes)) or 'none'}")
        for line in described(record, names):
            say(line)
        runs.append(("no browser", record, names))
        for kind in ("control", "http", "socks5"):
            for page in ("page", "https", "start", "file"):
                case = f"{kind}-{page}"
                server = Server(context)
                proxy = ("127.0.0.1", server.port)
                values = '"network.proxy": "none"'
                if kind != "control":
                    server_url = f"{kind}://127.0.0.1:{server.port}"
                    values = f'"network.proxy": "manual", "network.proxy_server": "{server_url}"'
                env = {k: v for k, v in os.environ.items() if not k.lower().endswith("_proxy") and k != "HOST_FILE"}
                https = f"https://{CERT_HOST}/"
                address = {"page": "http://page.invalid/page", "https": https, "start": "", "file": FILE_ADDRESS}[page]
                if kind == "control" and page == "page":
                    host_file = os.path.join(folder, "hosts")
                    with open(host_file, "w") as file:
                        file.write("127.0.0.1 page.invalid\n")
                    env["HOST_FILE"] = host_file
                    address = f"http://page.invalid:{server.port}/page"
                if kind == "control" and page == "https":
                    host_file = os.path.join(folder, "hosts-https")
                    with open(host_file, "w") as file:
                        file.write(f"127.0.0.1 {CERT_HOST}\n{ELSEWHERE_ADDRESS} {ELSEWHERE_HOST}\n")
                    env["HOST_FILE"] = host_file
                    address = f"https://{CERT_HOST}:{server.port}/"
                act, after = browser(binary, folder, case, values, address, server, env)
                record, names = recorded(folder, case, act)
                problems = after()
                if page == "https" and (CERT_HOST, "/") not in server.requests:
                    problems.append("the page with the certificate was not asked for")
                server.close()
                runs.append((case, record, names))
                with open(os.path.join(folder, f"{case}.out"), errors="replace") as output:
                    judged.append((kind, page, record, proxy, server, problems, output.read()[-2000:]))
                if kind == "control" and page == "https":
                    hosts |= of_the_program(record)[1]
                say(f"== {case}")
                say(f"  the proxy was asked for: {', '.join(sorted(server.asked)) or 'nothing'}")
                for line in described(record, names):
                    say(line)
    pages = hosts | {*CERT_HOSTS, FILE_HOST}
    runner = of_the_runner(runs, pages)
    for kind, page, record, proxy, server, problems, ending in judged:
        case = f"{kind}-{page}"
        explained = runner | of_windows(record, pages) | of_logged(record, runs, pages)
        if kind == "control":
            problems += control_failures(record, page)
            if page == "https":
                findings = leaks(record, proxy, pages, explained)
                if not shows_the_check(findings):
                    problems.append("judged as a run with a proxy, the lookup for the certificate is not found")
                say(f"{case}, judged as a run with a proxy, which it must fail:")
                for finding in findings:
                    say(f"  ? {finding}")
        else:
            problems += leaks(record, proxy, hosts | set(CERT_HOSTS), explained)
            if page == "page":
                problems += proxy_failures(server.asked)
        say(f"{case}: {'FAILED' if problems else 'ok'}")
        for problem in problems:
            say(f"  ! {problem}")
        for line in passed(record, explained) if kind != "control" else []:
            say(f"  passed: {line}")
        if problems:
            failed.append(case)
            say(f"  the end of the browser's output:\n{ending}")
    say(f"failed: {', '.join(failed)}" if failed else "every run is ok")
    report.close()
    return 1 if failed else 0


def self_test() -> int:
    """The reading of the four records and the judging of them, on made-up input."""
    space = "http://schemas.microsoft.com/win/2004/08/events/event"

    def event(number: int, pid: int, **data: str) -> str:
        items = "".join(f"<Data Name='{name}'>{value}</Data>" for name, value in data.items())
        return (
            f"<Event xmlns='{space}'><System><EventID>{number}</EventID><Execution ProcessID='{pid}'/></System>"
            f"<EventData>{items}</EventData></Event>"
        )

    def connection(number: int, application: str, address: str, port: int) -> str:
        return event(
            number,
            4,
            ProcessID="10",
            Application=application,
            Direction="%%14593",
            Protocol="6",
            DestAddress=address,
            DestPort=str(port),
        )

    program = "\\device\\harddiskvolume4\\a\\target\\debug\\preck-shell.exe"
    connections = read_connections(connection(5156, program, "192.0.2.7", 443) + connection(5157, "x", "::1", 1))
    queries = read_queries(event(3006, 10, QueryName="Ws.Invalid.") + event(3008, 11, QueryName="other.invalid"))

    name = b"\x02ws\x07invalid\x00"
    dns = b"\x00\x01\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00" + name + b"\x00\x01\x00\x01"

    def frame(protocol: int, port: int, rest: bytes) -> bytes:
        head = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 0, 0, 0, 64, protocol, 0, b"\x0a\0\0\x01", b"\xc0\0\x02\x07")
        return b"\0" * 12 + b"\x08\x00" + head + struct.pack("!HH", 5000, port) + rest

    def block(kind: int, body: bytes) -> bytes:
        body += b"\0" * (-len(body) % 4)
        return struct.pack("<II", kind, len(body) + 12) + body + struct.pack("<I", len(body) + 12)

    def packet(data: bytes) -> bytes:
        return block(6, struct.pack("<IIIII", 0, 0, 0, len(data), len(data)) + data)

    syn = frame(6, 443, struct.pack("!IIBBHHH", 0, 0, 0x50, 0x02, 0, 0, 0))
    query = frame(17, 53, struct.pack("!HH", len(dns) + 8, 0) + dns)
    capture = block(0x0A0D0D0A, b"\x4d\x3c\x2b\x1a\x01\0\0\0" + b"\xff" * 8) + block(1, struct.pack("<HHI", 1, 0, 0))
    packets = read_capture(capture + packet(syn) + packet(syn) + packet(query))

    proxy = ("127.0.0.1", 8000)
    to_proxy = Connection(10, PROGRAM, True, 6, *proxy)
    clean = Record([to_proxy, Connection(5, "svchost.exe", True, 6, "192.0.2.9", 80)], [], [], {10}, 1)
    clean.program_calls, clean.calls_lost = 18, 0

    def with_(**change) -> Record:
        return Record(**{**clean.__dict__, **change})

    everything = [Query(10, row.name) for row in TRIED if row.looked_up]
    reached = {row.name for row in TRIED if row.asked}
    media = {"video.invalid", "audio.invalid"}
    quic = [Packet(17, "192.0.2.7", 443, "", False)]
    looked = [Packet(17, "192.0.2.53", 53, "ws.invalid", False)]
    direct = Connection(10, PROGRAM, True, 6, "192.0.2.7", 443)
    opened = [Packet(6, "192.0.2.7", 443, "", True)]
    agent = Connection(6, "hosted-compute-agent", True, 6, "192.0.2.7", 443)
    seen = {4: "system", 5: "svchost.exe", 6: "hosted-compute-agent", 7: "other.exe", 10: PROGRAM, 1: "python.exe"}
    elsewhere = with_(connections=[agent], queries=[Query(6, "agent.example")])

    def excused(*others: Record, pages: frozenset[str] = frozenset()) -> dict[object, str]:
        return of_the_runner([("http-page", record, seen) for record in others], set(pages))

    def connecting(program: str, protocol: int = 6, port: int = 443, outbound: bool = True) -> bool:
        """Whether a connection that another run names for `program` is let through."""
        other = Connection(6, program, outbound, protocol, "192.0.2.7", port)
        return (protocol, "192.0.2.7", port) in excused(with_(connections=[other]))

    def asking(pid: int, name: str) -> Record:
        return with_(queries=[Query(pid, name)])

    def call(number: int, pid: int, service: str) -> str:
        return (
            f'<Event xmlns="{space}"><System><EventID>{number}</EventID><Execution ProcessID="{pid}" /></System>'
            f'<EventData><Data Name="InterfaceUuid">{{{service.upper()}}}</Data></EventData></Event>'
        )

    header = f'<Event xmlns="{space}"><EventData><Data Name="EventsLost">       2</Data></EventData></Event>'
    called = call(5, 10, SEARCH_SERVICE) + call(6, 11, SEARCH_SERVICE)
    searched = {
        "queries": [Query(5, "wpad")],
        "packets": [Packet(17, "192.0.2.53", 53, "wpad.corp.example", False)],
    }
    # The very name of the packet in the log, and a lookup in the log only.
    exact = {"queries": [Query(5, "wpad"), Query(5, "wpad.corp.example")]}
    log_only = {"packets": []}

    def search_passes(**change) -> bool:
        record = with_(**{**searched, **change})
        return leaks(record, proxy, set(), of_windows(record, {"wpad.site.example"})) == []

    def of_windows_with(**change) -> bool:
        """Whether `of_windows` lets the lookup through, whatever else `leaks` finds in the run."""
        return of_windows(with_(**{**searched, **change}), set()) != {}

    def looking_up(name: str) -> bool:
        return search_passes(packets=[Packet(17, "192.0.2.53", 53, name, False)])

    service_asks = with_(queries=[Query(5, "ocsp.example")], programs=seen, services={5: "CryptSvc"})
    listed = '"svchost.exe","5","CryptSvc,Dnscache"\r\n"other.exe","7","N/A"\r\n'
    agents = [*opened, Packet(17, "192.0.2.53", 53, "agent.example", False)]
    checks = [
        ("the firewall's events are read", connections[0] == Connection(10, PROGRAM, True, 6, "192.0.2.7", 443)),
        ("a blocked one too", connections[1].blocked and len(connections) == 2),
        ("only the DNS client's event 3006 is a question", queries == [Query(10, "ws.invalid")]),
        (
            "the capture is read, and a packet counts once",
            packets == [Packet(6, "192.0.2.7", 443, "", True), Packet(17, "192.0.2.7", 53, "ws.invalid", False)],
        ),
        ("a run that only uses the proxy is clean", leaks(clean, proxy, set(), {}) == []),
        ("a direct connection is a leak", len(leaks(with_(connections=[to_proxy, direct]), proxy, set(), {})) == 1),
        (
            "a lookup by the program is a leak",
            len(leaks(with_(queries=[Query(10, "example.org")]), proxy, set(), {})) == 1,
        ),
        (
            "a name of the page in the capture is a leak",
            "a name of the page was looked up: ws.invalid" in leaks(with_(packets=looked), proxy, set(), {}),
        ),
        ("a query in the capture that no log names", unnamed(with_(packets=looked), {}) != []),
        (
            "one that the DNS client's log names",
            unnamed(with_(packets=looked, queries=[Query(7, "ws.invalid")]), {}) == [],
        ),
        ("an opening that no log names", len(unnamed(with_(packets=opened), {})) == 1),
        ("an opening that the firewall's log names", unnamed(with_(packets=opened, connections=[direct]), {}) == []),
        ("UDP to port 443 that no log names", len(unnamed(with_(packets=quic), {})) == 1),
        ("a run with a proxy judges the capture", len(leaks(with_(packets=opened), proxy, set(), {})) == 1),
        (
            "a certificate's host looked up by another",
            len(leaks(with_(queries=[Query(7, "ocsp.example")]), proxy, {"ocsp.example"}, {})) == 1,
        ),
        (
            "also with a search domain behind it",
            len(leaks(with_(queries=[Query(7, "ocsp.example.lan")]), proxy, {"ocsp.example"}, {})) == 1,
        ),
        (
            "the proxy may look a certificate's host up",
            leaks(with_(queries=[Query(1, "ocsp.example")]), proxy, {"ocsp.example"}, {}) == [],
        ),
        (
            "a lookup of the page's name by any process",
            len(leaks(with_(queries=[Query(7, "a.onion")]), proxy, set(), {})) == 1,
        ),
        (
            "a lookup by a service names it, and says that its caller is unknown",
            leaks(service_asks, proxy, {"ocsp.example"}, {})
            == [
                "ocsp.example was looked up by another process than the proxy: asked by svchost.exe (services: "
                "CryptSvc); which program had it look the name up cannot be known"
            ],
        ),
        (
            "one by another program names that program",
            leaks(with_(queries=[Query(7, "ocsp.example")], programs=seen), proxy, {"ocsp.example"}, {})
            == ["ocsp.example was looked up by another process than the proxy: asked by other.exe"],
        ),
        (
            "a name of the page names who asked too",
            leaks(with_(queries=[Query(5, OCSP_HOST)], programs=seen), proxy, set(CERT_HOSTS), {})
            == [
                f"a name of the page was looked up: {OCSP_HOST}: asked by svchost.exe; which program had it look "
                "the name up cannot be known"
            ],
        ),
        (
            "a service in a program of another name has an unknown caller too",
            "cannot be known" in asked_by(with_(queries=[Query(7, "a.example")], services={7: "Spooler"}), "a.example"),
        ),
        (
            "the proxy's own lookup is not named beside another's",
            asked_by(with_(queries=[Query(1, "a.example"), Query(7, "a.example")], programs=seen), "a.example")
            == ": asked by other.exe",
        ),
        ("the services are read", read_services(listed) == {5: "CryptSvc,Dnscache"}),
        (
            "a run that asks past the proxy is red",
            shows_the_check(leaks(with_(queries=[Query(10, OCSP_HOST)]), proxy, set(CERT_HOSTS), {})),
        ),
        ("one that does not is not", not shows_the_check(leaks(clean, proxy, set(CERT_HOSTS), {}))),
        (
            "a lookup by a service is not the program's",
            not shows_the_check(leaks(with_(queries=[Query(5, OCSP_HOST)]), proxy, set(CERT_HOSTS), {})),
        ),
        (
            "a program that connects elsewhere on this computer only",
            len(leaks(with_(connections=[Connection(10, PROGRAM, True, 6, "127.0.0.1", 9)]), proxy, set(), {})) == 1,
        ),
        (
            "a control that shows it all passes",
            control_failures(with_(queries=everything, packets=looked), "page") == [],
        ),
        ("a silent control fails", len(control_failures(clean, "page")) == len(everything) + 1),
        ("a proxy that was asked for every row", proxy_failures(reached) == []),
        ("a row that did not reach the proxy", len(proxy_failures(reached - {"style.invalid"})) == 1),
        ("a download that did not reach the proxy", len(proxy_failures(reached - {DOWNLOAD_HOST})) == 1),
        ("the media rows need not reach the proxy", proxy_failures(reached - media) == []),
        ("and may", proxy_failures(reached | media) == []),
        (
            "the control need not look them up",
            control_failures(with_(queries=[q for q in everything if q.name not in media], packets=looked), "page")
            == [],
        ),
        (
            "a control of the HTTPS page",
            control_failures(
                with_(connections=[direct], queries=[Query(10, OCSP_HOST)], packets=opened, searchers={PROGRAM}),
                "https",
            )
            == [],
        ),
        ("a silent control of the HTTPS page fails", len(control_failures(clean, "https")) == 4),
        ("the calls that a client began are read", read_calls(header + called) == ([(10, SEARCH_SERVICE)], 2)),
        ("a trace that does not say what it lost", read_calls(called)[1] is None),
        ("a search for a proxy by Windows itself passes", search_passes()),
        ("one beside a program of the runner too", search_passes(searchers={"waappagent.exe"})),
        ("one that the program asked for is a leak", not search_passes(searchers={PROGRAM})),
        (
            "also without a lookup",
            leaks(with_(searchers={PROGRAM}), proxy, set(), {}) == ["the program had Windows search for a proxy"],
        ),
        ("one that a service asked for stays", not search_passes(searchers={"svchost.exe"})),
        ("one that a program not seen asked for stays", not search_passes(searchers={"process 99, not seen"})),
        ("one in a trace that lost events stays", of_windows_with() and not of_windows_with(calls_lost=1)),
        ("one in a trace that does not say so stays", not of_windows_with(calls_lost=None)),
        ("one in a trace without the program stays", not of_windows_with(program_calls=0)),
        (
            "a trace that lost events fails the run without a lookup",
            leaks(with_(calls_lost=1), proxy, set(), {}) == ["events that the trace of calls lost: 1"],
        ),
        (
            "one that does not say so too",
            leaks(with_(calls_lost=None), proxy, set(), {})
            == ["the trace of calls does not say how many events it lost"],
        ),
        (
            "one without a call of the program too",
            leaks(with_(program_calls=0), proxy, set(), {}) == ["the trace of calls holds no call of the program"],
        ),
        ("each name of a search is one finding", len(unnamed(with_(**searched), {})) == 2),
        ("a search that the log names exactly passes", search_passes(**exact)),
        ("but not if a service asked for it", not search_passes(**exact, searchers={"svchost.exe"})),
        ("a search in the log only passes", search_passes(**log_only)),
        ("but not if a service asked for that", not search_passes(**log_only, searchers={"svchost.exe"})),
        ("a search that another run names for the runner stays", "wpad" not in excused(asking(6, "wpad"))),
        ("one that no log names stays", not search_passes(queries=[])),
        ("one that the proxy looked up stays", not search_passes(queries=[Query(1, "wpad")])),
        ("a host of the pages with that name stays", not looking_up("wpad.site.example")),
        ("a test name with it stays", not looking_up("wpad.invalid")),
        ("another name stays", not looking_up("wpadx.example")),
        (
            "a control of the file, looked up by the system",
            control_failures(with_(queries=[Query(4, FILE_HOST)]), "file") == [],
        ),
        (
            "or seen in the capture only",
            control_failures(with_(packets=[Packet(17, "192.0.2.53", 53, FILE_HOST, False)]), "file") == [],
        ),
        ("a silent control of the file fails", len(control_failures(clean, "file")) == 1),
        (
            "the file's computer looked up with a proxy",
            len(leaks(with_(queries=[Query(4, FILE_HOST)]), proxy, set(), {})) == 1,
        ),
        (
            "file sharing in the firewall's log",
            len(leaks(with_(connections=[Connection(4, "system", True, 6, "192.0.2.7", 445)]), proxy, set(), {})) == 1,
        ),
        (
            "file sharing in the capture",
            "a connection of file sharing was opened to 192.0.2.7 port 139"
            in leaks(with_(packets=[Packet(6, "192.0.2.7", 139, "", True)]), proxy, set(), {}),
        ),
        (
            "what another run names for a program of the runner passes",
            leaks(with_(packets=agents), proxy, set(), excused(elsewhere)) == [],
        ),
        (
            "and is shown with the program and the run",
            [line.split("; ")[1] for line in passed(with_(packets=agents), excused(elsewhere))]
            == ["named for hosted-compute-agent in http-page"] * 2,
        ),
        (
            "each program of the runner counts",
            all(
                connecting(name)
                for name in ("hosted-compute-agent", "windowsazureguestagent.exe", "waappagent.exe", "provjobd.exe1234")
            ),
        ),
        ("svchost does not", not connecting("svchost.exe") and "a.example" not in excused(asking(5, "a.example"))),
        ("nor the system", not connecting("system") and "a.example" not in excused(asking(4, "a.example"))),
        ("nor a connection without a program's name", not connecting("")),
        ("nor another program", not connecting("other.exe") and "a.example" not in excused(asking(7, "a.example"))),
        ("an inbound connection stays", not connecting("hosted-compute-agent", outbound=False)),
        ("UDP to port 443 stays", not connecting("hosted-compute-agent", protocol=17)),
        ("port 445 stays", not connecting("hosted-compute-agent", port=445)),
        ("port 139 stays", not connecting("hosted-compute-agent", port=139)),
        (
            "another port of the same address stays",
            len(unnamed(with_(packets=[Packet(6, "192.0.2.7", 8443, "", True)]), excused(elsewhere))) == 1,
        ),
        (
            "what a run gives the browser only stays",
            len(
                unnamed(
                    with_(packets=agents), excused(with_(connections=[direct], queries=[Query(10, "agent.example")]))
                )
            )
            == 2,
        ),
        ("what no run names stays", len(unnamed(with_(packets=agents), excused(clean))) == 2),
        (
            "a name of the pages stays",
            "a.example.lan" not in excused(asking(6, "a.example.lan"), pages=frozenset({"a.example"})),
        ),
        ("a test name stays", "ws.invalid" not in excused(asking(6, "ws.invalid"))),
        (
            "a name the browser asked for stays",
            "a.example" not in excused(asking(6, "a.example"), asking(10, "a.example")),
        ),
        (
            "a name the proxy asked for stays",
            "a.example" not in excused(asking(6, "a.example"), asking(1, "a.example")),
        ),
        ("a name of a process never seen stays", "a.example" not in excused(asking(99, "a.example"))),
        (
            "an address the browser used stays",
            (6, "192.0.2.7", 443) not in excused(elsewhere, with_(connections=[direct])),
        ),
        (
            "an address the proxy used stays",
            (6, "192.0.2.7", 443)
            not in excused(elsewhere, with_(connections=[Connection(1, "python.exe", True, 6, "192.0.2.7", 80)])),
        ),
    ]

    def netbios(name: str) -> str:
        raw = name.upper().ljust(15).encode() + b"\x1c"
        return "".join(chr(ord("a") + half) for byte in raw for half in (byte >> 4, byte & 15))

    def form(logged: str, captured: str, port: int) -> Record:
        return with_(
            queries=[Query(7, logged)],
            packets=[Packet(17, "192.0.2.53", port, captured, False)],
            programs=seen,
            suffixes={"corp.example", "second.example"},
        )

    def run_passes(captured: str, port: int) -> bool:
        record = form("host", captured, port)
        return leaks(record, proxy, set(), of_logged(record, [], set())) == []

    def form_passes(logged: str, captured: str, port: int = 53, pages: tuple[str, ...] = (), asker: int = 0) -> bool:
        """Whether `captured` counts as logged in a run whose log holds `logged`. `asker` is a process that asked for
        `logged` too in another run."""
        runs = [("control-page", asking(asker, logged), seen)] if asker else []
        return captured in of_logged(form(logged, captured, port), runs, set(pages))

    def suffix_passes(logged: str, **more) -> bool:
        return form_passes(logged, f"{logged}.corp.example", **more)

    def netbios_passes(logged: str, **more) -> bool:
        return form_passes(logged, netbios(logged), 137, **more)

    def shown(captured: str, port: int) -> list[str]:
        record = with_(
            queries=[Query(7, "host")],
            packets=[Packet(17, "192.0.2.53", port, captured, False)],
            programs=seen,
            suffixes={"second.example"},
        )
        return passed(record, of_logged(record, [], set()))

    checks += [
        ("a NetBIOS name is read", netbios_name("fcffeoeoeffcfgendefhfhecfdcacabm") == "runnervm4wwbs"),
        ("another name of 32 letters is not one", netbios_name("q" * 32) == "" and netbios_name("abc") == ""),
        (
            "the suffixes are read",
            read_suffixes("Corp.Example.\r\n\r\n  two.example \r\n") == {"corp.example", "two.example"},
        ),
        ("a logged name with a suffix of the computer passes", suffix_passes("_ldap._tcp.host")),
        ("a run with it passes", run_passes("host.second.example", 53)),
        ("and one with the NetBIOS form", run_passes(netbios("host"), 137)),
        ("with each of them", form_passes("host", "host.second.example")),
        ("not with another", not form_passes("host", "host.other.example")),
        ("not a name that only starts like it", not form_passes("host", "other.second.example")),
        ("the NetBIOS form of a logged name passes", netbios_passes("host")),
        ("not that of another", not form_passes("host", netbios("other"), 137)),
        ("nor on another port", not form_passes("host", netbios("host"), 53)),
        (
            "the report says which has the suffix and who asked",
            shown("host.second.example", 53)
            == [
                "no log names who asked for host.second.example; named for host, with the suffix second.example behind it: asked by other.exe"
            ],
        ),
        (
            "and which is in NetBIOS form",
            shown(netbios("host"), 137)
            == [
                f"no log names who asked for {netbios('host')}; named for host in its NetBIOS form: asked by other.exe"
            ],
        ),
        ("a name of the browser with a suffix stays", not suffix_passes("a.example", asker=10)),
        ("and as NetBIOS name", not netbios_passes("host", asker=10)),
        ("one of the proxy too", not suffix_passes("a.example", asker=1)),
        ("one of another program in another run does not", suffix_passes("a.example", asker=7)),
        (
            "a name that the browser asked for with the suffix stays",
            "host.second.example"
            not in of_logged(
                with_(
                    queries=[Query(7, "host")],
                    packets=[Packet(17, "::1", 53, "host.second.example", False)],
                    suffixes={"second.example"},
                ),
                [("control-page", asking(10, "host.second.example"), seen)],
                set(),
            ),
        ),
        ("a name of the pages with a suffix stays", not suffix_passes("a.example", pages=("a.example",))),
        ("and as NetBIOS name", not netbios_passes("host", pages=("host",))),
        ("the first label of one stays as NetBIOS name", not netbios_passes("host", pages=("host.example",))),
        ("a test name with a suffix stays", not suffix_passes("ws.invalid")),
        ("and as NetBIOS name", not netbios_passes("ws.invalid")),
        ("wpad with a suffix stays", not suffix_passes("wpad")),
        ("and as NetBIOS name", not netbios_passes("wpad")),
    ]
    failures = [name for name, ok in checks if not ok]
    for failure in failures:
        print(f"self-test failed: {failure}", file=sys.stderr)
    return 1 if failures else 0


def main() -> int:
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    if len(sys.argv) != 3 or sys.platform != "win32":
        print(__doc__, file=sys.stderr)
        return 2
    os.makedirs(sys.argv[2], exist_ok=True)
    return measure(os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]))


if __name__ == "__main__":
    # The threads of the proxy must not keep the process alive.
    threading.excepthook = lambda _: None
    sys.exit(main())
