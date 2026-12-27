// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// One kernel for each run: KERNEL and ROUNDS are put in front by the job.
const kernels = {
    // Two numbers, made, read and forgotten.
    pair(n) { let s = 0; for (let i = 0; i < n; i++) { const p = [i, 1]; s = (s + p[0] + p[1]) | 0; } return s; },
    four(n) { let s = 0; for (let i = 0; i < n; i++) { const p = [i, 1, 2, 3]; s = (s + p[0] + p[3]) | 0; } return s; },
    // An integer and an object: the elements change their kind.
    mixed(n) { const o = {}; let s = 0; for (let i = 0; i < n; i++) { const p = [i, o]; if (p[1] === o) s = (s + p[0]) | 0; } return s; },
    // A function in an array of one, as obfuscated scripts call it.
    box(n) { const f = (a) => a + 1; let s = 0; for (let i = 0; i < n; i++) { const b = [f]; s = (0, b[0])(s) | 0; } return s; },
    empty(n) { let s = 0; for (let i = 0; i < n; i++) { const a = []; s += a.length; } return s; },
    // The entries of a Map: an array of two and a result object each.
    entries(n) { const m = new Map([[1, 2], [3, 4], [5, 6], [7, 8]]); let s = 0; for (let i = 0; i < n; i++) for (const [k, v] of m) s = (s + k * v) | 0; return s; },
    generator(n) { function* g(n) { for (let i = 0; i < n; i++) yield i; } let s = 0; for (const x of g(n)) s = (s + x) | 0; return s; },
    argumentsStrict(n) { "use strict"; function f() { return arguments[0] + arguments.length; } let s = 0; for (let i = 0; i < n; i++) s = (s + f(i, 1)) | 0; return s; },
    argumentsSloppy(n) { const f = Function("a", "b", "return arguments[0] + arguments.length"); let s = 0; for (let i = 0; i < n; i++) s = (s + f(i, 1)) | 0; return s; },
    closure(n) { let s = 0; for (let i = 0; i < n; i++) { const f = () => i; s = (s + f()) | 0; } return s; },
    point(n) { let s = 0; for (let i = 0; i < n; i++) { const p = { x: i, y: 1 }; s = (s + p.x + p.y) | 0; } return s; },
    five(n) { let s = 0; for (let i = 0; i < n; i++) { const p = { a: i, b: 1, c: 2, d: 3, e: 4 }; s = (s + p.a + p.e) | 0; } return s; },
    fields(n) { class A { constructor(i) { this.a = i; this.b = 1; this.c = 2; this.d = 3; } } let s = 0; for (let i = 0; i < n; i++) { const p = new A(i); s = (s + p.a + p.d) | 0; } return s; },
    // Nothing is made: reads and writes of properties, which must not get dearer.
    reads(n) { const o = { a: 1, b: 2 }, q = { a: 1, b: 2, c: 3, d: 4 }; let s = 0; for (let i = 0; i < n; i++) s = (s + o.a + q.d + o.b + q.c) | 0; return s; },
    writes(n) { const o = { a: 1, b: 2 }, q = { a: 1, b: 2, c: 3, d: 4 }; for (let i = 0; i < n; i++) { o.a = i; q.d = i; o.b = q.d; q.c = o.a; } return o.b + q.c; },
    method(n) { class A { constructor() { this.v = 1; } get() { return this.v; } } const a = new A(); let s = 0; for (let i = 0; i < n; i++) s = (s + a.get()) | 0; return s; },
};
const begin = Date.now();
const value = kernels[KERNEL](ROUNDS);
console.log(KERNEL, Date.now() - begin, value);
