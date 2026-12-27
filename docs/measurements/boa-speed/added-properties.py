# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Writes the small scripts of issue 2132: added-properties.py DIR. Each prints its name, the time and a checksum."""

import pathlib
import sys

KERNELS = {
    # Objects of one shape, made, read and written (shapes.js of issue 2110).
    "objects": """function run(n) {
  class Point { constructor(x, y) { this.x = x; this.y = y; } plus(o) { return new Point((this.x + o.x) | 0, (this.y + o.y) | 0); } }
  let p = new Point(1, 2); const q = new Point(3, 5);
  for (let i = 0; i < n; i++) { p = p.plus(q); p.x ^= i; }
  return p.x ^ p.y; }""",
    "literals": """function run(n) { let s = 0;
  for (let i = 0; i < n; i++) { const o = { kind: 1, start: i, end: i + 1, next: null }; s = (s + o.end) | 0; } return s; }""",
    "literal10": """function run(n) { let s = 0;
  for (let i = 0; i < n; i++) { const o = { a: i, b: 1, c: 2, d: 3, e: 4, f: 5, g: 6, h: 7, i: 8, j: 9 }; s = (s + o.a) | 0; } return s; }""",
    "constructor8": """function run(n) { let s = 0;
  function Node(v) { this.a = v; this.b = null; this.c = null; this.d = 0; this.e = 1; this.f = 2; this.g = 3; this.h = 4; }
  Node.prototype.get = function () { return this.a; };
  for (let i = 0; i < n; i++) s = (s + new Node(i).get()) | 0; return s; }""",
    # Against the cache: a prototype that gets a new property each time, so that every note is raised.
    "changing": """function run(n) { let s = 0; const parent = {};
  for (let i = 0; i < n; i++) { const o = Object.create(parent); o.x = i; o.y = 1; parent['k' + (i & 63)] = i; if ((i & 63) === 63) for (let j = 0; j < 64; j++) delete parent['k' + j]; s = (s + o.x) | 0; } return s; }""",
    # Each object has a prototype of its own.
    "ownparent": """function run(n) { let s = 0;
  for (let i = 0; i < n; i++) { const p = { a: 1, b: 2, c: 3 }; const o = Object.create(p); o.x = i; o.y = 1; s = (s + o.x + o.a) | 0; } return s; }""",
    # More kinds than a place has entries for.
    "manykinds": """function run(n) { let s = 0;
  const make = [() => ({}), () => ({ a: 1 }), () => ({ b: 1 }), () => ({ c: 1 }), () => ({ d: 1 }), () => ({ e: 1 }), () => ({ f: 1 }), () => ({ g: 1 })];
  for (let i = 0; i < n; i++) { const o = make[i & 7](); o.x = i; o.y = 1; s = (s + o.x) | 0; } return s; }""",
    # Literals that run once.
    "once": """function run(n) { let s = 0;
  for (let i = 0; i < n / 20; i++) { const o = Function('return { a' + i + ': 1, b: 2, c: 3, d: { e: 4, f: 5 } }')(); s += o.d.f; } return s; }""",
    # Writes to a property that is there.
    "ownwrites": """function run(n) { const o = { a: 0, b: 0 };
  for (let i = 0; i < n; i++) { o.a = i; o.b = o.a + 1; o.a = o.b; } return o.a; }""",
}

out = pathlib.Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
for name, text in KERNELS.items():
    (out / f"{name}.txt").write_text(
        f"(function () {{ 'use strict';\n{text}\nrun(100);\nconst start = Date.now(); const value = run(100000);\n"
        f"console.log('{name} ' + (Date.now() - start) + ' ' + value); }})();\n"
    )
