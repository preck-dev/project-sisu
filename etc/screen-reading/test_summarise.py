# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Tests of summarise.py: python etc/screen-reading/test_summarise.py"""

import unittest

from summarise import figures


def line(samples: list[tuple[float, int]]) -> str:
    return "run y=1 missed=0 SEEN " + " ".join(f"{at:.1f}:{value}" for at, value in samples)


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
        f = figures(line([(i * 1000 / 30, i) for i in range(91)]))
        self.assertEqual(f["late"], 0)


if __name__ == "__main__":
    unittest.main()
