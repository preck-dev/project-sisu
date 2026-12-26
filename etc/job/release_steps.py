#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The steps of release-build.yml that make the Windows zip, run as they stand there, without a tag and without a
release (issue #1751). The step that attaches the files gets a stand-in for `gh`, which writes down what it was
asked and answers as GitHub would: nothing is uploaded.

    release_steps.py VERSION RESULTS [--plain]
"""

import os
import pathlib
import shutil
import subprocess
import sys
import time

VERSION, RESULTS = sys.argv[1], pathlib.Path(sys.argv[2])
PLAIN = "--plain" in sys.argv
STEPS = (
    "Compare the tag with the version of the program",
    "No legal text is still to be written",
    "Put the tag into the licence pages",
    "Build the browser window, release mode",
    "Check that preck-shell.exe holds no C zlib",
    "Collect the program and what it needs to run",
    "Make the zip and the SHA-256 file",
    "Unzip it and start the program",
    "Attach the zip and the SHA-256 file to the release",
)
AFTER_BUILD = 4
# What the job by hand sets and the release build does not.
NOT_THERE = (
    "RUSTC_WRAPPER CCACHE RUSTFLAGS PRECK_IPC_ROUTER_PANIC SOURCE_DATE_EPOCH PYTHONHASHSEED CARGO_PROFILE_DEV_DEBUG"
).split()
GH = """import os, pathlib, sys
state = pathlib.Path(os.environ["GH_STAND_IN"])
if sys.argv[1:3] == ["release", "upload"]:
    files = [pathlib.Path(name) for name in sys.argv[4:] if not name.startswith("--") and "/" not in name]
    state.write_text("".join(f"{file.name}\\t{file.stat().st_size}\\tuploaded\\n" for file in files))
elif sys.argv[1:3] == ["release", "view"]:
    print(state.read_text(), end="")
else:
    sys.exit("the stand-in for gh was asked: " + " ".join(sys.argv[1:]))
"""


def text_of(lines: list[str], name: str) -> str:
    """What stands under `run: |` in the first step whose name begins so."""
    start = next(at for at, line in enumerate(lines) if line.startswith(f"      - name: {name}"))
    run = next(at for at in range(start + 1, len(lines)) if lines[at].startswith("        run: |"))
    body = []
    for line in lines[run + 1 :]:
        if line.strip() and not line.startswith(" " * 10):
            break
        body.append(line[10:])
    text = "\n".join(body)
    if "${{" in text or not text.strip():
        raise SystemExit(f"the step {name!r} cannot be run here")
    return text


temp = pathlib.Path(os.environ["RUNNER_TEMP"])
# The next run of these steps, after a failed one, starts from nothing.
for left in ("profile-build", "release-stage", "release-files", "unzipped", "run-from-here"):
    shutil.rmtree(temp / left, ignore_errors=True)
if PLAIN:
    subprocess.run(["git", "checkout", "--", "preck", "resources"], check=True)
tools = pathlib.Path("release-tools/etc/ci")
tools.mkdir(parents=True, exist_ok=True)
for script in ("check_release_version.py", "check_legal_texts.py"):
    shutil.copy(f"etc/ci/{script}", tools / script)

stand_in = temp / "stand-in"
stand_in.mkdir(exist_ok=True)
(stand_in / "gh.py").write_text(GH, encoding="utf-8")
(stand_in / "gh.cmd").write_text(f'@"{sys.executable}" "%~dp0gh.py" %*\n', encoding="utf-8")

environment = {name: value for name, value in os.environ.items() if name not in NOT_THERE}
environment |= {
    "TAG": f"v{VERSION}",
    "VERSION": VERSION,
    "ASSET": f"shell-{VERSION}-windows-x64",
    "PRECK_RELEASE_TAG": f"v{VERSION}",
    "PLAIN": "true" if PLAIN else "",
    "CARGO_INCREMENTAL": "0",
    "GH_STAND_IN": str(temp / "stand-in" / "assets.tsv"),
    "GITHUB_STEP_SUMMARY": str(RESULTS / "step-summary.txt"),
}
lines = pathlib.Path(".github/workflows/release-build.yml").read_text(encoding="utf-8").splitlines()
for number, name in enumerate(STEPS):
    script = temp / f"step-{number}.ps1"
    # GitHub puts these two around a step in PowerShell.
    script.write_text(
        "$ErrorActionPreference = 'stop'\n"
        + text_of(lines, name)
        + "\nif ((Test-Path -LiteralPath variable:\\LASTEXITCODE)) { exit $LASTEXITCODE }\n",
        encoding="utf-8",
    )
    own = dict(environment)
    if number == len(STEPS) - 1:
        own["PATH"] = str(stand_in) + os.pathsep + own["PATH"]
    print(f"== {name}", flush=True)
    start = time.monotonic()
    code = subprocess.run(["pwsh", "-NoProfile", "-File", str(script)], env=own).returncode
    print(f"== {name}: exit code {code}, {(time.monotonic() - start) / 60:.1f} minutes", flush=True)
    if code != 0:
        raise SystemExit(1 if number < AFTER_BUILD else 3)
for file in sorted((temp / "release-files").iterdir()):
    print(f"{file.name}: {file.stat().st_size:,} bytes")
