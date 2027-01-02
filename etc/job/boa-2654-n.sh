#!/usr/bin/env bash
# Boa fork, topic using: the disposable stacks. Format, Clippy, tests, 3 mutants, Test262 -O.

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

set -u
unset CARGO_TARGET_DIR
export RUSTUP_TOOLCHAIN=1.99.1
out=$JOB_RESULTS
features=annex-b,float16
head=3666332fae15d590fa774e2adbbdf778a0407127
commit=48221d7c1f7745dc13e420a2e850a248c0b2afb4
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
dir=$(mktemp -d "$RUNNER_TEMP/clone.XXXXXX")
trap 'rm -rf "$dir"' EXIT
git clone -q https://github.com/Preckster/boa "$dir/boa" && cd "$dir/boa" || exit 1
git checkout -q "$head" || exit 1

: > rustfmt.toml
cargo fmt --all
rm rustfmt.toml
git diff > "$out/fmt.patch"
echo "== fmt"
git diff --stat
echo "== clippy"
cargo clippy -q --locked -p boa_engine -p boa_string --features boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled --all-targets -- -D warnings > "$out/clippy.log" 2>&1
echo "clippy exit $?"
head -60 "$out/clippy.log"
echo "== tests"
cargo test --locked -p boa_engine --features $features,intl_bundled > "$out/tests.log" 2>&1
echo "tests exit $?"
grep -E 'FAILED|panicked|^error' -A8 "$out/tests.log" | head -80
grep -E '^test result' "$out/tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'

f=core/engine/src/builtins/disposable_stack.rs
cp $f "$dir/stack.rs"
mutant() {
    echo "== mutant: $1 (wants a failure)"
    sed -i "$2" $f
    cmp -s $f "$dir/stack.rs" && echo "MUTANT NOT APPLIED"
    cargo test --locked -p boa_engine --features $features --lib -- disposable_stack 2>&1 |
        grep -E '^test |^test result|^error' | head -12
    cp "$dir/stack.rs" $f
}
mutant "errors are not joined" 's/Ok(JsError::from_opaque(joined.into()))/let _ = joined; Ok(JsError::from_opaque(JsValue::undefined()))/'
mutant "use(null) owes no await" 's/let owed = disposal.needs_await \&\& !disposal.has_awaited;/let owed = false;/'
mutant "dispose in the order of use" 's/resources.iter().rev()/resources.iter()/'

echo "== test262"
runtime='boa_runtime = { version = "~0.22.0", path = "core/runtime"'
sed -i "s|^${runtime} }|${runtime}, default-features = false }|" Cargo.toml
if cargo build -q --locked --release -p boa_tester --no-default-features --features annex-b,boa_engine/xsum,boa_engine/intl_bundled > "$out/build.log" 2>&1; then
    ./target/release/boa_tester run -O --test262-commit $commit -o "$out/t262" > "$out/t262.log" 2>&1 || echo "tester $?"
    tail -5 "$out/t262.log"
    cp "$(find "$out/t262" -name latest.json)" "$out/after.json"
    rm -rf "$out/t262"
else
    echo "build failed"
    tail -20 "$out/build.log"
fi
echo done
