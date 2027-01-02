// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Nested repetitions in Boa: `compare` prints the results of random patterns (to be compared with
//! another engine), `slow` the times of long searches.
use boa_engine::{Context, JsValue, NativeFunction, Source, js_string};

const COMPARE: &str = r####"
var s = 0x2654abcd | 0;
function below(n) { s ^= s << 13; s ^= s >>> 17; s ^= s << 5; return (s >>> 0) % n; }
function pick(a) { return a[below(a.length)]; }
var atoms = ['a', 'b', 'A', 'k', 's', '-', ' ', '0', '_', '.', '\\d', '\\D', '\\w', '\\W', '\\s', '\\S',
  '[ab]', '[^ab]', '[a-c\\d]', '[^\\s\\w]', '[Z-a]', '[\\w.-]', '[^\\w]', '\\x41', '\\u0062', '\\.', '\\/', '[\\]^-]'];
var checks = ['^', '$', '\\b', '\\B'];
var quants = ['*', '+', '?', '{2}', '{1,3}', '{2,}', '{0,2}', '*?', '+?', '??', '{1,3}?'];
function seq(depth, solid, cap) {
  var n = 1 + below(3), must = solid ? below(n) : -1, r = '';
  for (var i = 0; i < n; i++) {
    if (below(12) === 0) r += pick(checks);
    if (depth < 3 && below(3) === 0) {
      // A repeated group: never empty, no captures.
      r += '(?:' + alts(depth + 1, true, false) + ')' + (i === must ? pick(['+', '{1,3}', '+?', '{2,}']) : pick(quants));
    } else if (cap && below(5) === 0) {
      r += '(' + alts(depth + 1, i === must, true) + ')';
    } else {
      r += pick(atoms) + (i === must ? pick(['', '', '+', '+?', '{1,3}']) : below(2) ? pick(quants) : '');
    }
  }
  return r;
}
function alts(depth, solid, cap) {
  var r = seq(depth, solid, cap);
  while (below(4) === 0) r += '|' + seq(depth, solid, cap);
  return r;
}
var letters = ['a', 'a', 'a', 'b', 'b', 'A', 'k', 'K', 's', 'S', '-', '.', ' ', '0', '9', '_', '/', ']', '^', '\n', '\r', '\t',
  '\xA0', '\x85', '\xB5', '\xDF', '\xE9', '\xFF', '\0'];
function text() {
  var n = below(22), r = '', few = below(2) ? 5 : letters.length;
  while (n--) r += letters[below(few)];
  return r;
}
function show(m) { return m && [m.index, unhole(m)]; }
function make(i) {
  var c = { i: i, p: alts(0, false, true), f: pick(['', '', 'i', 's', 'u', 'iu', 'is']), t: [] };
  for (var j = 0; j < 4; j++) { var t = text(); c.t.push([t, below(t.length + 2)]); }
  return c;
}
function unhole(a) { return a && Array.from(a, function (x) { return x === undefined ? null : x; }); }
function work(c) {
  var p = c.p, f = c.f, line = [], head = c.i + ' ' + JSON.stringify([p, f]) + ' ';
  try { new RegExp(p, f); } catch (e) { return head + e.name; }
  c.t.forEach(function (pair) {
    var t = pair[0], at = pair[1];
    var g = new RegExp(p, f + 'g'), y = new RegExp(p, f + 'y'), d = new RegExp(p, f + 'd');
    g.lastIndex = at; y.lastIndex = at;
    var dm = d.exec(t);
    line.push(show(g.exec(t)), g.lastIndex, show(y.exec(t)), y.lastIndex, dm && unhole(dm.indices),
      t.replace(g, '<$&|$1|$`>'), unhole(t.split(new RegExp(p, f), 9)), t.search(d), Array.from(t.matchAll(g), show));
  });
  return head + JSON.stringify(line);
}
if (typeof print === 'function') for (var i = 0; i < 20000; i++) print(work(make(i)));
"####;

const SLOW: &str = r####"
var s = 77;
function below(n) { s ^= s << 13; s ^= s >>> 17; s ^= s << 5; return (s >>> 0) % n; }
var part = ''; for (var i = 0; i < 4096; i++) part += 'ab'[below(2)];
function time(source, t) {
  var re = new RegExp(source), a = Date.now(), r = re.test(t), b = Date.now();
  print(source + ' ' + t.length + ' letters: ' + (b - a) + ' ms, ' + r);
}
[4, 32, 255].forEach(function (k) {
  var t = part.repeat(k);
  time('(?:a+)+c', t);
  time('(?:[ab]*a[ab]{100})+c', t);
  time('(?:[ab]*a[ab]{900})+c', t);
  time('(?:[ab]*a[ab]{900}){2}c', t);
  time('(?:[ab]*a[ab]{900}){4}c', t);
  time('(?:[ab]{1,900}){4}c', t);
  time('((?:[ab]*a[ab]{900}){4})c', t);
  time('(?:[ab]*a[ab]{900}){9}c', t);
});
function many(name, source) {
  var a = Date.now();
  for (var i = 0; i < 300; i++) new RegExp(source(i));
  print('300 made, ' + name + ': ' + (Date.now() - a) + ' ms');
}
many('large', function (i) { return '(?:[ab]*a[ab]{' + (600 + i) + '}){4}c'; });
many('small', function (i) { return '(?:\\w+\\s?)+x' + i; });
many('small, not nested', function (i) { return '(?:\\w\\s?)x' + i; });
"####;

fn main() {
    let text = match std::env::args().nth(1).as_deref() {
        Some("compare") => COMPARE,
        Some("slow") => SLOW,
        _ => panic!("compare or slow"),
    };
    let mut context = Context::default();
    context
        .register_global_builtin_callable(
            js_string!("print"),
            1,
            NativeFunction::from_fn_ptr(|_, args, context| {
                for arg in args {
                    println!("{}", arg.to_string(context)?.to_std_string_escaped());
                }
                Ok(JsValue::undefined())
            }),
        )
        .expect("new name");
    if let Err(error) = context.eval(Source::from_bytes(text)) {
        println!("ERROR {error}");
        std::process::exit(1);
    }
}
