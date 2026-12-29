#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Says what fills `target`, and warns when the disk gets full (docs/checks/build-cache.md, "Disk on Linux").

Usage: python3 etc/ci/disk_report.py [--delete-test-programs] [target folder]

It prints the free space, the largest folders, what the files in `debug/deps` are and the largest of them.
With less than LIMIT_GIB free it adds a warning to the run. `--delete-test-programs` then deletes the programs
in `debug/deps`, which are mostly test programs. Cargo links a program again if a later command needs it. The
libraries, the procedural macros (`.so`) and the build scripts (`debug/build`) stay, so nothing is compiled again.
"""

import collections
import os
import shutil
import subprocess
import sys

# At the fullest moment of the part of the unit tests there is to be at least this much (issue #2318), and
# there is far more: a warning says that something has changed for the worse.
LIMIT_GIB = 40
GIB = 1024**3


def size_on_disk(entry: os.DirEntry) -> int:
    return entry.stat(follow_symlinks=False).st_blocks * 512


def kind(entry: os.DirEntry) -> str:
    extension = os.path.splitext(entry.name)[1]
    if extension:
        return extension
    return "programs" if entry.stat(follow_symlinks=False).st_mode & 0o111 else "other"


def free_line() -> float:
    free = shutil.disk_usage(".").free / GIB
    print(f"Free on the disk: {free:.1f} GiB")
    return free


def main(arguments: list[str]) -> int:
    delete = "--delete-test-programs" in arguments
    rest = [a for a in arguments if a != "--delete-test-programs"]
    target = rest[0] if rest else "target"

    free = free_line()
    if free < LIMIT_GIB:
        print(
            f"::warning title=The disk is getting full::{free:.1f} GiB free, less than {LIMIT_GIB}. "
            "See what fills target in the step's log (docs/checks/build-cache.md)."
        )
    if not os.path.isdir(target):
        print(f"There is no folder {target}.")
        return 0

    print(f"The largest folders of {target}:", flush=True)
    listing = subprocess.run(["du", "-k", "--max-depth=2", target], capture_output=True, text=True).stdout
    folders = [line.split("\t", 1) for line in listing.splitlines()]
    for kib, folder in sorted(folders, key=lambda f: int(f[0]), reverse=True)[:12]:
        print(f"  {int(kib) / 1024**2:7.1f} GiB  {folder}")

    deps = os.path.join(target, "debug", "deps")
    if not os.path.isdir(deps):
        return 0
    with os.scandir(deps) as entries:
        files = [e for e in entries if e.is_file(follow_symlinks=False)]
    sizes: collections.Counter = collections.Counter()
    for entry in files:
        sizes[kind(entry)] += size_on_disk(entry)
    print(f"The files of {deps} by kind:")
    for name, size in sizes.most_common(6):
        print(f"  {size / GIB:7.1f} GiB  {name}")
    print(f"The largest files of {deps}:")
    for entry in sorted(files, key=size_on_disk, reverse=True)[:15]:
        print(f"  {size_on_disk(entry) / GIB:7.1f} GiB  {entry.name}")

    if delete:
        programs = [e for e in files if kind(e) == "programs"]
        for entry in programs:
            os.remove(entry.path)
        print(f"Deleted {len(programs)} programs of {deps}.")
        free_line()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
