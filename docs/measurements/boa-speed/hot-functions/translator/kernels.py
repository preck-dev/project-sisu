#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Writes the small scripts of this folder, for ../../calls/counts.py. `long`, `short` and `start` are from ../kernels.py.

Usage: kernels.py OUT_DIR

`block`: the hash function alone, 8,000 times. `chars`: reading the text without the hash function.
`in-N`: 20,000 calls (2,000 for the largest) of a loop of four rounds over an array of N elements, for the way in.
`steps-N`: the three forms of steps.js.
"""

import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = Path(sys.argv[1])
PRINT = 'var print = typeof print === "function" ? print : console.log;\n'
FORM = PRINT + (HERE.parent / "sha256.js").read_text(encoding="utf-8")
BLOCK = """
(function () {
    var s = new Sha();
    s.first = false;
    for (var i = 0; i < 17; i++) s.blocks[i] = i * 77777777 | 0;
    for (var n = 0; n < 8000; n++) s.hash();
    print(s.h0 + " " + s.h7);
})();
"""
CHARS = """
(function () {
    Sha.prototype.hash = function () { this.h0 = this.h0 + this.blocks[3] | 0; };
    var text = "the quick brown fox jumps over the lazy dog, then it sleeps.  ".repeat(630).slice(0, 39000), s;
    for (var i = 0; i < 13; i++) { s = new Sha(); s.update(text + i); }
    print(s.h0);
})();
"""
ARRAYS = (
    ("in-none", 0, 20000, "0"),
    ("in-16", 16, 20000, "i"),
    ("in-1687", 1687, 20000, "i"),
    ("in-1687-doubles", 1687, 20000, "i * 3000000000"),
    ("in-115566", 115566, 2000, "i & 255"),
)

OUT.mkdir(exist_ok=True)
(OUT / "block.js").write_text(FORM + BLOCK, encoding="utf-8")
(OUT / "chars.js").write_text(FORM + CHARS, encoding="utf-8")
for name, count, calls, value in ARRAYS:
    read = "s = s + a[i] | 0" if count else "s = s + i | 0"
    text = (
        f"{PRINT}var a = []; for (var i = 0; i < {count}; i++) a.push({value});\n"
        f"function f(a) {{ var s = 0; for (var i = 0; i < 4; i++) {{ {read}; }} return s; }}\n"
        f"(function () {{ var s = 0; for (var n = 0; n < {calls}; n++) s = s + f(a) | 0; print(s); }})();\n"
    )
    (OUT / f"{name}.js").write_text(text, encoding="utf-8")
STEPS = (HERE / "steps.js").read_text(encoding="utf-8")
for form in range(3):
    (OUT / f"steps-{form}.js").write_text(f"var FORM = {form};\n{STEPS}", encoding="utf-8")
