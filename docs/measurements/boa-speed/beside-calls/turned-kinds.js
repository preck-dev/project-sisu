/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

var print = typeof print === "function" ? print : console.log;
// What the changed expression gives for every kind of value, against the same steps through variables.
var out = [], wrong = 0, log;
var kinds = [0, 1, -1, 7, 2147483647, -2147483648, 4294967295, 4294967296, 1e20, -1e20, 0.5, -0, NaN, Infinity, "5", "a", true, null,
    undefined, [3], { valueOf: function () { log.push("v"); return log.length * 1000; } }, 5n, Symbol()];
function outcome(f, x) {
    log = [];
    try { var v = f(x); return typeof v + " " + String(v) + " " + log.length; } catch (e) { return "throws " + e.constructor.name + " " + log.length; }
}
for (var n = 0; n <= 33; n++) for (var k of [32 - n, 31 - n, 64 - n]) {
    if (k < 0) continue;
    var written = [
        new Function("x", "return x >>> " + n + " | x << " + k),
        new Function("x", "return x << " + k + " | x >>> " + n),
        new Function("y", "var x; return (x = y) >>> " + n + " | x << " + k),
        new Function("y", "var x = 1; x = x + (((x = y) << " + k + ") | (x) >>> " + n + "); return x"),
        new Function("x", "x = x >>> " + n + " | x << " + k + "; return x"),
        new Function("x", "return function () { return x >>> " + n + " | x << " + k + " }()"),
        new Function("x", "with ({ x: x }) return x >>> " + n + " | x << " + k),
    ];
    var held = [
        function (x) { var a = n, b = k; return x >>> a | x << b; },
        function (x) { var a = n, b = k; return x << b | x >>> a; },
        function (x) { var a = n, b = k; return x >>> a | x << b; },
        function (x) { var a = n, b = k; return 1 + (x << b | x >>> a); },
        function (x) { var a = n, b = k; return x >>> a | x << b; },
        function (x) { var a = n, b = k; return x >>> a | x << b; },
        function (x) { var a = n, b = k; return x >>> a | x << b; },
    ];
    for (var x of kinds) for (var i = 0; i < written.length; i++) {
        var got = outcome(written[i], x), want = outcome(held[i], x);
        if (got !== want) { wrong++; if (out.length < 8) out.push([n, k, i, typeof x, got, want].join("/")); }
    }
}
for (var text of ["(x >>> 7 | x << 25); let x = 1;", "const x = 3; (x = 5) >>> 7 | x << 25;"]) {
    try { new Function(text)(); print("no error"); } catch (e) { print(e.constructor.name); }
}
print("wrong " + wrong, out.join(" ; "), "done");
