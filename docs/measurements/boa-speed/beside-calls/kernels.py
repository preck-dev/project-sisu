#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Writes the small loops for ../calls/counts.py into ../calls/kernels: a million rounds each, but for `hash` (8,000
blocks of SHA-256, written as scripts on pages write it), `fill` (20,000 times 64 characters into words) and `join`
(20,000 texts of 64 bytes).
"""

from pathlib import Path

HERE = Path(__file__).resolve().parent.parent / "calls" / "kernels"
PRINT = 'var print = typeof print === "function" ? print : console.log;\n'
LOOP = (
    "function run() {{ var s = 0; {before} for (var i = 0; i < 1000000; i++) {{ {body} }} return s; }}\nprint(run());\n"
)
LOOPS = {
    "empty": ("", "s = i;"),
    "turn": ("var x = 123456789;", "x = x >>> 7 | x << 25; s = i;"),
    "turn-assigned": ("var x, y = 123456789;", "y = (x = y) >>> 7 | x << 25; s = i;"),
    "sum-of-four": ("var a = 1900000000, b = 1800000000, c = -5, d = 77;", "s = a + b + c + d | 0; s = i;"),
    "closure": ("var f;", "f = function () { return s; }; s = i;"),
    "one-shape": ("var o = { a: 1, x: 2 }, t;", "t = o.x; s = i;"),
    "many-shapes": (
        "var t, all = []; for (var k = 0; k < 64; k++) { var m = {}; m['p' + k] = 1; m.x = 2; all[k] = m; }",
        "t = all[i & 63].x; s = i;",
    ),
}
JOIN = """function run() { var b = new Uint8Array(64), n = 0; for (var i = 0; i < 64; i++) b[i] = i * 37;
for (var i = 0; i < 20000; i++) { b[i & 63] = i; n += b.join().length; } return n; }
print(run());
"""
HASH = """var K = [];
(function () {
    var n = 2, i = 0;
    while (i < 64) {
        var prime = true;
        for (var f = 2; f * f <= n; f++) if (n % f === 0) { prime = false; break; }
        if (prime) { var c = Math.pow(n, 1 / 3); K[i++] = ((c - Math.floor(c)) * 4294967296) | 0; }
        n++;
    }
})();
function block(h, w) {
    var k = K, a = h[0], b = h[1], c = h[2], d = h[3], e = h[4], f = h[5], g = h[6], l = h[7], t, s, i, x;
    for (i = 16; i < 64; ++i) {
        t = ((x = w[i - 15]) >>> 7 | x << 25) ^ (x >>> 18 | x << 14) ^ x >>> 3;
        s = ((x = w[i - 2]) >>> 17 | x << 15) ^ (x >>> 19 | x << 13) ^ x >>> 10;
        w[i] = w[i - 16] + t + w[i - 7] + s << 0;
    }
    for (i = 0; i < 64; ++i) {
        s = l + ((e >>> 6 | e << 26) ^ (e >>> 11 | e << 21) ^ (e >>> 25 | e << 7)) + (e & f ^ ~e & g) + k[i] + w[i];
        t = ((a >>> 2 | a << 30) ^ (a >>> 13 | a << 19) ^ (a >>> 22 | a << 10)) + (a & b ^ a & c ^ b & c);
        l = g; g = f; f = e; e = d + s << 0; d = c; c = b; b = a; a = s + t << 0;
    }
    h[0] = h[0] + a << 0; h[1] = h[1] + b << 0; h[2] = h[2] + c << 0; h[3] = h[3] + d << 0;
    h[4] = h[4] + e << 0; h[5] = h[5] + f << 0; h[6] = h[6] + g << 0; h[7] = h[7] + l << 0;
}
function run(rounds) {
    var h = [1779033703, -1150833019, 1013904242, -1521486534, 1359893119, -1694144372, 528734635, 1541459225];
    var w = [];
    for (var r = 0; r < rounds; r++) {
        for (var i = 0; i < 16; i++) w[i] = h[i & 7] ^ i;
        block(h, w);
    }
    return h.join();
}
print(run(8000));
"""
FILL = """var SHIFT = [24, 16, 8, 0];
function fill(text, rounds) {
    var w = [], sum = 0;
    for (var r = 0; r < rounds; r++) {
        for (var i = 0; i < 16; i++) w[i] = 0;
        for (var i = 0, n = text.length; i < n && i < 64; ++i) w[i >>> 2] |= text.charCodeAt(i) << SHIFT[i++ & 3], i--;
        sum = sum + w[r & 15] | 0;
    }
    return sum;
}
print(fill("the quick brown fox jumps over the lazy dog, and then once more.", 20000));
"""

HERE.mkdir(exist_ok=True)
for name, (before, body) in LOOPS.items():
    (HERE / f"{name}.js").write_text(PRINT + LOOP.format(before=before, body=body))
for name, text in (("join", JOIN), ("hash", HASH), ("fill", FILL)):
    (HERE / f"{name}.js").write_text(PRINT + text)
