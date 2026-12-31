# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Tests of summarise.py: python etc/screen-reading/test_summarise.py"""

import contextlib
import io
import os
import tempfile
import unittest
from unittest import mock

from summarise import figures, main


def line(samples: list[tuple[float, int]], head: str = "", missed: int = 0) -> str:
    return f"run y=1 missed={missed} {head} SEEN " + " ".join(f"{at:.1f}:{value}" for at, value in samples)


def steady(count: int) -> list[tuple[float, int]]:
    """`count` pictures of a screen of 60 Hz, each with something new."""
    return [(i * 1000 / 60, i) for i in range(count)]


class LeftOut(unittest.TestCase):
    def test_a_screen_that_gets_every_picture(self):
        f = figures(line(steady(181)))
        self.assertEqual((f["late"], f["clean"], f["whole"]), (0, 3, 3))

    def test_a_gap_spoils_its_second(self):
        samples = steady(181)
        del samples[90]
        f = figures(line(samples))
        self.assertEqual((f["late"], f["clean"]), (1, 2))
        self.assertAlmostEqual(f["longest"], 33.3, delta=0.2)

    def test_an_old_picture_again_spoils_its_second(self):
        samples = steady(181)
        samples[30] = (samples[30][0], samples[29][1])
        f = figures(line(samples))
        self.assertEqual((f["late"], f["clean"]), (0, 2))

    def test_the_period_is_the_screen_s(self):
        # At 30 Hz a picture each 33 ms is in time.
        f = figures(line([(i * 1000 / 30, i) for i in range(91)], "hz=30"))
        self.assertEqual(f["late"], 0)

    def test_a_steady_loss_is_not_the_screen_s_rate(self):
        # Every second picture left out on a screen of 60 Hz.
        half = [(i * 1000 / 30, i) for i in range(301)]
        for f in (figures(line(half)), figures(line(half, "hz=60"), hz=30)):
            self.assertEqual((f["late"], f["clean"], f["whole"]), (300, 0, 10))

    def test_the_rate_for_a_line_without_one(self):
        f = figures(line([(i * 1000 / 30, i) for i in range(91)]), hz=30)
        self.assertEqual(f["late"], 0)

    def test_a_long_gap_spoils_all_its_seconds(self):
        # Nothing from 1 s to 5 s: seconds 1 to 4 of 10.
        samples = steady(601)
        del samples[60:300]
        f = figures(line(samples))
        self.assertEqual((f["late"], f["clean"], f["whole"]), (1, 6, 10))

    def test_a_window_that_freezes_for_good(self):
        f = figures(line(steady(120), "hz=60 read=10000.0"))
        self.assertEqual((f["late"], f["clean"], f["whole"]), (1, 2, 10))
        self.assertAlmostEqual(f["longest"], 8016.7, delta=0.2)

    def test_one_picture_and_then_nothing(self):
        f = figures(line(steady(1), "hz=60 read=10000.0"))
        self.assertEqual((f["late"], f["clean"], f["whole"], f["new"]), (1, 0, 10, 0))

    def test_what_the_reader_missed_was_on_the_screen(self):
        # 61 pictures read in a second of a screen that got 181.
        f = figures(line(steady(61), "hz=180 read=1000.0", missed=120))
        self.assertEqual(f["pictures"], 180)
        self.assertAlmostEqual(f["missed"], 2 / 3)

    def test_a_reader_that_missed_too_much_says_so(self):
        for missed, said in ((120, True), (1, False)):
            with tempfile.TemporaryDirectory() as folder:
                log = os.path.join(folder, "log.txt")
                with open(log, "w", encoding="utf-8") as out:
                    out.write(line(steady(61), "hz=180 read=1000.0", missed=missed) + "\n")
                printed = io.StringIO()
                with mock.patch("sys.argv", ["summarise.py", log]), contextlib.redirect_stdout(printed):
                    main()
                self.assertEqual("the reader did not get" in printed.getvalue(), said)

    def test_a_window_that_starts_late(self):
        f = figures(line(steady(601)[180:], "hz=60 read=10000.0"))
        self.assertEqual((f["late"], f["clean"], f["whole"]), (1, 7, 10))


if __name__ == "__main__":
    unittest.main()
