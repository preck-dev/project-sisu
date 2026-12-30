#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What happens when a build-check picture differs (issue #1169), without a build: a program of a few lines stands in
for servoshell. It tries `check-page.sh same`, and the script of the step of build-linux.yml that renders the pages
on the Boa build."""

import os
import pathlib
import subprocess
import tempfile
import textwrap
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
CHECK = ROOT / "docs/design/boa-swap/pictures/check-page.sh"
WORKFLOW = ROOT / ".github/workflows/build-linux.yml"
COMPARE = ROOT / "etc/ci/compare_build_check.sh"
STEP = "      - name: Build servoshell on Boa (./mach build --features boa), and the build-check page on it\n"

# It writes the same PNG for every page, but another one for the runs whose outputs are named in FAKE_DIFFERS, and
# writes one line for each run into FAKE_RUNS. It says the line that the `ban` mode wants of a content process.
SERVOSHELL = r"""#!/usr/bin/env bash
all="${*}"
while [[ "${1}" != --output ]]; do shift; done
output="${2}"
echo "${output##*/}" >>"${FAKE_RUNS}"
# No run may find what an earlier one stored (issue #1288).
[[ " ${all} " == *" --temporary-storage "* ]] || { echo "a run with the storage of the user" >&2; exit 3; }
echo "[content 7] preck-lockdown: content process 7: open, socket and exec are refused (a test), new machine code is banned"
echo "log of the run that wrote ${output##*/}"
printf '\x89PNG\r\n\x1a\n' >"${output}"
[[ " ${FAKE_DIFFERS:-} " != *" ${output##*/} "* ]] || echo other >>"${output}"
"""


def step_script() -> str:
    """The `run:` block of the step."""
    lines = WORKFLOW.read_text().split(STEP, 1)[1].split("        run: |\n", 1)[1].split("\n")
    block = []
    for line in lines:
        if line and not line.startswith(" " * 10):
            break
        block.append(line)
    return textwrap.dedent("\n".join(block))


class Same(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = pathlib.Path(folder.name)
        self.keep = self.folder / "keep"
        for name in ("a", "b"):
            (self.folder / (name + ".png")).write_bytes(b"picture")
            (self.folder / (name + ".png.log")).write_text(f"log of {name}\n")
        (self.folder / "b.png.server.log").write_text("requests of b\n")

    def same(self):
        return subprocess.run(
            ["bash", str(CHECK), "same", str(self.folder / "a.png"), str(self.folder / "b.png")],
            env={**os.environ, "CHECK_PAGE_KEEP": str(self.keep)},
            capture_output=True,
            text=True,
        )

    def test_the_same_pictures_pass_and_nothing_is_kept(self):
        run = self.same()
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertNotIn("log of a", run.stderr)
        self.assertFalse(self.keep.exists())

    def test_pictures_that_differ_are_kept_and_their_logs_printed(self):
        (self.folder / "b.png").write_bytes(b"another")
        run = self.same()
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertIn("log of a", run.stderr)
        self.assertIn("log of b", run.stderr)
        self.assertEqual(
            sorted(path.name for path in self.keep.iterdir()),
            ["a.png", "a.png.log", "b.png", "b.png.log", "b.png.server.log"],
        )

    def test_a_missing_picture_fails_without_the_logs_again(self):
        (self.folder / "b.png").unlink()
        run = self.same()
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertNotIn("log of b", run.stderr)


class Step(unittest.TestCase):
    def run_step(self, differs: str):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        temp = pathlib.Path(folder.name)
        # The step runs from the root of a checkout; this root has the pages, and a servoshell that stands in.
        root = temp / "root"
        (root / "target/debug").mkdir(parents=True)
        (root / "docs").symlink_to(ROOT / "docs")
        (root / "etc").symlink_to(ROOT / "etc")
        for name, text in (("mach", "#!/bin/sh\n"), ("target/debug/servoshell", SERVOSHELL)):
            (root / name).write_text(text)
            (root / name).chmod(0o755)
        (temp / "memory-used-mib.txt").write_text("1\n")
        run = subprocess.run(
            ["bash", "-c", step_script()],
            cwd=root,
            env={**os.environ, "RUNNER_TEMP": str(temp), "FAKE_RUNS": str(temp / "runs"), "FAKE_DIFFERS": differs},
            capture_output=True,
            text=True,
        )
        kept = temp / "differing-pictures"
        return (
            run,
            (temp / "runs").read_text().split(),
            sorted(path.name for path in kept.iterdir()) if kept.exists() else [],
        )

    def test_it_goes_on_after_a_picture_that_differs_and_fails_at_the_end(self):
        green, all_runs, kept = self.run_step("")
        self.assertEqual(green.returncode, 0, green.stdout + green.stderr)
        self.assertEqual(kept, [])

        # A page whose picture is taken once.
        red, runs, kept = self.run_step("stubs-plain.png")
        self.assertEqual(red.returncode, 1, red.stdout + red.stderr)
        self.assertEqual(runs, all_runs, red.stdout + red.stderr)
        self.assertNotEqual(runs[-1], "stubs-plain.png")
        self.assertIn("log of the run that wrote stubs-plain.png", red.stderr)
        self.assertIn("Failed: check-page.sh same ", red.stdout)
        self.assertEqual(
            [name for name in kept if not name.endswith(".server.log")],
            ["stubs-expected.png", "stubs-expected.png.log", "stubs-plain.png", "stubs-plain.png.log"],
        )


class BothBuilds(unittest.TestCase):
    """compare_build_check.sh, on the pictures of both builds in one folder (issue #2428)."""

    NAMES = ("spidermonkey", "spidermonkey-slots", "boa", "boa-banned", "boa-slots", "boa-slots-banned")

    def compare(self, differs=None, missing=None):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        pictures = pathlib.Path(folder.name)
        for name in self.NAMES:
            if name != missing:
                (pictures / (name + ".png")).write_bytes(b"other" if name == differs else b"picture")
        return subprocess.run(
            ["bash", str(COMPARE), str(pictures)],
            cwd=ROOT,
            env={**os.environ, "CHECK_PAGE_KEEP": str(pictures / "keep")},
            capture_output=True,
            text=True,
        ).returncode

    def test_the_same_pictures_pass(self):
        self.assertEqual(self.compare(), 0)

    def test_each_picture_that_differs_or_is_missing_fails(self):
        for name in self.NAMES:
            with self.subTest(name=name):
                self.assertNotEqual(self.compare(differs=name), 0)
                self.assertNotEqual(self.compare(missing=name), 0)


if __name__ == "__main__":
    unittest.main()
