# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Tests of which GStreamer a package may carry (issue #1685)."""

import ctypes.util
import logging
import os
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from servo import gstreamer


class PackagedVersion(unittest.TestCase):
    def test_versions(self):
        for version, allowed in [
            ((1, 22, 12), False),
            ((1, 24, 8), False),
            ((1, 24, 9), True),
            ((1, 26, 0), True),
        ]:
            with self.subTest(version=version), patch.object(gstreamer, "library_version", return_value=version):
                self.assertEqual(gstreamer.may_be_packaged("library"), allowed)

    def test_a_library_that_cannot_be_asked_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assertFalse(gstreamer.may_be_packaged(os.path.join(directory, "missing")))

    def test_windows_asks_the_dll_beside_the_program(self):
        with tempfile.TemporaryDirectory() as directory:
            with patch.object(gstreamer, "library_version", return_value=(1, 22, 8)) as ask:
                # A build without GStreamer.
                self.assertTrue(gstreamer.may_package_windows(directory))
                ask.assert_not_called()

                library = os.path.join(directory, "gstreamer-1.0-0.dll")
                open(library, "w").close()
                self.assertFalse(gstreamer.may_package_windows(directory))
                ask.assert_called_once_with(library)

    def test_macos_asks_the_installed_library(self):
        with patch.object(gstreamer, "library_version", return_value=(1, 24, 9)) as ask:
            self.assertTrue(gstreamer.may_package_macos("root"))
            ask.assert_called_once_with(os.path.join("root", "lib", "libgstreamer-1.0.0.dylib"))
            self.assertFalse(gstreamer.may_package_macos(None))

    def test_the_version_is_read_in_order(self):
        def gst_version(*references):
            for reference, value in zip(references, (1, 22, 8, 0)):
                reference._obj.value = value

        with patch.object(gstreamer.ctypes, "CDLL", return_value=SimpleNamespace(gst_version=gst_version)):
            self.assertEqual(gstreamer.library_version("library"), (1, 22, 8))

    @unittest.skipUnless(ctypes.util.find_library("gstreamer-1.0"), "no GStreamer on this system")
    def test_a_real_library_tells_its_version(self):
        name = ctypes.util.find_library("gstreamer-1.0")
        assert name is not None
        major, minor, _ = gstreamer.library_version(name)
        self.assertEqual(major, 1)
        self.assertGreater(minor, 0)


def run_tests() -> bool:
    verbosity = 1 if logging.getLogger().level >= logging.WARN else 2
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(PackagedVersion)
    return unittest.TextTestRunner(verbosity=verbosity).run(suite).wasSuccessful()
