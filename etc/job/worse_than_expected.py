#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The tests of a raw log of the web platform tests with a result worse than expected (issue #1751). Not for merging."""

import json
import sys

worse = set()
with open(sys.argv[1], encoding="utf-8", errors="replace") as log:
    for line in log:
        try:
            item = json.loads(line)
        except ValueError:
            continue
        if item.get("action") not in ("test_end", "test_status") or "expected" not in item:
            continue
        if item["status"] not in ("PASS", "OK", *item.get("known_intermittent", [])):
            worse.add(item["test"])
print("\n".join(sorted(worse)))
