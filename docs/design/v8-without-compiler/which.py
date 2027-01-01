#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Which steps a table is about, for the other tools: `--steps ok`, `rest`, `all` or a list like `047/030.js,173/004.js`.

`ok`, the default: the steps that ended `ok` with every setting in every round. `rest`: the others, which throw an error.
"""

import sys


def steps(rows: list[dict[str, str]]) -> set[tuple[str, str]]:
    """The steps that count, by position and name. Takes the option out of the arguments."""
    which = "ok"
    if "--steps" in sys.argv:
        at = sys.argv.index("--steps")
        which = sys.argv[at + 1]
        del sys.argv[at : at + 2]
    every = {(row["position"], row["step"]) for row in rows}
    failed = {(row["position"], row["step"]) for row in rows if row["outcome"] != "ok"}
    runs = {(row["config"], row["round"]) for row in rows}
    seen = {(row["position"], row["step"], row["config"], row["round"]) for row in rows}
    failed |= {key for key in every if any((*key, *run) not in seen for run in runs)}
    if which in ("ok", "rest", "all"):
        return {"ok": every - failed, "rest": failed, "all": every}[which]
    chosen = {(name.split("/")[0], name.split("/")[1]) for name in which.split(",")}
    assert chosen <= every, chosen - every
    return chosen
