// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// same_texts.js FILES_A -- FILES_B   (issue #2110)
// How many functions of two sets of scripts have the same text: two visits, or two releases of a library. Only functions
// written with the word `function` are looked at, and a brace in a text can cut one short, on both sides alike.
"use strict";
const fs = require("fs"), crypto = require("crypto");
const cut = process.argv.indexOf("--");
const list = (files) => {
  const found = new Map();
  for (const f of files) {
    const t = fs.readFileSync(f, "utf8");
    for (const m of t.matchAll(/function[\s\w$]*\([^()]*\)\{/g)) {
      let depth = 0, i = m.index + m[0].length - 1;
      for (; i < t.length; i++) { const c = t[i]; if (c === "{") depth++; else if (c === "}" && --depth === 0) break; }
      const text = t.slice(m.index, i + 1);
      if (text.length >= 40) found.set(crypto.createHash("md5").update(text).digest("hex"), text.length);
    }
  }
  return found;
};
const a = list(process.argv.slice(2, cut)), b = list(process.argv.slice(cut + 1));
let same = 0, bytes = 0, all = 0;
for (const [k, n] of a) { all += n; if (b.has(k)) { same++; bytes += n; } }
console.log(`${a.size} and ${b.size} functions of 40 characters or more; the same text: ${same} (${(100 * bytes / all).toFixed(1)}% of the characters)`);
