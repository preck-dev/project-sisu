# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The status, the seconds and the subtests of each test of a raw log."""

import json
import sys

started, subtests = {}, {}
for line in open(sys.argv[1], encoding="utf-8"):
    entry = json.loads(line)
    test = entry.get("test")
    if entry["action"] == "test_start":
        started[test] = entry["time"]
    elif entry["action"] == "test_status":
        subtests.setdefault(test, []).append(entry["status"])
    elif entry["action"] == "test_end":
        seconds = (entry["time"] - started[test]) / 1000
        print(f"{seconds:7.1f} s {entry['status']:8} {' '.join(subtests.get(test, []))} {test}")
    elif entry["action"] == "log" and "not responding" in entry.get("message", ""):
        print("   the runner:", entry["message"])
