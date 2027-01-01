#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Writes the small loops of a call (kernels/NAME.js): each a million rounds, so instructions in millions are per round."""

import pathlib

OUT = pathlib.Path(__file__).parent / "kernels"
OUT.mkdir(exist_ok=True)
END = "(typeof print === 'function' ? print : console.log)(run(1000000)); })();\n"
LOOP = "function run(n) { var s = 1; for (var i = 0; i < n; i++) %s return s; }\n"
KERNELS = {
    # name: (what stands before, the statement of the loop, strict)
    "empty": ("", "s = (s + i) & 65535;", False),
    "one": ("function one(a) { return a; }", "s = (s + one(i)) & 65535;", False),
    "nothing": ("function none() {}", "{ none(); s = (s + i) & 65535; }", False),
    "three": ("function three(a, b, c) { return b; }", "s = (s + three(1, i, 2)) & 65535;", False),
    "strict": ("'use strict'; function one(a) { return a; }", "s = (s + one(i)) & 65535;", False),
    "local": ("function local(a) { var t = a + 1; return t; }", "s = (s + local(i)) & 65535;", False),
    "local-inline": ("", "{ var t = i + 1; s = (s + t) & 65535; }", False),
    "method": ("var o = { k: 1, m: function (a) { return a + this.k; } };", "s = (s + o.m(i)) & 65535;", False),
    "method-inline": ("var o = { k: 1, m: 2 };", "{ var f = o.m; s = (s + (i + o.k)) & 65535; }", False),
    "object": ("var p = { a: 1 }; function one(a) { return a; }", "{ one(p); s = (s + i) & 65535; }", False),
    "operator": ("function add(a, b) { return a + b; }", "s = (s + add(i, 1)) & 65535;", False),
    "array": ("var a = [1, 2, 3, 4];", "s = (s + a[i & 3]) & 65535;", False),
    "builtin": ("", "s = (s + Math.abs(i)) & 65535;", False),
    "scope": ("function c(a) { return (function () { return a; }) && a + 1; }", "s = (s + c(i)) & 65535;", False),
    "kept": (
        "function c(a) { if (a < 0) return function () { return a; }; return a; }",
        "s = (s + c(i)) & 65535;",
        False,
    ),
}
for name, (before, body, _) in KERNELS.items():
    (OUT / f"{name}.js").write_text(f"(function () {{ {before}\n{LOOP % body}{END}")
(OUT / "fib.js").write_text(
    "(function () { function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }\n"
    "(typeof print === 'function' ? print : console.log)(fib(27)); })();\n"
)
