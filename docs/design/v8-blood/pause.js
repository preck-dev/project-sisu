// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The longest time that a script stands still while a large heap is alive: a tree is built and kept, then small objects
// are made for four seconds, a hundredth of the tree is replaced as it goes, and the longest gap between two looks at the
// clock is kept.
(function () {
  "use strict";
  function tree(depth) { return depth === 0 ? { v: 1, a: null, b: null } : { v: depth, a: tree(depth - 1), b: tree(depth - 1) }; }
  for (const depth of [16, 20]) {
    const kept = [];
    for (let i = 0; i < 2; i++) { kept.push(tree(depth - 1)); }
    let longest = 0, over = 0, made = 0, last = Date.now();
    const end = last + 4000;
    while (last < end) {
      for (let i = 0; i < 200; i++) { made += { x: i, y: [i] }.y.length; }
      if (made % 100000 === 0) { kept[made / 100000 % 2].a.a.a.a.a.a = tree(depth - 8); }
      const now = Date.now();
      if (now - last > longest) { longest = now - last; }
      if (now - last > 16) { over++; }
      last = now;
    }
    print("BENCH objects-alive " + Math.pow(2, depth + 1) + " longest " + longest + " ms, over 16 ms " + over + " made " + made);
  }
})();
