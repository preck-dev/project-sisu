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
    return {
        "label": head.split()[0],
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
            elif "pictures of the page" in line:
                print("   ", line.strip())
        if not seen:
            print(f"{path}: no SEEN line, this is not the output of read-screen.ps1", file=sys.stderr)
            failed = True
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    main()
