#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The step of build-windows.yml that reads the window through UI Automation, on the program of a release zip
(issue #1751): `uia_from_zip.py PROGRAM`. The step's own text, with only the program changed. Not for merging."""

import os
import pathlib
import subprocess
import sys

NAME = "      - name: Read the window through UI Automation (uia-dump)"
lines = pathlib.Path(".github/workflows/build-windows.yml").read_text(encoding="utf-8").splitlines()
start = lines.index(NAME)
run = next(at for at in range(start, len(lines)) if lines[at] == "        run: |")
body = []
for line in lines[run + 1 :]:
    if line.strip() and not line.startswith(" " * 10):
        break
    body.append(line[10:])
text = "\n".join(body)
for old, new in (
    ('"$PWD\\target\\debug\\preck-shell.exe"', "$env:ZIP_PROGRAM"),
    ("& target\\debug\\preck-shell.exe ", "& $env:ZIP_PROGRAM "),
):
    if text.count(old) != 1:
        raise SystemExit(f"{text.count(old)} times in the step: {old}")
    text = text.replace(old, new)
if "target\\debug\\preck-shell.exe" in text or "${{" in text:
    raise SystemExit("the step names something that is not there")
script = pathlib.Path(os.environ["RUNNER_TEMP"]) / "uia-step.ps1"
script.write_text(
    "$ErrorActionPreference = 'stop'\n"
    + text
    + "\nif ((Test-Path -LiteralPath variable:\\LASTEXITCODE)) { exit $LASTEXITCODE }\n",
    encoding="utf-8-sig",
)
if "--only-write" in sys.argv:
    sys.exit(0)
environment = {**os.environ, "ZIP_PROGRAM": str(pathlib.Path(sys.argv[1]).resolve()), "PRECK_PRINT_LOAD_ERRORS": "1"}
sys.exit(subprocess.run(["pwsh", "-NoProfile", "-File", str(script)], env=environment).returncode)
