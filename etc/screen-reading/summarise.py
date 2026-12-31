# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Says what the screen showed, from the output of read-screen.ps1."""

import argparse
import collections
import sys

# With a larger share of the screen's pictures not read, the reader cannot say what the screen left
# out.
MOST_MISSED = 0.05


def field(head: str, name: str) -> str:
    """The value of `name=value` before the samples of a line, or "" without it."""
    return next((part[len(name) + 1 :] for part in head.split() if part.startswith(name + "=")), "")


def figures(line: str, hz: float = 60) -> dict:
    """The figures of one `<label> ... SEEN ms:value ...` line. `hz` is the screen's rate, for a
    line that does not say it."""
    head, _, rest = line.partition(" SEEN ")
    samples = [(float(at), int(value)) for at, value in (part.split(":") for part in rest.split())]
    # -1: the box was not found in that picture.
    samples = [sample for sample in samples if sample[1] >= 0]
    # How long the screen was read. The times of the samples count from the start of the reading.
    read = float(field(head, "read") or 0)
    if not samples or (not read and len(samples) < 2):
        # The window was covered or the row holds no box: there is no figure to give.
        return {"label": head.split()[0], "seconds": 0}
    # The pictures that the screen got and the reader did not.
    missed = int(field(head, "missed") or 0)
    # A line without `read=` says nothing of the time before its first and after its last picture.
    start, end = (0.0, read) if read else (samples[0][0], samples[-1][0])
    seconds = (end - start) / 1000
    hz = float(field(head, "hz") or hz)
    period = 1000 / hz
    steps = collections.Counter(abs(b[1] - a[1]) for a, b in zip(samples, samples[1:]))
    times = [start] + [at for at, _ in samples] + [end]
    gaps = [(a, b) for a, b in zip(times, times[1:]) if b - a > 1.5 * period]
    # A second is clean when the screen got every picture in it, each with something new.
    spoiled = set()
    for a, b in gaps:
        # From the first picture that was due and did not come to the last one. The times in a
        # line are rounded, hence the millisecond.
        first = a + period
        last = max(first, b - period)
        spoiled.update(range(int((first - start + 1) // 1000), int((last - start + 1) // 1000) + 1))
    for a, b in zip(samples, samples[1:]):
        if a[1] == b[1]:
            spoiled.add(int((b[0] - start) // 1000))
    whole = int(seconds)
    return {
        "label": head.split()[0],
        "late": len(gaps),
        "longest": max(b - a for a, b in zip(times, times[1:])),
        "clean": whole - sum(0 <= second < whole for second in spoiled),
        "whole": whole,
        "seconds": seconds,
        "hz": hz,
        "to_the_end": bool(read),
        "pictures": (len(samples) - 1 + missed) / seconds,
        # The share of the screen's pictures that the reader did not get.
        "missed": missed / max(1, len(samples) - 1 + missed),
        "new": (len(samples) - 1 - steps[0]) / seconds,
        "steps": dict(sorted(steps.items())),
    }


def lines(path: str) -> list[str]:
    """The lines of a log. `>` of Windows PowerShell 5.1 writes UTF-16 with a byte order mark."""
    with open(path, "rb") as log:
        data = log.read()
    encoding = "utf-16" if data.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8-sig"
    return data.decode(encoding, errors="replace").splitlines()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hz", type=float, default=60, help="the screen's rate, for a log that does not say it (60)")
    parser.add_argument("logs", nargs="+")
    arguments = parser.parse_args()
    failed = False
    for path in arguments.logs:
        seen = False
        for line in lines(path):
            if " SEEN " in line:
                seen = True
                f = figures(line, arguments.hz)
                if not f["seconds"]:
                    print(f"{f['label']}: no figure, the box was not seen or the screen got no picture")
                    continue
                missed = line.partition(" missed=")[2].split(" ")[0]
                print(
                    f"{f['label']}: {f['new']:.1f} new a second, {f['pictures']:.1f} pictures "
                    f"of the screen a second, {f['seconds']:.1f} s read at {f['hz']:g} Hz, missed {missed}, "
                    f"steps {f['steps']}"
                )
                print(
                    f"    left out: {f['late']} gaps (longest {f['longest']:.0f} ms), "
                    f"{f['steps'].get(0, 0)} pictures with nothing new; "
                    f"{f['clean']} of {f['whole']} seconds without either"
                )
                if f["missed"] > MOST_MISSED:
                    print(
                        f"    the reader did not get {f['missed']:.0%} of the screen's pictures: "
                        "\"new\" is at least this, and the gaps say nothing"
                    )
                if not f["to_the_end"]:
                    print("    this log does not say how long the screen was read: first to last picture only")
            elif "pictures of the page" in line:
                print("   ", line.strip())
        if not seen:
            print(f"{path}: no SEEN line, this is not the output of read-screen.ps1", file=sys.stderr)
            failed = True
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    main()
