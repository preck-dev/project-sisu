# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Takes the rule about standard input out, both ways, and sees that the test fails."""

import os
import pathlib
import subprocess

path = pathlib.Path("preck/process/src/media_lockdown.rs")
rule = "0 => pipe && libc::fcntl(0, libc::F_GETFL) & libc::O_ACCMODE == libc::O_WRONLY,"
out = pathlib.Path(os.environ["OUT"])
for name, new in [("standard input is always replaced", "0 => false,"), ("a pipe that is read stays", "0 => pipe,")]:
    text = path.read_text()
    if text.count(rule) != 1:
        line = f"NOT APPLIED: {name}"
    else:
        path.write_text(text.replace(rule, new))
        result = subprocess.run(
            ["timeout", "900", "cargo", "test", "--locked", "-p", "preck-process", "--test", "linux_lockdown", "pipe_of_its_sound"],
            capture_output=True,
            text=True,
        )
        path.write_text(text)
        log = result.stdout + result.stderr
        if result.returncode == 0:
            line = f"SURVIVED: {name}"
        elif "could not compile" in log:
            line = f"DOES NOT COMPILE: {name}"
        else:
            line = f"killed (exit {result.returncode}): {name}"
    print(line, flush=True)
    with (out / "summary.md").open("a") as report:
        report.write(line + "\n")
