#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Boa (fork) before and after the topic switch-table: times, tests, Clippy, format, Test262.
set -u
out="$JOB_RESULTS"
git clone -q https://github.com/Preckster/boa "$HOME/boa" && cd "$HOME/boa" || exit 1
git checkout -q topic/switch-table && git log -1 --oneline
cat > bench.js <<'EOF'
// A byte-code loop as obfuscators write it (60 cases) and a small switch over tags.
if (typeof console === "undefined") globalThis.console = { log: print };
function time(name, f) {
    let best = Infinity, result;
    for (let round = 0; round < 5; round++) {
        const start = Date.now();
        result = f();
        best = Math.min(best, Date.now() - start);
    }
    console.log(name + " " + best + " ms " + result);
}
const cases = [];
for (let i = 0; i < 60; i++) cases.push(`case ${i}: a = (a + ${i}) | 0; break;`);
const machine = new Function("code", `let a = 0, U = -1; while (true) { switch (code[++U]) { ${cases.join(" ")} default: return a; } }`);
const code = [];
for (let i = 0; i < 200000; i++) code.push((i * 37) % 60);
code.push(-1);
time("machine", () => { let r; for (let k = 0; k < 3; k++) r = machine(code); return r; });
const tags = new Function("t", "switch (t) { case 0: return 1; case 1: return 2; case 2: return 3; case 3: return 4; case 4: return 5; case 5: return 6; default: return 0; }");
time("tags", () => { let s = 0; for (let i = 0; i < 600000; i++) s += tags(i % 7); return s; });
EOF
git worktree add -q ../boa-base origin/preck-0.22 || exit 1
(cd ../boa-base && cargo build --release -p boa_cli >"$out/base.log" 2>&1) || { tail -30 "$out/base.log"; exit 1; }
cargo build --release -p boa_cli >"$out/build.log" 2>&1 || { tail -60 "$out/build.log"; exit 1; }
{
    echo "== before"; ../boa-base/target/release/boa bench.js
    echo "== after"; target/release/boa bench.js
    echo "== SpiderMonkey (shell of Firefox nightly): compilers on, then interpreters only"
    curl -fsSL -o js.zip https://ftp.mozilla.org/pub/firefox/nightly/latest-mozilla-central/jsshell-linux-x86_64.zip && unzip -q -o js.zip -d jsshell
    LD_LIBRARY_PATH=jsshell jsshell/js bench.js
    LD_LIBRARY_PATH=jsshell jsshell/js --no-ion --no-baseline bench.js
} 2>&1 | tee "$out/bench.txt"
status=0
cargo fmt --check >"$out/fmt.diff" 2>&1 || { status=1; echo "fmt FAILED"; head -60 "$out/fmt.diff"; }
cargo clippy -p boa_engine --all-targets -- --deny warnings >"$out/clippy.log" 2>&1 || { status=1; echo "clippy FAILED"; grep -E -A14 "^(warning|error)" "$out/clippy.log" | head -80; }
cargo test -p boa_engine --features annex-b,float16,xsum >"$out/test.log" 2>&1 || { status=1; echo "test FAILED"; }
grep -E "test result|FAILED|panicked|failed|^error" "$out/test.log" | head -40
cargo run --release --bin boa_tester -- run -s test/language/statements/switch -v >"$out/test262.log" 2>&1 || { status=1; echo "test262 did not run"; }
tail -30 "$out/test262.log"
exit $status
