# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What `mach` hands to Cargo for `--features`, and the test filter of the Boa glue step.

Run by `./mach test-scripts`. Cargo is not run: the call is caught and looked at.
"""

import contextlib
import io
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

from servo import command_base

TOP_DIR = Path(__file__).resolve().parents[2]


def run(command: str, features: list[str], cargo_args: list[str]) -> tuple[list[str] | None, str]:
    """The Cargo command line (None if `mach` ended before it) and what `mach` printed."""
    base = command_base.CommandBase.__new__(command_base.CommandBase)
    base.context = SimpleNamespace(topdir=str(TOP_DIR))
    base.config = {"build": {"debug-assertions": False}}
    base.target = SimpleNamespace(is_cross_build=lambda: False)
    base.features = features
    base.enable_media = False
    output = io.StringIO()
    with mock.patch.object(command_base, "call", return_value=0) as call, contextlib.redirect_stdout(output):
        try:
            base.run_cargo_build_like_command(command, list(cargo_args), env={"RUSTFLAGS": ""})
        except SystemExit as error:
            assert error.code == 1 and not call.called
            return None, output.getvalue()
    return call.call_args.args[0], output.getvalue()


class Features(unittest.TestCase):
    def test_one_package_gets_the_features(self) -> None:
        for command in ("check", "clippy", "fix", "test", "nextest"):
            with self.subTest(command=command):
                line, _ = run(command, ["one", "two"], ["-p", "some-package"])
                assert line is not None
                self.assertEqual(line[line.index("--features") + 1], "one two")

    def test_boa_with_one_package_ends_with_an_error(self) -> None:
        for command, name in (("build", "build"), ("check", "check"), ("clippy", "clippy"), ("fix", "cargo-fix")):
            # After `--` the flag is for clippy or rustc and not for Cargo.
            for cargo_args in (["-p", "some-package"], ["-p", "some-package", "--", "--no-default-features"]):
                with self.subTest(command=command, cargo_args=cargo_args):
                    line, output = run(command, ["boa"], cargo_args)
                    self.assertIsNone(line)
                    self.assertIn(f"./mach {name} -p <package> --no-default-features --features boa", output)

    def test_boa_with_one_package_and_no_default_features_is_passed_on(self) -> None:
        for command in ("build", "check", "clippy", "fix"):
            with self.subTest(command=command):
                line, _ = run(command, ["boa"], ["-p", "some-package", "--no-default-features", "--", "-Dwarnings"])
                assert line is not None
                self.assertEqual(line[line.index("--features") + 1], "boa")

    def test_boa_unit_tests_end_with_an_error(self) -> None:
        for command in ("test", "nextest", "bench", "llvm-cov"):
            with self.subTest(command=command):
                line, output = run(command, ["boa"], ["-p", "some-package"])
                self.assertIsNone(line)
                self.assertIn("does not test the Boa build", output)


class BoaGlueStep(unittest.TestCase):
    def test_the_filter_takes_the_boa_sizes(self) -> None:
        # tests/unit/script/size_of.rs holds sizes for Boa that no other check runs.
        command = "cargo test --locked -p script_tests --no-default-features --features boa,gc-stress"
        workflow = (TOP_DIR / ".github" / "workflows" / "build-linux.yml").read_text(encoding="utf-8")
        lines = [line.strip() for line in workflow.splitlines() if line.strip().startswith(command)]
        self.assertEqual(lines, [f"{command} -- glue:: size_of::"])


def run_tests() -> bool:
    suite = unittest.defaultTestLoader.loadTestsFromModule(__import__(__name__, fromlist=["Features"]))
    return unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful()
