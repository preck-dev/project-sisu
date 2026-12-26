#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# The fork's topic eval-call-place on today's preck-0.22: tests, Clippy, format, and some more places (issue #1956).
set -o nounset
R="${JOB_RESULTS}"
git clone -q -b topic/eval-call-place https://github.com/Preckster/boa /tmp/boa-fork
cd /tmp/boa-fork || exit 1
git rev-parse HEAD
git merge-base --is-ancestor origin/preck-0.22 HEAD && echo "holds preck-0.22 $(git rev-parse origin/preck-0.22)"
f="--features annex-b,intl_bundled,float16,xsum"
status=0

# shellcheck disable=SC2086
cargo test -p boa_engine $f > "$R/test.log" 2>&1 || status=1
echo "tests: $status"
grep -E 'test result|panicked|^error|FAILED' "$R/test.log"

cargo test -p insta-bytecode > "$R/insta.log" 2>&1 || { status=1; echo "insta failed"; }
grep -E 'test result|^error' "$R/insta.log"

# shellcheck disable=SC2086
cargo clippy -p boa_engine $f --lib --tests -- --deny warnings > "$R/clippy.log" 2>&1 || { status=1; echo "clippy failed"; }
grep -E -A8 '^error' "$R/clippy.log" | head -60

cargo fmt --check > "$R/fmt.log" 2>&1 || { status=1; echo "fmt failed"; head -30 "$R/fmt.log"; }

probe() {
    cat >> core/engine/src/error/tests.rs <<'EOF'

/// Where an error of a direct `eval` is, in places that the topic's own test leaves out.
#[test]
fn probe_eval_places() {
    for code in [
        "function f() {}\n  f(eval('missing'));",
        "function f() {}\n  f(1, eval('missing'), 2);",
        "function f() {}\nfunction g() { missing }\n  f(g());",
        "  eval('missing')();",
        "eval('1');\n  missing();",
        "function h() { throw new Error('x') }\neval('1') + h();",
        "with ({}) {\n  eval('missing');\n}",
        "(eval)('missing');",
        "function k() { return eval('missing'); }\nk();",
        "eval(\n  missing);",
        "try { eval('missing') } catch {}\n  missing;",
    ] {
        let mut context = Context::default();
        let source = Source::from_bytes(code).with_path(Path::new("test.js"));
        let error = context.eval(source).expect_err("the code throws").to_string();
        println!("PROBE {code:?}\n{error}\n");
    }
}
EOF
    # shellcheck disable=SC2086
    cargo test -p boa_engine $f --lib probe_eval_places -- --nocapture > "$R/$1.log" 2>&1
    echo "== $1"
    grep -E '^PROBE|^    at |^error|test result' "$R/$1.log"
}
probe probe-head
git checkout -q -- core
git checkout -q origin/preck-0.22
probe probe-base
exit "$status"
