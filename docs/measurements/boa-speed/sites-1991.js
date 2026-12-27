// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The causes on four sites that are much later on Boa (issue #1991), as small scripts.
// Prints one line for each: the name, the best of five times and a result to compare.
// See docs/design/boa-speed.md, "Four sites that are much later on Boa".

function time(name, f) {
    let best = Infinity, result;
    for (let round = 0; round < 5; round++) {
        const start = Date.now();
        result = f();
        best = Math.min(best, Date.now() - start);
    }
    console.log(name + " " + best + " ms " + result);
}
// A style sheet compiled at run time, as CSS-in-JS libraries do it: a tokenizer of small
// functions over shared variables, one character at a time, then a hash of the text.
(function () {
    let text = "", position = 0, length = 0, character = 0;
    const code = (s, i) => s.charCodeAt(i) | 0;
    const trim = (s) => s.trim();
    const slice = (s, from, to) => s.slice(from, to);
    const peek = () => code(text, position);
    function next() {
        character = position < length ? code(text, position++) : 0;
        return character;
    }
    function identifier(start) {
        while (position < length) {
            const c = peek();
            if (c === 123 || c === 125 || c === 59 || c === 58) break;
            next();
        }
        return trim(slice(text, start, position));
    }
    function compile(source, scope) {
        text = source;
        position = 0;
        length = source.length;
        const out = [];
        let selector = "", declarations = "";
        while (next()) {
            switch (character) {
                case 123: break;
                case 125:
                    out.push(scope + " " + selector + "{" + declarations + "}");
                    selector = "";
                    declarations = "";
                    break;
                case 58: declarations += ":" + identifier(position) ; break;
                case 59: declarations += ";"; break;
                case 10: case 32: break;
                default: {
                    const word = identifier(position - 1);
                    if (peek() === 123) selector = word;
                    else declarations += word;
                }
            }
        }
        return out.join("");
    }
    function hash(h, s) {
        let i = s.length;
        while (i) h = Math.imul(h, 33) ^ s.charCodeAt(--i);
        return h >>> 0;
    }
    const sheet = ".a { color: red; margin: 0 auto; display: flex; }\n".repeat(20) +
        ".button .label { font-weight: 600; padding: 4px 8px; }\n".repeat(20);
    time("css", () => {
        let sum = 0;
        for (let i = 0; i < 40; i++) sum = hash(sum | 5381, compile(sheet, ".c" + i));
        return sum;
    });
})();
// A byte-code loop as obfuscators write it (60 cases) and a small switch over tags.
(function () {
    const cases = [];
    for (let i = 0; i < 60; i++) cases.push(`case ${i}: a = (a + ${i}) | 0; break;`);
    const machine = new Function("code", `let a = 0, U = -1; while (true) { switch (code[++U]) { ${cases.join(" ")} default: return a; } }`);
    const code = [];
    for (let i = 0; i < 200000; i++) code.push((i * 37) % 60);
    code.push(-1);
    time("machine", () => { let r; for (let k = 0; k < 3; k++) r = machine(code); return r; });
    const tags = new Function("t", "switch (t) { case 0: return 1; case 1: return 2; case 2: return 3; case 3: return 4; case 4: return 5; case 5: return 6; default: return 0; }");
    time("tags", () => { let s = 0; for (let i = 0; i < 600000; i++) s += tags(i % 7); return s; });
})();
// Many short-lived objects beside a tree that stays: what a page that renders does.
(function () {
    const kept = [];
    for (let i = 0; i < 200000; i++) kept.push({ id: i, props: { name: "n" + i }, children: [] });
    time("churn", () => {
        let sum = 0;
        for (let i = 0; i < 600000; i++) {
            const node = { key: i, props: { index: i, list: [i, i + 1] }, ref: null };
            sum = (sum + node.props.list[1]) | 0;
        }
        return sum + kept.length;
    });
})();
// A consent banner that notes a choice for each of many vendors: for each one it searches the
// growing list of "number:choice" texts with a function of the page, and makes the texts anew.
(function () {
    time("consent", () => {
        const list = [];
        for (let pass = 0; pass < 2; pass++) {
            for (let id = 1; id <= 800; id++) {
                const at = list.findIndex((e) => e.includes(id.toString() + ":true") || e.includes(id.toString() + ":false"));
                if (at > -1) list[at] = id.toString() + ":" + (pass > 0);
                else list.push(id.toString() + ":" + (pass > 0));
            }
        }
        return list.length;
    });
})();
