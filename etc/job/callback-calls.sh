#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Issue 2082: the cost of a call from an array method into a function of the page, without the feature `trace`.
# base = preck-0.22, one = the first change, head = both.
set -u
out=$JOB_RESULTS
work=$out/../callback-work
mkdir -p "$out" "$work" && cd "$work" || exit 1
base=3c3e57c3d74add35e5cb65a306c1ded5146289ee
one=ff70e0b41ec2d5c3936a385449a28d99387619bf
head=c45ee99c3dcb2ed3c90fa0ae803c9b8234518c5d
git clone -q https://github.com/Preckster/boa src || exit 1
cd src || exit 1
export CARGO_TARGET_DIR=$work/target

cat >"$work/bench.rs" <<'EOF'
//! Runs one script, with the engine's features as the browser has them.
use boa_engine::{Context, JsValue, NativeFunction, Source, js_string};

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let text = std::fs::read(path).expect("readable");
    let mut context = Context::default();
    context
        .register_global_builtin_callable(
            js_string!("print"),
            1,
            NativeFunction::from_fn_ptr(|_, args, context| {
                let mut line = Vec::new();
                for arg in args {
                    line.push(arg.to_string(context)?.to_std_string_escaped());
                }
                println!("{}", line.join(" "));
                Ok(JsValue::undefined())
            }),
        )
        .expect("new name");
    if let Err(error) = context.eval(Source::from_bytes(&text)) {
        println!("ERROR {error}");
        std::process::exit(1);
    }
}
EOF

cat >"$work/bench.body" <<'EOF'
(function () {
    const a = [];
    for (let i = 0; i < N; i++) a.push((i * 7919) % N);
    function small(x) { return x < 0; }
    function add(s, x) { return s; }
    function order(x, y) { return x - y; }
    const cases = {
        none: () => 0,
        inline: () => { let n = 0; for (let i = 0; i < a.length; i++) if (a[i] < 0) n++; return n; },
        script: () => { let n = 0; for (let i = 0; i < a.length; i++) if (small(a[i], i, a)) n++; return n; },
        indexOf: () => a.indexOf(-1),
        forEach: () => a.forEach(small),
        map: () => a.map(small).length,
        filter: () => a.filter(small).length,
        some: () => a.some(small),
        every: () => a.every((x) => x >= 0),
        reduce: () => a.reduce(add, 0),
        find: () => a.find(small),
        findIndex: () => a.findIndex(small),
        sort: () => a.slice().sort(order).length,
        closure: () => a.map((x) => () => x).length,
        consent: () => {
            const list = [];
            for (let pass = 0; pass < 2; pass++) {
                for (let id = 1; id <= 800; id++) {
                    const at = list.findIndex((e) => e.includes(id.toString() + ":true") || e.includes(id.toString() + ":false"));
                    if (at > -1) list[at] = id.toString() + ":" + (pass > 0);
                    else list.push(id.toString() + ":" + (pass > 0));
                }
            }
            return list.length;
        },
    };
    const run = cases[CASE];
    let result;
    const start = Date.now();
    for (let r = 0; r < REPS; r++) result = run();
    print(CASE, Date.now() - start, String(result));
})();
EOF
names="none inline script indexOf forEach map filter some every reduce find findIndex sort closure consent"

echo "== build"
for side in base one head; do
    git checkout -q ${!side} || exit 1
    mkdir -p core/engine/examples && cp "$work/bench.rs" core/engine/examples/callback_bench.rs
    CARGO_PROFILE_RELEASE_STRIP=none CARGO_PROFILE_RELEASE_DEBUG=1 cargo build --release -p boa_engine \
        --example callback_bench --features annex-b,intl_bundled,xsum >"$out/build-$side.log" 2>&1 \
        || { tail -40 "$out/build-$side.log"; exit 1; }
    cp "$CARGO_TARGET_DIR/release/examples/callback_bench" "$work/run-$side"
    rm core/engine/examples/callback_bench.rs
    echo "built $side"
done

echo "== times (ms; N=100000, 20 passes; consent once)"
for round in 1 2 3 4 5; do
    for name in $names; do
        reps=20; [ $name = consent ] && reps=1
        { echo "const CASE='$name', N=100000, REPS=$reps;"; cat "$work/bench.body"; } >"$work/case.js"
        for side in base one head; do
            echo "$side $round $(timeout 600 "$work/run-$side" "$work/case.js")"
        done
    done
done | tee "$out/times.txt"

echo "== instructions (callgrind; N=20000, 1 pass)"
sudo apt-get install -y -q valgrind >"$out/apt.log" 2>&1 || { sudo apt-get update -q && sudo apt-get install -y -q valgrind; } >>"$out/apt.log" 2>&1
for name in $names; do
    { echo "const CASE='$name', N=20000, REPS=1;"; cat "$work/bench.body"; } >"$work/case.js"
    for side in base one head; do
        valgrind --tool=callgrind --callgrind-out-file="$work/cg.$side.$name" "$work/run-$side" "$work/case.js" >/dev/null 2>"$work/vg.log"
        echo "$side $name $(grep -o 'Collected : [0-9]*' "$work/vg.log" | awk '{print $3}')"
    done
done | tee "$out/instructions.txt"
for side in base head; do
    for name in script findIndex consent; do
        callgrind_annotate --inclusive=yes "$work/cg.$side.$name" 2>/dev/null | head -45 >"$out/incl-$side-$name.txt"
        callgrind_annotate "$work/cg.$side.$name" 2>/dev/null | head -45 >"$out/self-$side-$name.txt"
    done
done

echo "== fmt"
git checkout -q $head || exit 1
cargo fmt --all --check >"$out/fmt.diff" 2>&1; echo "fmt: status $?"
echo "== tests"
cargo test -p boa_engine >"$out/test.log" 2>&1; echo "tests: status $?"
grep "test result\|panicked\|FAILED" "$out/test.log" | head -40
echo "== clippy"
cargo clippy -p boa_engine --all-targets >"$out/clippy.log" 2>&1; echo "clippy: status $?"
grep -A8 "^error\|^warning: [a-z]" "$out/clippy.log" | grep -v "unused workspace\|missing .\[lints\]\|generated" | head -30

echo "== mutants (each must fail)"
ops=core/engine/src/object/operations.rs
mutant() {
    cargo test -p boa_engine --lib builtins::array >"$out/mutant-$1.log" 2>&1
    echo "mutant $1: status $?"
    grep "test result\|panicked" "$out/mutant-$1.log" | head -4
    git checkout -q -- core
}
sed -i 's|        self.stack.extend(values);|        self.stack.extend(values.into_iter().rev());|' core/engine/src/vm/mod.rs
git diff --stat; mutant arguments-reversed
sed -i 's|        context.vm.drop_frame();\n||; s|^        context.vm.drop_frame();$|        // no pop|' $ops
git diff --stat; mutant frame-kept

echo "== test262"
for side in base head; do
    git checkout -q ${!side} || exit 1
    cargo run --release --bin boa_tester -- run -O -o "$work/t262-$side" >"$out/t262-$side.log" 2>&1
    echo "test262 $side: status $?"
done
result() { find "$work/t262-$1" -name latest.json | head -1; }
cargo run --release --bin boa_tester -- compare "$(result base)" "$(result head)" 2>&1 | grep -v Compiling | tail -20 | tee "$out/compare.txt"
echo "== done"
