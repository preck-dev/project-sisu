// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// functions.js SHIM FOLDER SITE OUT NAMES...   (issue #2110)
// Runs the recorded scripts of one site in V8 and writes, for each function that ran, a hash of its text and its work:
// characters of source times how often they ran, by V8's block coverage. Functions inside it are not counted with it.
"use strict";
const fs = require("fs"), vm = require("vm"), inspector = require("inspector"), crypto = require("crypto");
const [shim, folder, site, out, ...names] = process.argv.slice(2);
process.on("uncaughtException", () => {});
process.on("unhandledRejection", () => {});
const context = vm.createContext({});
const run = (text, filename) => vm.runInContext(text, context, { filename, timeout: 60000 });
run("globalThis.__site = " + JSON.stringify("https://" + site + "/") + ";", "site");
run(fs.readFileSync(shim, "utf8"), "shim");
const session = new inspector.Session();
session.connect();
const post = (method, params) => { let r; session.post(method, params, (e, v) => { if (e) throw e; r = v; }); return r; };
post("Profiler.enable");
post("Profiler.startPreciseCoverage", { callCount: true, detailed: true });
const hash = (text) => crypto.createHash("sha256").update(text).digest("hex").slice(0, 20);

(async () => {
  for (const name of names) {
    try { run(fs.readFileSync(folder + "/" + name, "utf8"), "S/" + name); } catch (e) {}
    await new Promise(setImmediate);
  }
  try { run("__drain()", "drain"); } catch (e) {}
  for (let i = 0; i < 5; i++) await new Promise(setImmediate);
  const { result } = post("Profiler.takePreciseCoverage");
  const functions = {};
  let all = 0;
  for (const script of result) {
    if (!script.url.startsWith("S/")) continue;
    const text = fs.readFileSync(folder + "/" + script.url.slice(2), "utf8");
    const pieces = [];
    script.functions.forEach((f, number) => f.ranges.forEach((r) =>
      pieces.push({ start: r.startOffset, end: r.endOffset, count: r.count, f: number, own: r.endOffset - r.startOffset })));
    pieces.sort((a, b) => a.start - b.start || b.end - a.end || a.f - b.f);
    const stack = [];
    for (const p of pieces) {
      while (stack.length && stack[stack.length - 1].end <= p.start) stack.pop();
      if (stack.length) stack[stack.length - 1].own -= p.end - p.start;
      stack.push(p);
    }
    const work = {};
    for (const p of pieces) work[p.f] = (work[p.f] || 0) + p.own * p.count;
    script.functions.forEach((f, number) => {
      if (!work[number]) return;
      const { startOffset, endOffset } = f.ranges[0];
      const key = hash(text.slice(startOffset, endOffset)) + ":" + (endOffset - startOffset);
      functions[key] = (functions[key] || 0) + work[number];
      all += work[number];
    });
  }
  fs.writeFileSync(out, JSON.stringify({ all, functions }));
  process.exit(0);
})();
