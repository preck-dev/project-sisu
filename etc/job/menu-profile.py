#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Job for issue #2015: the page's menu at position 43, ten visits on each build of an earlier run.

Ten visits without a profiler for the figures, then profiled visits in which the presses are told
apart by the script thread's stacks. No probes are set in the program. Keeps numbers and symbol
names only.
"""

import csv
import hashlib
import io
import os
import re
import subprocess
import tarfile
import urllib.request
import zipfile
from collections import Counter
from pathlib import Path

BUILDS = {
    "sm": (17929268997, "0c2f75d5a6e2dd21dd6e21abebb927934d13e068d7ec28c84dca2d57063a5341"),
    "boa": (17931012509, "31a7df4025766ad04c462e8a6a9665ca9b2f58004e01a69eda5621e67d720ab8"),
}
VISITS = 4
PROFILED = {"boa": 3, "sm": 1}
POSITION = 43
HERTZ = 499
EVALUATION = "ScriptThread>::handle_evaluate_javascript"
# A stack with this frame was unwound to its outer end.
THREAD = "ScriptThread>::start"
COLLECT = "boa_gc::Collector>::collect"

root = Path.cwd() / "target" / "menu"
results = Path(os.environ["JOB_RESULTS"])
summary = results / "summary.md"

Sample = tuple[float, list[str]]


def sh(*command: str) -> None:
    subprocess.run(command, check=True)


def say(text: str = "") -> None:
    print(text, flush=True)
    with open(summary, "a", encoding="utf-8") as handle:
        handle.write(text + "\n")


def fetch(engine: str) -> Path:
    artifact, digest = BUILDS[engine]
    url = f"https://nightly.link/preck-dev/project-sisu/actions/artifacts/{artifact}.zip"
    with urllib.request.urlopen(url, timeout=600) as answer:
        archive = zipfile.ZipFile(io.BytesIO(answer.read()))
    packed = archive.read(f"bin-{engine}.tar.xz")
    assert hashlib.sha256(packed).hexdigest() == digest, f"{engine}: another file"
    with tarfile.open(fileobj=io.BytesIO(packed), mode="r:xz") as tar:
        tar.extractall(root / "bin", filter="data")
    return root / "bin" / f"preck-shell-{engine}"


def visit(program: Path, url: str, data: Path | None = None) -> tuple[str, str]:
    """One run of the window on the page: what it printed, and how it ended."""
    env = dict(os.environ, PRECK_SMOOTH_USE_PAGE="1", BOA_GC_LOG="1")
    command = ["xvfb-run", "-a", "-s", "-screen 0 1280x1024x24"]
    if data:
        command += ["perf", "record", "-o", str(data), "-e", f"cpu-clock/freq={HERTZ}/"]
        command += ["--call-graph", "dwarf,32768", "--"]
    command += [str(program), "--check-smooth", url]
    try:
        done = subprocess.run(command, env=env, capture_output=True, timeout=600, check=False)
    except subprocess.TimeoutExpired:
        return "", "no end in 600 s"
    return (done.stdout + done.stderr).decode("utf-8", errors="replace"), f"status {done.returncode}"


def figures(text: str) -> tuple[str, str, str]:
    loaded = re.search(r"the page had loaded after ([\d.]+) ms", text)
    menu = re.search(r"^the page's menu: (\d+) answers, median ([\d.]+) ms, longest ([\d.]+)", text, re.M)
    pauses = [float(ms) for ms in re.findall(r"BOAGC ([\d.]+)", text)]
    return (
        loaded[1] if loaded else "-",
        f"{menu[1]}: {menu[2]} / {menu[3]}" if menu else "none",
        f"{len(pauses)} / {sum(pauses):.0f} / {max(pauses):.0f}" if pauses else "-",
    )


def samples(data: Path) -> list[Sample]:
    """The script threads' samples: when, and the stack from the innermost frame out."""
    command = ["perf", "script", "-i", str(data), "--no-inline", "-F", "comm,tid,time,ip,sym"]
    found: list[Sample] = []
    wanted = False
    with subprocess.Popen(command, stdout=subprocess.PIPE, text=True, errors="replace") as process:
        assert process.stdout
        for line in process.stdout:
            head = re.match(r"^\s*(\S.*?)\s+(\d+)\s+([\d.]+):\s*$", line)
            if head:
                wanted = head[1].startswith("Script#")
                if wanted:
                    found.append((float(head[3]), []))
            elif wanted and line.strip():
                found[-1][1].append(line.strip().split(" ", 1)[-1][:200])
    return demangled(found)


def demangled(found: list[Sample]) -> list[Sample]:
    """The runner's perf leaves Rust's names as they are in the program; c++filt reads them."""
    names = sorted({frame for _, stack in found for frame in stack})
    done = subprocess.run(["c++filt"], input="\n".join(names) + "\n", capture_output=True, text=True, check=True)
    plain = {name: re.sub(r"\[[0-9a-f]+\]", "", out) for name, out in zip(names, done.stdout.split("\n"))}
    return [(at, [plain[frame] for frame in stack]) for at, stack in found]


def has(stack: list[str], name: str) -> bool:
    return any(name in frame for frame in stack)


def evaluations(found: list[Sample]) -> list[list[Sample]]:
    """Runs of samples inside one evaluation. A gap of 12 ms ends one, and so does a sample whose whole
    stack is outside any."""
    out: list[list[Sample]] = []
    running = False
    for at, stack in found:
        if not has(stack, EVALUATION):
            running = running and not has(stack, THREAD)
            continue
        if not running or at - out[-1][-1][0] > 0.012:
            out.append([])
        out[-1].append((at, stack))
        running = True
    return out


def listing(heading: str, counted: Counter[str], of: int, count: int) -> None:
    say(f"{heading}:\n```")
    for name, number in counted.most_common(count):
        say(f"{100 * number / of:5.1f} %  {name}")
    say("```")


def tables(title: str, part: list[list[str]]) -> None:
    if not part:
        return
    collecting = [stack for stack in part if has(stack, COLLECT)]
    whole = sum(has(stack, THREAD) for stack in part)
    say(f"\n#### {title}: {len(part)} samples ({len(part) * 1000 / HERTZ:.0f} ms of the script thread's time), "
        f"{100 * len(collecting) / len(part):.0f} % in Boa's collector, {100 * whole / len(part):.0f} % with a "
        "whole stack\n")  # fmt: skip
    listing("own time", Counter(stack[0] for stack in part if stack), len(part), 25)
    listing("with callees", Counter(frame for stack in part for frame in set(stack)), len(part), 60)
    if not collecting:
        return
    inside: Counter[str] = Counter()
    callers: Counter[str] = Counter()
    for stack in collecting:
        outer = max(index for index, frame in enumerate(stack) if COLLECT in frame)
        inside.update(set(stack[: outer + 1]))
        callers[" <- ".join(frame[:90] for frame in stack[outer + 1 : outer + 8])] += 1
    listing("inside the collector, of its samples", inside, len(collecting), 20)
    listing("who called the collector", callers, len(collecting), 8)


def main() -> None:
    sh("sudo", "apt-get", "update", "-qq")
    sh("sudo", "apt-get", "install", "-y", "-qq", "linux-tools-common", f"linux-tools-{os.uname().release}")
    sh("sudo", "sysctl", "-q", "kernel.perf_event_paranoid=-1", "kernel.kptr_restrict=0")
    (root / "bin").mkdir(parents=True, exist_ok=True)
    with open("docs/measurements/compatibility-target-sites.csv", newline="", encoding="utf-8") as handle:
        url = next(f"https://{row['site']}/" for row in csv.DictReader(handle) if int(row["position"]) == POSITION)
    programs = {engine: fetch(engine) for engine in BUILDS}

    say(f"## The page's menu at position {POSITION}, Linux\n")
    say("| Build | Visit | Loaded ms | Menu answers: median / longest ms | Collections / ms in all / longest "
        "| Panicked | Ended |")  # fmt: skip
    say("| --- | ---: | ---: | --- | --- | --- | --- |")
    for number in range(1, VISITS + 1):
        for engine in ("sm", "boa") if number % 2 else ("boa", "sm"):
            text, ended = visit(programs[engine], url)
            loaded, menu, collections = figures(text)
            say(f"| {engine} | {number} | {loaded} | {menu} | {collections} "
                f"| {'yes' if 'panicked' in text else 'no'} | {ended} |")  # fmt: skip

    for engine, count in PROFILED.items():
        for number in range(1, count + 1):
            data = root / f"{engine}-{number}.data"
            text, ended = visit(programs[engine], url, data)
            loaded, menu, collections = figures(text)
            found = samples(data)
            data.unlink()
            runs = evaluations(found)
            presses = runs[-10:]
            say(f"\n### Profiled, {engine}, visit {number}: {ended}, menu {menu}, collections {collections}")
            inside = sum(has(stack, COLLECT) for _, stack in found)
            say(f"\nThe script threads in all: {len(found)} samples, {100 * inside / max(len(found), 1):.0f} % in Boa's "
                f"collector, {len(runs)} evaluations found.")  # fmt: skip
            tables("The whole visit", [stack for _, stack in found])
            if not presses:
                continue
            say("\nThe last ten evaluations, ms: "
                + ", ".join(f"{(press[-1][0] - press[0][0]) * 1000:.0f}" for press in presses))  # fmt: skip
            say("The gap before each, ms: "
                + ", ".join(f"{(b[0][0] - a[-1][0]) * 1000:.0f}" for a, b in zip(runs[-11:], presses)))  # fmt: skip
            tables("Inside the presses", [stack for press in presses for _, stack in press])
            start, end = presses[0][0][0], presses[-1][-1][0]
            tables(f"Between the presses ({(end - start) * 1000:.0f} ms from the first to the last)",
                   [stack for at, stack in found if start <= at <= end and not has(stack, EVALUATION)])  # fmt: skip


if __name__ == "__main__":
    main()
