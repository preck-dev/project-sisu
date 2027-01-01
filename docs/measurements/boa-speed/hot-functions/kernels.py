#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Writes the small scripts of the trial into ../calls/kernels, for ../calls/counts.py.

Usage: kernels.py OUT_DIR

`long`: 7,943 blocks of SHA-256 in 13 texts of 39,000 characters. `short`: 5,000 texts of one or two blocks.
`nothing`, `enter`: a million calls of a built-in that does nothing, and of one that goes into the module and back.
`start`: the same script with one short text, which is taken off the first two.
`out`, `out-none`: one call into the module, which asks the engine for a million characters, or for none.
"""

import sys
from pathlib import Path

OUT = Path(sys.argv[1])
FORM = (Path(__file__).resolve().parent / "sha256.js").read_text(encoding="utf-8")
PRINT = 'var print = typeof print === "function" ? print : console.log;\n'
LOOP = "function run() {{ var s = 0; for (var i = 0; i < 1000000; i++) {{ {} s = i; }} return s; }}\nprint(run());\n"
LONG = """(function () {
    var text = "the quick brown fox jumps over the lazy dog, then it sleeps.  ".repeat(630).slice(0, 39000), all = "";
    for (var i = 0; i < 13; i++) all = sha(text + i);
    print(all);
})();
"""
SHORT = """(function () {
    var all = "";
    for (var i = 0; i < 5000; i++) all = sha(all + i);
    print(all);
})();
"""
RIGHT = """["", "abc", "\\u00e9\\u20ac\\ud83d\\ude00x", "a".repeat(63), "b".repeat(64), "c".repeat(119),
    "\\u00dcn\\u00ef\\u20ac\\ud83d\\ude00".repeat(300), "the quick brown fox".repeat(2000)].forEach(function (t) { print(sha(t)); });
"""

OUT.mkdir(exist_ok=True)
for name, text in {
    "long": FORM + LONG,
    "short": FORM + SHORT,
    "right": FORM + RIGHT,
    "start": FORM + 'print(sha("abc"));\n',
    "empty": PRINT + LOOP.format(""),
    "nothing": PRINT + LOOP.format("hotNothing();"),
    "enter": PRINT + LOOP.format("hotEnter();"),
    "out": PRINT + "hotOut(1000000);\nprint(1);\n",
    "out-none": PRINT + "hotOut(0);\nprint(1);\n",
}.items():
    (OUT / f"{name}.js").write_text(text, encoding="utf-8")
