// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The body of a function: every name that a page can reach from `window`. Run in ours and in Firefox on
// the same empty page; what only Firefox has is what `probe.js` listens for.
//
//   globals  names on the window and its prototypes
//   proto    names on the prototype of each interface, without those of its parents
//   parent   the parent of each interface
//   stat     names on constructors and on namespaces such as `CSS` and `Intl`

const out = { globals: [], proto: {}, parent: {}, stat: {} };
const own = (o) => Object.getOwnPropertyNames(o);
const found = new Set();
for (let o = window; o; o = Object.getPrototypeOf(o)) for (const n of own(o)) found.add(n);
out.globals = [...found].filter((n) => !/^[0-9]+$/.test(n));

// A namespace is a plain object, or has an empty one between itself and `Object.prototype`.
function plain(value) {
  const up = Object.getPrototypeOf(value);
  return up === Object.prototype || (up && !own(up).length && Object.getPrototypeOf(up) === Object.prototype);
}
function visit(path, value, deep) {
  if (typeof value === "function") {
    const statics = own(value).filter((n) => !["length", "name", "prototype", "arguments", "caller"].includes(n));
    const prototype = Object.getOwnPropertyDescriptor(value, "prototype")?.value;
    if (statics.length || prototype) out.stat[path] = statics;
    if (!prototype || typeof prototype !== "object") return;
    out.proto[path] = own(prototype).filter((n) => n !== "constructor");
    const parent = Object.getPrototypeOf(prototype);
    const up = parent && Object.getOwnPropertyDescriptor(parent, "constructor")?.value;
    out.parent[path] = typeof up === "function" && up !== Object ? up.name : null;
  } else if (deep && value && typeof value === "object" && plain(value)) {
    out.stat[path] = own(value);
    for (const n of out.stat[path]) {
      if (/^[A-Z][a-z]/.test(n)) visit(path + "." + n, value[n], false);
    }
  }
}
for (const name of out.globals) {
  if (["window", "self", "frames", "parent", "top", "globalThis"].includes(name)) continue;
  let value;
  try {
    value = window[name];
  } catch {
    continue;
  }
  if (/^[A-Z]/.test(name) || name === "console") visit(name, value, true);
}
return out;
