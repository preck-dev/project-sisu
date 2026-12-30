#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""until_usable.py for a fixed time: what the page's thread did in the first 40 seconds, however quick it answered.

Usage: window.py PAGES_DIR OUT_DIR POSITIONS ROUNDS ENGINES

"Usable" of until_usable.py is the first of three quick answers in a row. A page whose long work comes in shorter
tasks can reach that before the work, and then the work is not in the visit. Here every visit goes on until 40 s;
`usable` in the file is that end (so that causes.py adds up the whole time), the real one is `first`.
"""

import sys
import time

sys.path.insert(0, sys.argv[1])
del sys.argv[1]

import until_usable  # noqa: E402

LONG = 40.0
whole = until_usable.visit.watch


def watch(browser, url: str) -> dict:  # noqa: ANN001
    began = time.time()
    times = whole(browser, url)
    while time.time() - began < LONG:
        asked = time.time()
        try:
            href, ready, controls, text, elements = browser.script(until_usable.visit.STATE)
            now = time.time()
            times["samples"].append([round(now - began, 1), round(now - asked, 2), ready, controls, text, elements])
        except Exception as error:  # noqa: BLE001 - a page that does not answer is a result
            times["samples"].append([round(asked - began, 1), str(error)[:120]])
        time.sleep(0.5)
    times["first"], times["usable"] = times["usable"], LONG
    return times


until_usable.visit.watch = watch
until_usable.main()
