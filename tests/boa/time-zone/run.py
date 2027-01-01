# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Fails unless `Date` and `Intl` of a page and of its worker show the system's time zone (issue #1932), and unless
`document.lastModified` and `navigator.language` are as the first process has them (issue #1976).

    python3 tests/boa/time-zone/run.py target/debug/servoshell [--system-zone NAME | --rule] [--no-zone-files]

The page runs on either engine, in one process, in content processes and in locked-down content processes. The zone
is `Europe/Stockholm` by the variable `TZ`, or, with `--system-zone`, the one that the system is set to (which must
have the rules of Central European Time). `--no-zone-files` points `TZDIR` at nothing: the offsets must then come
from the data in the program. `--rule`, for the Boa build only, sets `TZ` to a rule of POSIX, which names no zone:
`Date` and `Intl` must then both be in UTC.

A locked-down content process of the Boa build is also to ask for no file of the zone. On Linux, with debug
assertions, `PRECK_LOCKDOWN_LOG=files` writes down each file that such a process opens and may not read, and a line
about a file of the zone fails the check. The SpiderMonkey build may read them, so it writes none.
"""

import argparse
import http.server
import json
import os
import subprocess
import sys
import tempfile
import threading
import urllib.parse

TIMEOUT = 120

CHECKS = """
const january = new Date(Date.UTC(2026, 0, 15, 12));
const july = new Date(Date.UTC(2026, 6, 15, 12));
const inZone = date => date.toLocaleString("en-US", { timeZone: ZONE });
const seen = {
    zone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    offsets: [january.getTimezoneOffset(), july.getTimezoneOffset()],
    january: january.toString(),
    july: july.toString(),
    localeJanuary: january.toLocaleString(),
    localeJuly: july.toLocaleString(),
    namedJanuary: inZone(january),
    // The clock skips 02:00 to 03:00 on 29 March and shows 02:00 to 03:00 twice on 25 October.
    before: new Date(2026, 2, 29, 1, 30).getTime() - Date.UTC(2026, 2, 29, 0, 30),
    skipped: new Date(2026, 2, 29, 2, 30).getTime() - Date.UTC(2026, 2, 29, 1, 30),
    twice: new Date(2026, 9, 25, 2, 30).getTime() - Date.UTC(2026, 9, 25, 0, 30),
};
"""

PAGE = """<!doctype html>
<title>Time zone</title>
<script>
const ZONE = "@ZONE@";
@CHECKS@
const worker = new Worker("/worker.js");
worker.onmessage = event => fetch("/seen?" + encodeURIComponent(JSON.stringify(
    { page: seen, worker: event.data, document: [document.lastModified, navigator.language] })));
</script>
"""


def expected(zone: str) -> dict[str, object]:
    if zone == "UTC":
        return {
            "zone": zone,
            "offsets": [0, 0],
            "january": "Thu Jan 15 2026 12:00:00 GMT+0000 (Coordinated Universal Time)",
            "july": "Wed Jul 15 2026 12:00:00 GMT+0000 (Coordinated Universal Time)",
            "localeJanuary": "1/15/2026, 12:00:00 PM",
            "localeJuly": "7/15/2026, 12:00:00 PM",
            "namedJanuary": "1/15/2026, 12:00:00 PM",
            "before": 3_600_000,
            "skipped": 3_600_000,
            "twice": 7_200_000,
        }
    return {
        "zone": zone,
        "offsets": [-60, -120],
        "january": "Thu Jan 15 2026 13:00:00 GMT+0100 (Central European Standard Time)",
        "july": "Wed Jul 15 2026 14:00:00 GMT+0200 (Central European Summer Time)",
        "localeJanuary": "1/15/2026, 1:00:00 PM",
        "localeJuly": "7/15/2026, 2:00:00 PM",
        "namedJanuary": "1/15/2026, 1:00:00 PM",
        "before": 0,
        "skipped": 0,
        "twice": 0,
    }


def run(program: str, options: list[str], zone: str, environment: dict[str, str], languages: set[str]) -> list[str]:
    """Loads the page once, and once more without a language of the preferences, and gives what is wrong."""
    heard = threading.Event()
    seen: dict[str, dict[str, object]] = {}
    page = PAGE.replace("@CHECKS@", CHECKS).replace("@ZONE@", zone)
    worker = f'const ZONE = "{zone}";\n{CHECKS}\npostMessage(seen);'

    class Server(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            path, _, query = self.path.partition("?")
            body, kind = "", "text/plain"
            if path == "/":
                body, kind = page, "text/html"
            elif path == "/worker.js":
                body, kind = worker, "text/javascript"
            elif path == "/seen":
                seen.update(json.loads(urllib.parse.unquote(query)))
                heard.set()
            data = body.encode()
            self.send_response(200)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(data)))
            if path == "/":
                self.send_header("Last-Modified", "Wed, 15 Jul 2026 12:00:00 GMT")
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, format: str, *args: object) -> None:
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    def load(preferences: list[str], environment: dict[str, str]) -> str | None:
        """Loads the page and gives what the program wrote, or `None` if the page did not answer."""
        heard.clear()
        seen.clear()
        with tempfile.TemporaryFile("w+b") as log:
            servoshell = subprocess.Popen(
                [program, "--headless", *preferences, *options, f"http://127.0.0.1:{server.server_port}/"],
                env=environment,
                stdout=log,
                stderr=subprocess.STDOUT,
            )
            try:
                answered = heard.wait(TIMEOUT)
            finally:
                servoshell.kill()
                servoshell.wait()
            log.seek(0)
            output = log.read().decode(errors="replace")
        if not answered:
            print(output[-4000:])
            return None
        return output

    try:
        output = load(["--pref=intl_locale_override=en-US"], environment)
        if output is None:
            return ["the page did not answer"]
        problems = [
            f"{who}: {key} is {seen[who].get(key)!r}, not {value!r}"
            for who in ("page", "worker")
            for key, value in expected(zone).items()
            if seen[who].get(key) != value
        ]
        modified = "07/15/2026 12:00:00" if zone == "UTC" else "07/15/2026 14:00:00"
        if seen["document"][0] != modified:
            problems.append(f"document.lastModified is {seen['document'][0]!r}, not {modified!r}")
        problems += [
            f"a file of the zone was asked for: {line}"
            for line in output.splitlines()
            if "opened a file that is not listed:" in line
            and any(part in line for part in ("localtime", "zoneinfo", "no-zone-files"))
        ]
        # The system's language, which is the same in every mode. On Linux the system says it in `LC_ALL`.
        if load([], {**environment, "LC_ALL": "de_DE.UTF-8"}) is None:
            return [*problems, "the page did not answer without a language of the preferences"]
        languages.add(seen["document"][1])
        return problems
    finally:
        server.shutdown()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("program")
    parser.add_argument("--system-zone")
    parser.add_argument("--rule", action="store_true")
    parser.add_argument("--no-zone-files", action="store_true")
    arguments = parser.parse_args()

    environment = {**os.environ, "LC_ALL": "en_US.UTF-8", "PRECK_LOCKDOWN_LOG": "files"}
    if arguments.system_zone:
        zone = arguments.system_zone
        environment.pop("TZ", None)
    elif arguments.rule:
        environment["TZ"] = "CET-1CEST,M3.5.0,M10.5.0/3"
        zone = "UTC"
    else:
        zone = environment["TZ"] = "Europe/Stockholm"
    if arguments.no_zone_files:
        environment["TZDIR"] = os.path.join(tempfile.gettempdir(), "no-zone-files-here")

    failed = False
    languages: set[str] = set()
    for options in ([], ["--multiprocess"], ["--multiprocess", "--sandbox"]):
        problems = run(arguments.program, options, zone, environment, languages)
        mode = " ".join(options) or "one process"
        print(f"time zone, {mode}: {'FAIL' if problems else 'PASS'}", flush=True)
        for problem in problems:
            print(f"  {problem}")
        failed = failed or bool(problems)
    # On Linux the system's language is the one of `LC_ALL`; Windows says its own.
    right = languages == {"de-DE"} if sys.platform == "linux" else len(languages) == 1
    print(f"language of the system: {'PASS' if right else 'FAIL'} {sorted(languages)}", flush=True)
    return 1 if failed or not right else 0


if __name__ == "__main__":
    sys.exit(main())
