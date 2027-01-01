# Copyright 2026 The Servo Project Developers. See the COPYRIGHT
# file at the top-level directory of this distribution.
#
# Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
# http://www.apache.org/licenses/LICENSE-2.0> or the MIT license
# <LICENSE-MIT or http://opensource.org/licenses/MIT>, at your
# option. This file may not be copied, modified, or distributed
# except according to those terms.

import logging
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from servo import command_base
from servo.command_base import BuildType


class CargoCommand(unittest.TestCase):
    """The command that `run_cargo_build_like_command` runs."""

    # Ways to build something other than servoshell.
    OTHER_PACKAGE = [
        ["-p", "servo-net"],
        ["--package", "servo-net"],
        ["--package=servo-net"],
        ["--manifest-path", "components/net/Cargo.toml"],
        ["--manifest-path=components/net/Cargo.toml"],
    ]

    def run_cargo(self, cargo_args, requested_features=(), **kwargs):
        """Returns the arguments and the environment that cargo would get."""
        with tempfile.TemporaryDirectory() as topdir, patch.object(command_base, "call") as call:
            command = command_base.CommandBase(SimpleNamespace(topdir=topdir))
            command.features = list(requested_features)
            command.run_cargo_build_like_command("check", list(cargo_args), env={"PATH": ""}, **kwargs)
        return call.call_args.args[0], call.call_args.kwargs["env"]

    def features(self, cargo_args, **kwargs):
        args, _ = self.run_cargo(cargo_args, **kwargs)
        return args[args.index("--features") + 1].split() if "--features" in args else []

    def test_requested_features_are_always_passed(self):
        for cargo_args in [[], *self.OTHER_PACKAGE]:
            with self.subTest(cargo_args):
                self.assertIn("test-util", self.features(cargo_args, requested_features=["test-util"]))

    def test_only_servoshell_gets_its_own_features(self):
        # `debugmozjs` belongs to SpiderMonkey, which is asked for by name (issue #2209).
        spidermonkey = {"requested_features": ["spidermonkey"], "debug_mozjs": True}
        self.assertIn("debugmozjs", self.features([], **spidermonkey))
        for cargo_args in self.OTHER_PACKAGE:
            with self.subTest(cargo_args):
                args = [*cargo_args, "--no-default-features"]
                self.assertEqual(["spidermonkey"], self.features(args, **spidermonkey))

    def test_frame_pointers_are_always_used(self):
        for cargo_args in [[], *self.OTHER_PACKAGE]:
            with self.subTest(cargo_args):
                _, env = self.run_cargo(cargo_args, with_frame_pointer=True)
                self.assertIn("force-frame-pointers=yes", env.get("RUSTFLAGS", ""))

    def test_there_is_only_one_manifest(self):
        for cargo_args in [[], *self.OTHER_PACKAGE]:
            with self.subTest(cargo_args):
                args, _ = self.run_cargo(cargo_args)
                self.assertEqual(1, sum(arg.startswith("--manifest-path") for arg in args))

    def test_pulley_has_its_tail_loop_in_optimised_builds_for_the_released_systems_only(self):
        released = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "aarch64-unknown-linux-gnu"]
        others = ["aarch64-apple-darwin", "aarch64-linux-android", "x86_64-unknown-linux-ohos", "i686-pc-windows-msvc"]
        optimised = [BuildType.release(), BuildType.prod(), BuildType.custom("production-stripped")]
        optimised.append(BuildType.custom("profiling"))
        for build_type in [*optimised, BuildType.dev(), BuildType.custom("checked-release")]:
            for triple in [*released, *others]:
                with self.subTest((build_type.profile, triple)):
                    wanted = build_type.profile not in ["debug", "checked-release"] and triple in released
                    flags = command_base.pulley_flags(build_type, triple)
                    self.assertEqual(["--cfg=pulley_assume_llvm_makes_tail_calls"] if wanted else [], flags)

    def test_production_leaves_out_the_storage_sql_conformance_check(self):
        feature = "storage-sql-conformance"
        for build_type in [None, BuildType.dev(), BuildType.release(), BuildType.custom("checked-release")]:
            with self.subTest(build_type):
                self.assertIn(feature, self.features([], build_type=build_type))
        for profile in ["production", "production-stripped"]:
            with self.subTest(profile):
                self.assertNotIn(feature, self.features([], build_type=BuildType.custom(profile)))


def run_tests():
    verbosity = 1 if logging.getLogger().level >= logging.WARN else 2
    suite = unittest.TestLoader().loadTestsFromTestCase(CargoCommand)
    return unittest.TextTestRunner(verbosity=verbosity).run(suite).wasSuccessful()
