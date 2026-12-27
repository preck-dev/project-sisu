// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Seven small loops of our own in the shapes that the slow sites have (issue #2110). Each prints one line: its name, the
// middle time of five rounds in milliseconds, and a checksum that has to be the same on every engine.
(function () {
  "use strict";

  // A number that an obfuscator hides behind an outer constant, and calls by way of a function that picks one of three.
  const k = ((a) => a).length + 5248;
  function add(a, b) { return (a + b) | 0; }
  function by(way, f, a, b) {
    let box;
    switch ((box = [f]), (5249 ^ k) ^ way) {
      case 660854: return (0, box[0])(a, b);
      case 157700: return (0, box[0])(a, b);
      case 370245: return (0, box[0])(a, b);
    }
  }
  function calls(n) { let s = 0; for (let i = 0; i < n; i++) s = by(370245, add, s, i); return s; }

  // Steps in an order that stands in a text.
  const order = "\u1481\u1482\u1483\u1484\u1485\u1486\u1487\u1488";
  function machine(a) {
    let i = 0, at = 0;
    for (;;) {
      switch (order.charCodeAt(at++)) {
        case k: a = (a + i) | 0; continue;
        case k + 1: a ^= i << 3; continue;
        case k + 2: i++; continue;
        case k + 3: a = (a + 7) | 0; continue;
        case k + 4: if (i > 20) return a; continue;
        case k + 5: a = (a - i) | 0; continue;
        case k + 6: a ^= 99; continue;
        case k + 7: at = 0; continue;
      }
      break;
    }
  }
  function steps(n) { let s = 0; for (let i = 0; i < n; i++) s = machine(s); return s; }

  function mix(a, b) {
    for (let i = 0; i < 32; i++) { a = ((a << 4) ^ (b >>> 5)) + (255 & i) | 0; b = (b + 40503) ^ a; }
    return a ^ b;
  }
  function mixing(n) { let s = 1; for (let i = 0; i < n; i++) s = mix(s, i); return s; }

  // SHA-256 over ordinary arrays, as pages carry it.
  const K = [], H = [];
  (function () {
    const part = (x) => ((x - Math.floor(x)) * 4294967296) | 0;
    for (let c = 2; K.length < 64; c++) {
      let prime = true;
      for (let d = 2; d * d <= c; d++) if (c % d === 0) prime = false;
      if (prime) { if (H.length < 8) H.push(part(Math.pow(c, 1 / 2))); K.push(part(Math.pow(c, 1 / 3))); }
    }
  })();
  function block(h, words) {
    const w = [];
    let a = h[0], b = h[1], c = h[2], d = h[3], e = h[4], f = h[5], g = h[6], j = h[7];
    for (let i = 0; i < 64; i++) {
      if (i < 16) w[i] = words[i] | 0;
      else {
        const x = w[i - 15], y = w[i - 2];
        w[i] = (((x >>> 7) | (x << 25)) ^ ((x >>> 18) | (x << 14)) ^ (x >>> 3)) + w[i - 7]
          + (((y >>> 17) | (y << 15)) ^ ((y >>> 19) | (y << 13)) ^ (y >>> 10)) + w[i - 16] | 0;
      }
      const t = (j + (((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7))) + ((e & f) ^ (~e & g)) + K[i] + w[i]) | 0;
      const u = ((((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10))) + ((a & b) ^ (a & c) ^ (b & c))) | 0;
      j = g; g = f; f = e; e = (d + t) | 0; d = c; c = b; b = a; a = (t + u) | 0;
    }
    return [(h[0] + a) | 0, (h[1] + b) | 0, (h[2] + c) | 0, (h[3] + d) | 0, (h[4] + e) | 0, (h[5] + f) | 0, (h[6] + g) | 0, (h[7] + j) | 0];
  }
  function sha256(n) { let h = H; const words = []; for (let i = 0; i < 16; i++) words[i] = i * 77; for (let i = 0; i < n; i++) h = block(h, words); return h[0]; }

  // Scrambled texts, one letter after the other.
  const scrambled = (function () { let t = ""; for (let i = 0; i < 400; i++) t += String.fromCharCode(97 + ((i * 7) % 26)); return t; })();
  function decode(n) {
    let sum = 0;
    for (let r = 0; r < n; r++) {
      let out = "";
      for (let i = 0; i < scrambled.length; i++) out += String.fromCharCode(scrambled.charCodeAt(i) ^ ((r + i) & 15));
      sum = (sum + out.charCodeAt(r % out.length)) | 0;
    }
    return sum;
  }

  // Objects of one shape, made, read and written.
  function objects(n) {
    class Point { constructor(x, y) { this.x = x; this.y = y; } plus(o) { return new Point((this.x + o.x) | 0, (this.y + o.y) | 0); } }
    let p = new Point(1, 2);
    const q = new Point(3, 5);
    for (let i = 0; i < n; i++) { p = p.plus(q); p.x ^= i; }
    return p.x ^ p.y;
  }

  // The loop of the experiment with machine code of 24 December (boa-machine-code.md, section 4).
  function loop(n) { let s = 0; for (let i = 0; i < n; i++) s = (s + i) & 65535; return s; }

  const now = typeof performance === "object" ? () => performance.now() : Date.now;
  const kernels = [["calls", calls, 100000], ["steps", steps, 3000], ["mixing", mixing, 8000], ["sha256", sha256, 800],
    ["decode", decode, 500], ["objects", objects, 100000], ["loop", loop, 2000000]];
  for (const [name, run, n] of kernels) {
    const times = [];
    let value;
    for (let round = 0; round < 5; round++) { const t = now(); value = run(n); times.push(now() - t); }
    times.sort((a, b) => a - b);
    console.log("SHAPE " + name + " " + times[2].toFixed(1) + " " + value);
  }
})();
