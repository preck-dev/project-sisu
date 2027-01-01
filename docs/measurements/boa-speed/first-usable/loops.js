// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Small loops of what the busiest functions at position 100 do: nanoseconds for each round, median of five runs.
const now = () => performance.now();
const say = (t) => console.log(t);
const props = { className: "a", id: "b", title: "c", href: "d", role: "e" };
const keys = Object.keys(props);
const has = Object.prototype.hasOwnProperty;
const plain = /^\w*$/, dot = /\./, deep = /\.|\[(?:[^[\]]*|(["'])(?:(?!\1)[^\\]|\\.)*?\1)\]/, sticky = /^two$/;
const code = ["add", 1, 2, 3];
function empty() {}
function one(a) { return a }
function many() { return arguments.length }
const kernels = {
    "nothing": [2e5, (n) => { let s = 0; for (let i = 0; i < n; i++) s += i & 1; return s }],
    "call one(a)": [2e5, (n) => { let s = 0; for (let i = 0; i < n; i++) s = one(i); return s }],
    "make a closure": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = function () { return i }; return s }],
    "function (e, t) {...}(e) made and called": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = function (e) { return e }(i); return s }],
    "String(text)": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = String("a"); return s }],
    "forEach over 5, empty": [4e4, (n) => { for (let i = 0; i < n; i++) keys.forEach(empty) }],
    "Object.keys, 5": [4e4, (n) => { let s; for (let i = 0; i < n; i++) s = Object.keys(props); return s }],
    "getOwnPropertySymbols, none": [4e4, (n) => { let s; for (let i = 0; i < n; i++) s = Object.getOwnPropertySymbols(props); return s }],
    "filter over 0": [4e4, (n) => { let s; const e = []; for (let i = 0; i < n; i++) s = e.filter(empty); return s }],
    "push.apply of 0": [4e4, (n) => { const s = [], e = []; for (let i = 0; i < n; i++) s.push.apply(s, e); return s }],
    "{} and 5 adds by key": [2e4, (n) => { let o; for (let i = 0; i < n; i++) { o = {}; for (let j = 0; j < 5; j++) { const k = keys[j]; o[k] = j } } return o }],
    "{} and 5 adds by name": [2e4, (n) => { let o; for (let i = 0; i < n; i++) { o = {}; o.a = i; o.b = i; o.c = i; o.d = i; o.e = i } return o }],
    "for-in over 5": [2e4, (n) => { let s = 0; for (let i = 0; i < n; i++) for (const r in props) s++; return s }],
    "has.call(props, k)": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = has.call(props, "id"); return s }],
    "k in props": [1e5, (n) => { let s; const k = "id"; for (let i = 0; i < n; i++) s = k in props; return s }],
    "/^\\w*$/.test": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = plain.test("two"); return s }],
    "/^two$/.test": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = sticky.test("two"); return s }],
    "/\\./.test": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = dot.test("two"); return s }],
    "deep.test": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = deep.test("two"); return s }],
    "indexOf(\".\")": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = "two".indexOf("."); return s }],
    "slice(1) of 4": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = code.slice(1); return s }],
    "[1, 2, 3]": [1e5, (n) => { let s; for (let i = 0; i < n; i++) s = [i, 2, 3]; return s }],
    "f.apply(a, 3)": [1e5, (n) => { let s; const d = [1, 2, 3]; for (let i = 0; i < n; i++) s = many.apply(null, d); return s }],
    "map.has and map.get": [1e5, (n) => { let s; const m = new Map([["add", 1]]); for (let i = 0; i < n; i++) s = m.has("add") ? m.get("add") : 0; return s }],
    "try": [1e5, (n) => { let s; for (let i = 0; i < n; i++) try { s = i } catch (h) { s = 0 } return s }],
};
for (const [name, [n, f]] of Object.entries(kernels)) {
    const runs = [];
    for (let i = 0; i < 5; i++) { const t = now(); f(n); runs.push(now() - t); }
    runs.sort((a, b) => a - b);
    say(`KERNEL\t${name}\t${(runs[2] * 1e6 / n).toFixed(0)}`);
}
say("KERNEL\tend\t0");
