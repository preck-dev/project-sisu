// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Does in V8's shell (d8) what `preck-js-measure` does with Boa and SpiderMonkey, and prints the same lines:
//   d8 [FLAGS] drive.js -- PRELUDES [--after EXPRESSION] -- FILES
// Each file runs in a task of its own, so its time ends when the promise jobs that it left are done.
(function () {
  "use strict";
  const g = globalThis;
  const args = Array.from(g.arguments);
  const out = g.print, load = g.load, later = g.setTimeout, clock = g.performance, evaluate = g.eval;
  const now = () => clock.now();
  // What the shell has and the two other programs do not: a script must not find it.
  for (const name of ["print", "printErr", "write", "writeFile", "read", "readbuffer", "readline", "load", "quit", "Worker", "d8",
    "Realm", "testRunner", "arguments", "performance", "setTimeout", "clearTimeout", "os", "async_hooks", "version", "console"]) {
    delete g[name];
  }
  const split = args.indexOf("--");
  const preludes = args.slice(0, split), files = args.slice(split + 1);
  const at = preludes.indexOf("--after");
  const after = at < 0 ? null : preludes.splice(at, 2)[1];
  for (const name of preludes) { load(name); }
  out("ENGINE\td8");
  let next = 0;
  function step() {
    const last = next === files.length;
    if (last && after === null || next > files.length) { return; }
    const name = last ? "after" : files[next].replace(/^.*\//, "");
    next++;
    let kind = "ok", error = "", value;
    const start = now();
    try {
      if (last) { value = evaluate(after); } else { load(files[next - 1]); }
    } catch (e) {
      kind = "threw";
      try { error = String(e).replace(/\s/g, " ").slice(0, 100); } catch (f) { error = "?"; }
    }
    later(function () {
      out("RESULT\t" + name + "\t" + kind + "\t" + (now() - start).toFixed(3) + "\t-\t" + error + "\t-");
      if (last) { String(value).split("\n").forEach((line) => out("PRINT\t" + line)); }
      step();
    }, 0);
  }
  step();
})();
