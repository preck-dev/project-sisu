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

from servo import build_commands, command_base

TOP_DIR = Path(__file__).resolve().parents[2]


def run(command: str, features: list[str], cargo_args: list[str], **options: bool) -> tuple[list[str] | None, str]:
    """The Cargo command line (None if `mach` ended before it) and what `mach` printed."""
    base = command_base.CommandBase.__new__(command_base.CommandBase)
    base.context = SimpleNamespace(topdir=str(TOP_DIR))
    keys = ("debug-assertions", "debug-mozjs", "webgl-backtrace", "dom-backtrace")
    base.config = {"build": {key: False for key in keys}}
    base.target = SimpleNamespace(is_cross_build=lambda: False)
    base.features = features
    base.enable_media = False
    base.media_rust = False
    # The real one runs `cargo metadata`. `command_base_tests.py` tests what is made of its answer.
    base.workspace_features = lambda env: {}
    output = io.StringIO()
    with mock.patch.object(command_base, "call", return_value=0) as call, contextlib.redirect_stdout(output):
        try:
            base.run_cargo_build_like_command(command, list(cargo_args), env={"RUSTFLAGS": ""}, **options)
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

    def test_spidermonkey_with_one_package_ends_with_an_error(self) -> None:
        for command, name in (("build", "build"), ("check", "check"), ("clippy", "clippy"), ("fix", "cargo-fix")):
            # After `--` the flag is for clippy or rustc and not for Cargo.
            for cargo_args in (["-p", "some-package"], ["-p", "some-package", "--", "--no-default-features"]):
                with self.subTest(command=command, cargo_args=cargo_args):
                    line, output = run(command, ["spidermonkey"], cargo_args)
                    self.assertIsNone(line)
                    self.assertIn(f"./mach {name} -p <package> --no-default-features --features spidermonkey", output)

    def test_spidermonkey_with_one_package_and_no_default_features_is_passed_on(self) -> None:
        for command in ("build", "check", "clippy", "fix"):
            with self.subTest(command=command):
                line, _ = run(command, ["spidermonkey"], ["-p", "p", "--no-default-features", "--", "-Dwarnings"])
                assert line is not None
                self.assertEqual(line[line.index("--features") + 1], "spidermonkey")

    def test_unit_tests_take_either_engine(self) -> None:
        for features in (["boa"], ["spidermonkey"]):
            for command in ("test", "nextest", "bench", "llvm-cov"):
                with self.subTest(command=command, features=features):
                    line, _ = run(command, features, ["-p", "some-package"])
                    assert line is not None
                    self.assertEqual(line[line.index("--features") + 1], features[0])


class Engine(unittest.TestCase):
    def test_servoshell_is_built_with_the_default_features_on_boa(self) -> None:
        for features in ([], ["boa"]):
            with self.subTest(features=features):
                line, _ = run("check", features, [])
                assert line is not None
                # Without media (`run` turns it off) the groups are named one by one: `default_base` is Boa's.
                self.assertIn("default_base", line[line.index("--features") + 1].split())
                given = line[line.index("--features") + 1].split()
                self.assertEqual({"js_jit", "spidermonkey"} & set(given), set())

    def test_spidermonkey_takes_the_other_default_features_and_the_jit(self) -> None:
        line, _ = run("check", ["spidermonkey"], [])
        assert line is not None
        self.assertIn("--no-default-features", line)
        given = line[line.index("--features") + 1].split()
        self.assertEqual(given[:3], ["spidermonkey", "default_engine", "js_jit"])

    def test_both_engines_end_with_an_error(self) -> None:
        line, output = run("check", ["boa,spidermonkey"], [])
        self.assertIsNone(line)
        self.assertIn("cannot be combined", output)

    def test_what_belongs_to_spidermonkey_needs_it(self) -> None:
        for features in (["js_jit"], ["crown"], ["boa", "js_jit"]):
            with self.subTest(features=features):
                line, output = run("check", features, [])
                self.assertIsNone(line)
                self.assertIn("needs `--features spidermonkey`", output)
        for option in ("use_crown", "debug_mozjs"):
            with self.subTest(option=option):
                line, output = run("check", [], [], **{option: True})
                self.assertIsNone(line)
                self.assertIn("needs `--features spidermonkey`", output)


def build(features: list[str]) -> list[list[str]]:
    """The Cargo command lines of `./mach build` of servoshell on Linux."""
    base = build_commands.MachCommands.__new__(build_commands.MachCommands)
    base.context = SimpleNamespace(topdir=str(TOP_DIR))
    keys = ("debug-assertions", "debug-mozjs", "webgl-backtrace", "dom-backtrace")
    base.config = {"build": {key: False for key in keys}}
    base.target = SimpleNamespace(
        is_cross_build=lambda: False, triple=lambda: "x86_64-unknown-linux-gnu", needs_packaging=lambda: False
    )
    calls = mock.Mock(return_value=0)
    with (
        mock.patch.object(command_base, "call", calls),
        mock.patch.object(build_commands, "call", calls),
        mock.patch.object(base, "configure_build_target"),
        mock.patch.object(base, "is_media_enabled", return_value=False),
        mock.patch.object(base, "build_env", return_value={"RUSTFLAGS": ""}),
        mock.patch.object(base, "ensure_bootstrapped"),
        mock.patch.object(base, "run_post_build_tasks", return_value=0),
        contextlib.redirect_stdout(io.StringIO()),
    ):
        status = base.build(build_type=command_base.BuildType.dev(), features=features, media_stack="dummy")
    assert status == 0
    return [call.args[0] for call in calls.call_args_list]


class WasmCompiler(unittest.TestCase):
    def test_a_build_on_boa_also_builds_the_compiler(self) -> None:
        # Without the program beside it, a build on Boa compiles no WebAssembly (issue #1990).
        manifest = str(TOP_DIR / "preck" / "wasm-compiler" / "Cargo.toml")
        for features, expected in (([], 1), (["boa"], 1), (["spidermonkey"], 0)):
            with self.subTest(features=features):
                compilers = [line for line in build(features) if manifest in line]
                self.assertEqual(len(compilers), expected)
                for line in compilers:
                    self.assertEqual(line[line.index("--features") + 1], "compile")


class BoaGlueStep(unittest.TestCase):
    def test_the_filter_takes_the_boa_sizes(self) -> None:
        # tests/unit/script/size_of.rs holds sizes for Boa that no other check runs.
        command = "cargo test --locked -p script_tests --no-default-features --features boa,gc-stress"
        workflow = (TOP_DIR / ".github" / "workflows" / "build-linux.yml").read_text(encoding="utf-8")
        lines = [line.strip() for line in workflow.splitlines() if line.strip().startswith(command)]
        self.assertEqual(lines, [f"{command} -- glue:: isolated_worlds:: size_of::"])


def run_tests() -> bool:
    suite = unittest.defaultTestLoader.loadTestsFromModule(__import__(__name__, fromlist=["Features"]))
    return unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful()
