#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Job for issue #2015: why the profiled visits' stacks of the program were empty. One visit on Boa."""

import importlib.util
import os
import re
import subprocess
from collections import Counter
from pathlib import Path

spec = importlib.util.spec_from_file_location("menu", Path("etc/job/menu-profile.py").resolve())
assert spec and spec.loader
menu = importlib.util.module_from_spec(spec)
spec.loader.exec_module(menu)
say = menu.say


def block(title: str, text: str) -> None:
    say(f"\n### {title}\n```\n{text.rstrip()}\n```")


def main() -> None:
    menu.sh("sudo", "apt-get", "update", "-qq")
    menu.sh("sudo", "apt-get", "install", "-y", "-qq", "linux-tools-common", f"linux-tools-{os.uname().release}")
    menu.sh("sudo", "sysctl", "-q", "kernel.perf_event_paranoid=-1", "kernel.kptr_restrict=0")
    (menu.root / "bin").mkdir(parents=True, exist_ok=True)
    with open("docs/measurements/compatibility-target-sites.csv", newline="", encoding="utf-8") as handle:
        url = next(f"https://{row['site']}/" for row in menu.csv.DictReader(handle)
                   if int(row["position"]) == menu.POSITION)  # fmt: skip
    program = menu.fetch("boa")
    data = menu.root / "boa.data"
    text, ended = menu.visit(program, url, data)
    say(f"visit: {ended}, {menu.figures(text)}")
    block("perf record said", "\n".join(line for line in text.splitlines() if "perf" in line or "ost " in line)[-3000:])

    command = ["perf", "script", "-i", str(data), "--no-inline", "-F", "comm,tid,time,ip,sym,dso"]
    done = subprocess.run(command, capture_output=True, text=True, errors="replace", check=False)
    block("perf script said", done.stderr[:3000])
    # A sample is a header line, its frames on indented lines, and an empty line.
    samples = [part.split("\n") for part in done.stdout.split("\n\n") if part.lstrip().startswith("Script#")]
    depth = Counter(min(len(part) - 1, 20) for part in samples)
    say(f"\n{len(samples)} samples of script threads; frames of a sample: {sorted(depth.items())}")
    # Addresses and symbol names only; no paths.
    short = lambda line: re.sub(r"\(/[^)]*/", "(", line)[:220]  # noqa: E731
    for number, part in enumerate(samples[2000:2012]):
        block(f"sample {2000 + number}", "\n".join(short(line) for line in part[:25]))
    frames = Counter(short(line.strip().split(" ", 1)[-1]) for part in samples for line in part[1:2])
    block("innermost frames", "\n".join(f"{n:6d} {name}" for name, n in frames.most_common(40)))

    command = ["perf", "report", "-i", str(data), "--no-inline", "--no-children", "-g", "none",
               "--sort", "dso,sym", "--percent-limit", "0.7", "--stdio"]  # fmt: skip
    done = subprocess.run(command, capture_output=True, text=True, errors="replace", check=False)
    block("perf report said", done.stderr[:3000])
    block("perf report, all threads", "\n".join(line[:220] for line in done.stdout.splitlines()[:70]))
    data.unlink()


if __name__ == "__main__":
    main()
