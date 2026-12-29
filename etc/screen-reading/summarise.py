# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Says what the screen showed, from the output of read-screen.ps1."""

import collections
import sys


def figures(line: str) -> dict:
    """The figures of one `<label> ... SEEN ms:value ...` line."""
    head, _, rest = line.partition(" SEEN ")
    samples = [(float(at), int(value)) for at, value in (part.split(":") for part in rest.split())]
    # -1: the box was not found in that picture.
    samples = [sample for sample in samples if sample[1] >= 0]
    if len(samples) < 2:
        # The window was covered or the row holds no box: there is no figure to give.
        return {"label": head.split()[0], "seconds": 0}
    seconds = (samples[-1][0] - samples[0][0]) / 1000
    steps = collections.Counter(abs(b[1] - a[1]) for a, b in zip(samples, samples[1:]))
    between = [b[0] - a[0] for a, b in zip(samples, samples[1:])]
    # The screen's own time for a picture, from what was seen: most pictures follow in time.
    period = sorted(between)[len(between) // 2]
    # A second is clean when the screen got every picture in it, each with something new.
    spoiled = set()
    for a, b in zip(samples, samples[1:]):
        if b[0] - a[0] > 1.5 * period or a[1] == b[1]:
            spoiled.add(int((b[0] - samples[0][0]) // 1000))
    whole = int(seconds)
    return {
        "label": head.split()[0],
        "late": sum(gap > 1.5 * period for gap in between),
        "longest": max(between),
        "clean": whole - sum(second < whole for second in spoiled),
        "whole": whole,
        "seconds": seconds,
        "pictures": (len(samples) - 1) / seconds,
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
    failed = False
    for path in sys.argv[1:]:
        seen = False
        for line in lines(path):
            if " SEEN " in line:
                seen = True
                f = figures(line)
                if not f["seconds"]:
                    print(f"{f['label']}: no figure, the box was not seen")
                    continue
                missed = line.partition(" missed=")[2].split(" ")[0]
                print(
                    f"{f['label']}: {f['new']:.1f} new a second, {f['pictures']:.1f} pictures "
                    f"of the screen a second, {f['seconds']:.1f} s, missed {missed}, "
                    f"steps {f['steps']}"
                )
                print(
                    f"    left out: {f['late']} gaps (longest {f['longest']:.0f} ms), "
                    f"{f['steps'].get(0, 0)} pictures with nothing new; "
                    f"{f['clean']} of {f['whole']} seconds without either"
                )
            elif "pictures of the page" in line:
                print("   ", line.strip())
        if not seen:
            print(f"{path}: no SEEN line, this is not the output of read-screen.ps1", file=sys.stderr)
            failed = True
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    main()
