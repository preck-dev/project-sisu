#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""A trial of the release build never reaches a release page (issue #2119, docs/checks.md, "Releases").

Usage: python3 etc/ci/check_release_trial.py [--self-test]

In `.github/workflows/release-build.yml`:

1. A step that runs `gh` for anything but `gh release view` has `if: ${{ !inputs.trial }}`.
2. The token is given only to steps: to such a step, or to one that only reads a release. A step
   that a trial runs and that has the token makes no web request of its own, and every
   `actions/checkout` has `persist-credentials: false`, so that no later step finds the token.
3. The actions are `actions/checkout` and `actions/upload-artifact`, and the second keeps files
   for a trial alone, for a week at most.
4. An engine chosen by hand is taken only by a step that first refuses a run that is no trial.
"""

import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from check_step_limits import steps_of_every_job  # noqa: E402  # pyrefly: ignore

WORKFLOW = os.path.join(os.path.dirname(os.path.dirname(HERE)), ".github", "workflows", "release-build.yml")

TOKEN = re.compile(r"github\.token|GITHUB_TOKEN|GH_TOKEN|secrets\.")
# `gh` as a command: at the start of a line, or after a blank, `=`, `(`, `|`, `;`, `&` or `{`.
GH = re.compile(r"(?:^|[ \t=(|;&{])gh(?:\.exe)?[ \t]+(\S+)(?:[ \t]+(\S+))?", re.M)
# The other ways of PowerShell to call GitHub with the token.
WEB = re.compile(r"(?<![\w-])(?:Invoke-RestMethod|Invoke-WebRequest|irm|iwr|curl(?:\.exe)?)(?![\w-])", re.I)
NO_CREDENTIALS = re.compile(r"^          persist-credentials: false$", re.M)
NOT_A_TRIAL = re.compile(r"^        if: \$\{\{ !inputs\.trial \}\}$", re.M)
A_TRIAL = re.compile(r"^        if: \$\{\{ inputs\.trial \}\}$", re.M)
REFUSAL = "if ($env:TRIAL -ne 'true') { throw "


def code_of(text: str) -> str:
    return "\n".join(line for line in text.split("\n") if not line.lstrip().startswith("#"))


def check(workflow: str) -> list[str]:
    steps = [(name, code_of(body)) for name, body in steps_of_every_job(workflow)]
    if not steps:
        return ["no step could be read"]
    problems = []
    if len(TOKEN.findall(code_of(workflow))) != sum(len(TOKEN.findall(body)) for _, body in steps):
        problems.append("the token is named outside the steps")
    for name, body in steps:
        guarded = bool(NOT_A_TRIAL.search(body))
        commands = GH.findall(body)
        writes = [" ".join(command) for command in commands if command != ("release", "view")]
        if writes and not guarded:
            problems.append(f"`{name}` runs `gh {writes[0]}` and does not have `if: ${{{{ !inputs.trial }}}}`")
        if TOKEN.search(body) and not guarded and not commands:
            problems.append(f"`{name}` has the token, runs in a trial and does not only read a release")
        if TOKEN.search(body) and not guarded and WEB.search(body):
            problems.append(f"`{name}` has the token, runs in a trial and makes a web request")
        uses = re.search(r"^(?:      - |        )uses:\s*([^\s@]+)", body, re.M)
        if uses and uses.group(1) not in ("actions/checkout", "actions/upload-artifact"):
            problems.append(f"`{name}` uses {uses.group(1)}, which this check does not know")
        if uses and uses.group(1) == "actions/checkout" and not NO_CREDENTIALS.search(body):
            problems.append(f"`{name}` must have `persist-credentials: false`")
        if uses and uses.group(1) == "actions/upload-artifact":
            days = re.search(r"^          retention-days: (\d+)$", body, re.M)
            if not A_TRIAL.search(body) or not days or int(days.group(1)) > 7:
                problems.append(f"`{name}` must be for a trial alone, and keep its files for 7 days at most")
        if "inputs.engine }}" in body or "RELEASE_ENGINE=" in body:
            refusal, write = body.find(REFUSAL), body.find("RELEASE_ENGINE=")
            if "TRIAL: ${{ inputs.trial }}" not in body or refusal < 0 or write < refusal:
                problems.append(f"`{name}` takes an engine and does not first refuse a run that is no trial")
    return problems


def self_test(workflow: str) -> list[str]:
    """Break the workflow in memory; each change must be found. Returns what was not."""
    guard = "        if: ${{ !inputs.trial }}\n"
    mutants = {
        "the upload to the release runs in a trial": (guard, ""),
        "the upload to the release runs for a trial alone": (guard, "        if: ${{ inputs.trial }}\n"),
        "a step of a trial writes to a release": (
            "gh release view $env:TAG_GIVEN",
            "gh release upload $env:TAG_GIVEN",
        ),
        "a step of a trial writes to a release after a word": (
            "gh release view $env:TAG_GIVEN",
            "if gh release upload $env:TAG_GIVEN",
        ),
        "a step of a trial calls GitHub itself with the token": (
            "gh release view $env:TAG_GIVEN",
            "Invoke-RestMethod -Method Delete $env:URL\n          gh release view $env:TAG_GIVEN",
        ),
        "a checkout leaves the token behind": ("          persist-credentials: false\n", ""),
        "the token is given to the whole workflow": ("\nenv:\n", "\nenv:\n  GH_TOKEN: ${{ github.token }}\n"),
        "the build has the token": (
            "          PLAIN: ${{ inputs.plain }}\n",
            "          PLAIN: ${{ inputs.plain }}\n          GH_TOKEN: ${{ github.token }}\n",
        ),
        "an action that makes a release": ("actions/upload-artifact@", "example/release@"),
        "the zip is kept for long": ("retention-days: 5", "retention-days: 90"),
        "the zip is kept in every run": (
            "        if: ${{ inputs.trial }}\n        uses: actions/upload-artifact",
            "        uses: actions/upload-artifact",
        ),
        "a release takes a chosen engine": (REFUSAL, "if ($false) { throw "),
    }
    missed = []
    for name, (old, new) in mutants.items():
        if old not in workflow:
            missed.append(f"{name}: the text to change is not in the workflow")
        elif not check(workflow.replace(old, new, 1)):
            missed.append(f"{name}: not found")
    return missed


def main(arguments: list[str]) -> int:
    if arguments not in ([], ["--self-test"]):
        print(__doc__, file=sys.stderr)
        return 2
    with open(WORKFLOW, encoding="utf-8") as file:
        workflow = file.read()
    problems = check(workflow)
    if arguments and not problems:
        problems = self_test(workflow)
    for problem in problems:
        print(f"error: release-build.yml: {problem}.", file=sys.stderr)
    if not problems:
        print("check_release_trial: " + ("self-test passed" if arguments else "a trial reaches no release page"))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
