#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Boa (fork), pull request 166 merged into preck-0.22: Clippy, tests, a probe of random switches.
set -u
export JOB_RESULTS="${JOB_RESULTS:-$OUT}"
out=$JOB_RESULTS
status=0
git clone -q https://github.com/Preckster/boa "$HOME/boa" && cd "$HOME/boa" || exit 1
git fetch -q origin pull/166/head || exit 1
git config user.name review && git config user.email review@example.invalid
git checkout -q 840367e4 && git merge -q --no-edit 5f94fe2815838d88e005793e7598ae42c82f2950 || exit 1
tree=$(git rev-parse 'HEAD^{tree}')
echo "tree $tree"
[ "$tree" = 205292e142b5ce07dab1d4f18b06430fa832a170 ] || { echo "another tree"; exit 1; }
features=annex-b,float16,xsum,intl_bundled
cat >"$HOME/probe.js" <<'PROBE'
// Copyright (c) Preck.Dev
// Random switches, each written twice: with integer literals, and with the same numbers as
// bindings, which are compared one after the other. Both must do the same for every value.
function probe(count, seed) {
    function random(n) {
        seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
        return (seed >>> 8) % n;
    }
    const values = [-1, 0, -0, 0.5, 1.5, -0.5, 2147483647, 2147483648, -2147483648, -2147483649,
        4294967295, 4294967296, 4294967297, 9007199254740993, 1e19, -1e19, 1e300, NaN, Infinity,
        -Infinity, "1", "", 1n, true, false, null, undefined, {}, [2], Symbol.iterator,
        { valueOf() { throw new Error("asked"); } }, new Number(3)];
    const lows = [0, 0, 1, 1, 7, 100, 65530, 2147483630];
    function body(depth, index) {
        const out = ["o += '" + index + ",';"];
        switch (random(11)) {
            case 0: case 1: case 2: out.push("break;"); break;
            case 3: out.push("continue;"); break;
            case 4: out.push("return o + 'r';"); break;
            case 5: out.push("try { o += 't'; break; } finally { o += 'f'; }"); break;
            case 6: out.push("break outer;"); break;
            case 7: out.push("{ let x = " + index + "; fs.push(() => x); }"); break;
            case 8: out.push("yield o;"); break;
            case 9: if (depth < 2) { out.push(one(depth + 1)); } break;
        }
        return out.join(" ");
    }
    // A number behind `@` is the value of a case.
    function one(depth) {
        const low = lows[random(lows.length)];
        const n = 1 + random(12);
        const spread = 1 + random(3);
        const cases = [];
        for (let i = 0; i < n; i++) {
            const value = Math.min(low + random(n * spread), 2147483647);
            cases.push("case @" + value + ": " + (random(4) ? body(depth, i) : ""));
        }
        if (random(3)) {
            cases.splice(random(n + 1), 0, "default: " + body(depth, "d"));
        }
        return "switch (v" + (random(3) ? "" : " + i") + ") { " + cases.join("\n") + " }";
    }
    let checked = 0, wrong = [];
    for (let p = 0; p < count; p++) {
        const text = one(0);
        const numbers = [...new Set([...text.matchAll(/@(\d+)/g)].map((m) => m[1]))];
        const around = (code) => "return function* (v, fs) { let o = ''; outer: for (let i = 0; i < 3; i++) { " +
            code + " o += '.'; } return o + 'e'; }";
        const table = Function(around(text.replace(/@/g, "")))();
        const compared = Function("const " + numbers.map((n) => "c" + n + " = " + n).join() + "; " +
            around(text.replace(/@/g, "c")))();
        const run = (f, v) => {
            const fs = [];
            try { return [...f(v, fs)].join("|") + "#" + fs.map((g) => g()).join(); }
            catch (e) { return e.name; }
        };
        const all = values.concat(...numbers.map((n) => [+n, n - 1, +n + 1, n / 2 + n / 2, +n + 0.25, -n]));
        for (const v of all) {
            checked++;
            const a = run(table, v), b = run(compared, v);
            if (a !== b && wrong.length < 5) {
                wrong.push(String(typeof v) + " " + (typeof v === "number" ? v : "") + ": " + a + " / " + b + "\n" + text);
            }
        }
    }
    return checked + " checked, " + (wrong.length ? "WRONG\n" + wrong.join("\n") : "all the same");
}
PROBE
cat >core/engine/tests/nor_switch.rs <<'RUST'
#![allow(unused_crate_dependencies, missing_docs)]
use boa_engine::{Context, Source};
#[test]
fn random_switches() {
    let probe = std::fs::read_to_string(std::env::var("PROBE").unwrap()).unwrap();
    let mut context = Context::default();
    context.eval(Source::from_bytes(&probe)).unwrap();
    for seed in [7, 2026] {
        let said = context
            .eval(Source::from_bytes(&format!("probe(3000, {seed})")))
            .unwrap()
            .to_string(&mut context)
            .unwrap()
            .to_std_string_escaped();
        println!("PROBE {said}");
        assert!(said.ends_with("all the same"));
    }
}
RUST
export PROBE="$HOME/probe.js"
probe() { cargo test -p boa_engine --features $features --test nor_switch -- --nocapture >"$out/probe-$1.log" 2>&1; local code=$?; echo "probe $1: exit $code"; grep -E -A12 "^error|^PROBE|panicked" "$out/probe-$1.log" | cut -c1-300 | head -30; return $code; }
probe head || status=1
vm=core/engine/src/vm/opcode/control_flow/jump.rs
sed -i 's/\.filter(|number| number\.trunc() == \*number)/.filter(|number| !number.is_nan())/' $vm
git diff --quiet -- $vm && { echo "mutant not applied"; status=1; }
probe mutant && { echo "the probe does not see the mutant"; status=1; }
git checkout -q -- $vm
rm core/engine/tests/nor_switch.rs
cargo fmt --check >"$out/fmt.diff" 2>&1 || { status=1; echo "fmt FAILED"; }
cargo clippy -p boa_engine --all-targets --features $features -- --deny warnings -A clippy::assert_is_empty -A clippy::struct_excessive_bools >"$out/clippy.log" 2>&1 || { status=1; echo "clippy FAILED"; grep -E -A8 "^(warning|error)" "$out/clippy.log" | head -40; }
cargo test -p boa_engine --features $features --no-fail-fast >"$out/test.log" 2>&1 || { status=1; echo "tests FAILED"; }
grep -E "test result|FAILED|panicked|^error" "$out/test.log" | head -50
echo "=== done, status $status"
exit $status
