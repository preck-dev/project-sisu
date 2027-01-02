// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Runs before the scripts of every page and frame (servoshell's `--userscripts`) and writes down which
// of the names in MISSING a script asks for. `visit.py` puts the list in the place of the word below.
//
// A name that an object does not have is looked up along its prototypes to the end. The last one before
// `Object.prototype` gets a proxy as its parent, which sees the question and answers truthfully that
// there is nothing. So `typeof name`, `"name" in object` and `object.name` are all seen, and the page
// goes the way it goes without the probe. Each question is printed once for each page or frame:
//
//   PROBE2704 <top|frame> <get|has|call> <what was asked> <name>

(() => {
  const MISSING = "MISSING_NAMES";
  const mark = Symbol.for("probe2704");
  if (globalThis[mark]) return;
  // Quiet to the end of this script: what it looks up itself is no question of the page.
  const store = { rules: [], size: 0, quiet: true };
  Object.defineProperty(globalThis, mark, { value: store });

  const names = new Set(MISSING.names);
  const said = new Set();
  const log = console.log.bind(console);
  const text = Object.prototype.toString;
  const where = (() => {
    try {
      return window.top === window ? "top" : "frame";
    } catch {
      return "frame";
    }
  })();
  let busy = false;
  function say(kind, what, name) {
    const key = kind + "\t" + what + "\t" + name;
    if (busy || store.quiet || said.has(key) || said.size > 3000) return;
    said.add(key);
    busy = true;
    try {
      log("PROBE2704\t" + where + "\t" + key);
    } finally {
      busy = false;
    }
  }
  function label(receiver, otherwise) {
    try {
      if (typeof receiver === "function") return "static " + receiver.name;
      return text.call(receiver).slice(8, -1);
    } catch {
      return otherwise;
    }
  }
  const ends = new WeakSet();
  function watch(last, parent, otherwise, always) {
    const end = new Proxy(Object.create(parent), {
      get(target, name, receiver) {
        if (typeof name === "string" && names.has(name) && !(name in parent)) say("get", always || label(receiver, otherwise), name);
        return Reflect.get(target, name, receiver);
      },
      has(target, name) {
        const there = Reflect.has(target, name);
        if (!there && typeof name === "string" && names.has(name)) say("has", otherwise, name);
        return there;
      },
    });
    ends.add(end);
    try {
      Object.setPrototypeOf(last, end);
    } catch {
      // An object whose prototype cannot change is not watched.
    }
  }
  function rootOf(object, end) {
    for (let o = object, i = 0; o && i < 12; i++) {
      const up = Object.getPrototypeOf(o);
      // One proxy for each chain: a second would say everything twice and slow the page down.
      if (ends.has(up)) return null;
      if (up === end) return o;
      o = up;
    }
    return null;
  }
  function at(path) {
    return path.split(".").reduce((o, n) => (o === undefined || o === null ? undefined : o[n]), globalThis);
  }
  for (const path of ["EventTarget", ...MISSING.proto]) {
    const root = typeof at(path) === "function" && rootOf(at(path).prototype, Object.prototype);
    if (root) watch(root, Object.prototype, path);
  }
  for (const path of MISSING.stat) {
    const object = at(path);
    if (typeof object === "function") {
      const root = rootOf(object, Function.prototype);
      if (root) watch(root, Function.prototype, "static " + path);
    } else if (object) {
      const root = rootOf(object, Object.prototype);
      if (root) watch(root, Object.prototype, "static " + path, "static " + path);
    }
  }

  // Questions that are answered with a value: what they were asked, when the answer was no.
  function after(object, name, seen) {
    const original = object && object[name];
    if (typeof original !== "function") return;
    const wrapped = {
      [name](...args) {
        const answer = Reflect.apply(original, this, args);
        try {
          seen(answer, args);
        } catch {
          // What the probe cannot read is not counted.
        }
        return answer;
      },
    }[name];
    Object.defineProperty(object, name, { value: wrapped, writable: true, configurable: true, enumerable: true });
  }
  const short = (args) => JSON.stringify(args.map((a) => String(a).slice(0, 160)));
  after(globalThis.CSS, "supports", (answer, args) => answer || say("call", "CSS.supports", short(args)));
  after(globalThis, "matchMedia", (answer, args) => /not all/.test(answer.media) && say("call", "matchMedia", short(args)));
  after(globalThis.MediaSource, "isTypeSupported", (answer, args) => answer || say("call", "MediaSource.isTypeSupported", short(args)));
  after(globalThis.HTMLMediaElement?.prototype, "canPlayType", (answer, args) => answer || say("call", "canPlayType", short(args)));
  after(globalThis.HTMLCanvasElement?.prototype, "getContext", (answer, args) => answer || say("call", "getContext", short(args.slice(0, 1))));
  const keep = (rule) => {
    rule = String(rule);
    if (store.size + rule.length > 3000000) return;
    store.size += rule.length;
    store.rules.push(rule);
  };
  after(globalThis.CSSStyleSheet?.prototype, "replaceSync", (_, args) => keep(args[0]));
  after(globalThis.CSSStyleSheet?.prototype, "replace", (_, args) => keep(args[0]));
  // A rule that is refused throws, so this one is written down before it is asked for.
  const insert = globalThis.CSSStyleSheet?.prototype.insertRule;
  if (insert) {
    CSSStyleSheet.prototype.insertRule = function insertRule(...args) {
      keep(args[0]);
      return Reflect.apply(insert, this, args);
    };
  }
  store.quiet = false;
})();
