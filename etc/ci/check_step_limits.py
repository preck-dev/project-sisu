# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Checks that every step of the workflows that runs tests has a `timeout-minutes` of its own (issue #1613,
docs/checks/workflows.md).

Usage: python3 etc/ci/check_step_limits.py [--self-test] [root of the checkout]

A step runs tests when its `run:` holds one of the words of TESTS. The workflows are read as text. A step that
has such a word and needs no limit is named in WITHOUT, with the reason.

`--self-test` takes the limit out of each such step in turn, adds a step without one, and fails unless the check
fails each time.
"""

import glob
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from check_build_cache import steps_of  # noqa: E402  # pyrefly: ignore

DEFAULT_ROOT = os.path.dirname(os.path.dirname(HERE))

TESTS = re.compile(
    r"cargo\s+(\+\S+\s+)?(test|nextest)\b|\bmach(\.bat)?\s+(test-(?!tidy)|smoketest)|--self-test|\bunittest\b"
    r"|\btest_\w+\.py\b|--check\b|\bcheck[-_][\w-]+\.(py|sh|ps1)\b|\brun\.py\b|\bboa_wpt\.py\b|\bsmoke"
    # The program itself, run by a step.
    r"|--screenshot\b|\buia-dump\b|\bhang_stacks\.ps1\b|\bstart_loop\.ps1\b"
)
LIMIT = re.compile(r"^        timeout-minutes:[ \t]*[^\s#].*\n?", re.M)

# (workflow, step): why it has no limit of its own.
WITHOUT: dict[tuple[str, str], str] = {
    ("build-windows.yml", "Watch for a preck-shell that hangs (etc\\ci\\hang_stacks.ps1)"): "starts a watcher and ends",
    ("clippy.yml", "Check of servoshell on Boa (cargo check)"): "a build; the self-test before it takes seconds",
    ("release-build.yml", "Compare the tag with the version of the program"): "reads files, seconds",
    (
        "release-build.yml",
        r"No legal text is still to be written (etc\ci\check_legal_texts.py)",
    ): "reads files, seconds",
    ("style.yml", "Direct use of the JavaScript engine (etc/ci/check_engine_calls.py)"): "reads files, seconds",
}


def runs_tests(step: str) -> bool:
    code = "\n".join(line for line in step.split("\n") if not line.lstrip().startswith("#"))
    run = re.search(r"^(      - |        )run:(.*)", code, re.M | re.S)
    return bool(run and TESTS.search(run.group(2)))


def check(files: dict[str, str], without: dict[tuple[str, str], str]) -> list[str]:
    problems = []
    unused = set(without)
    for name, text in sorted(files.items()):
        for step, body in steps_of_every_job(text):
            if not runs_tests(body) or LIMIT.search(body):
                continue
            if (name, step) in without:
                unused.discard((name, step))
            else:
                problems.append(f"{name}: the step `{step}` runs tests and has no `timeout-minutes`")
    problems += [f"WITHOUT names `{step}` of {name}, which needs no entry" for name, step in sorted(unused)]
    return problems


def steps_of_every_job(text: str) -> list[tuple[str, str]]:
    """`steps_of` stops at a line that is not indented, so a comment at the margin would hide what follows it."""
    return steps_of("\n".join(line for line in text.split("\n") if not line.startswith("#")))


def self_test(files: dict[str, str]) -> list[str]:
    """Break the workflows in memory; each change must be found. Returns what was not."""
    missed = []
    count = 0
    for name, text in sorted(files.items()):
        text = "\n".join(line for line in text.split("\n") if not line.startswith("#"))
        for step, body in steps_of(text):
            if (name, step) in WITHOUT or not runs_tests(body) or not LIMIT.search(body):
                continue
            count += 1
            if not check({**files, name: text.replace(body, LIMIT.sub("", body), 1)}, WITHOUT):
                missed.append(f"{name}: the limit of `{step}` was taken out and the check did not fail")
    if not count:
        missed.append("no step that runs tests was found")
    added = "jobs:\n  x:\n    steps:\n      - name: new\n        run: cargo test -p x\n"
    if not check({**files, "new.yml": added}, WITHOUT):
        missed.append("a new step without a limit: the check did not fail")
    if not check(files, {**WITHOUT, ("style.yml", "gone"): "no such step"}):
        missed.append("an entry of WITHOUT for no step: the check did not fail")
    if not missed:
        print(f"self-test: the check fails without the limit of each of {count} steps, and for the other changes")
    return missed


def main() -> int:
    arguments = [a for a in sys.argv[1:] if a != "--self-test"]
    root = arguments[0] if arguments else DEFAULT_ROOT
    files = {}
    for path in glob.glob(os.path.join(root, ".github", "workflows", "*.yml")):
        with open(path, encoding="utf-8") as file:
            files[os.path.basename(path)] = file.read()
    problems = check(files, WITHOUT)
    if not problems and "--self-test" in sys.argv:
        problems = self_test(files)
    if problems:
        print("\n".join(problems))
        return 1
    print("Every step that runs tests has a limit of its own.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
