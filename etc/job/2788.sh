#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue 2788: the Boa fork's topic long-comma-list.
# Part 1: format, Clippy, tests, mutants. Part 2: Test262 with the change. Part 3: without.
# On Windows: the tests for deep nesting, in a debug and in a release build.
set -u
export RUSTUP_TOOLCHAIN=1.99.1
rustup toolchain install 1.99.1 --profile minimal -c clippy -c rustfmt >/dev/null 2>&1
head=f49d26cfed06e25cddca1a1e7ab9dcc2e2de64b8
base=00ff4609
git clone -q https://github.com/Preckster/boa "$HOME/boa" && cd "$HOME/boa" || exit 1
git checkout -q "$head" || exit 1
expr=core/parser/src/parser/expression/mod.rs
cur=core/parser/src/parser/cursor/mod.rs
features=annex-b,float16
status=0

if [ "$JOB_SYSTEM" = windows ]; then
    for profile in "" --release; do
        echo "== deep_nesting $profile"
        cargo test $profile --locked -p boa_engine --features $features --test deep_nesting --test stack_is_known || status=1
    done
    exit $status
fi

case "$JOB_PART" in
1)
    echo "== fmt"; cargo fmt --all --check > "$JOB_RESULTS/fmt.diff" 2>&1 || { status=1; cat "$JOB_RESULTS/fmt.diff"; }
    echo "== clippy"; cargo clippy --locked -p boa_parser -p boa_engine --features boa_engine/annex-b,boa_engine/float16 --all-targets -- -D warnings || status=1
    echo "== tests, debug"; cargo test --locked -p boa_engine -p boa_parser --features boa_engine/annex-b,boa_engine/float16 > "$JOB_RESULTS/test.log" 2>&1 || status=1
    grep -E '^test result|FAILED|panicked|^error|overflowed' "$JOB_RESULTS/test.log" | grep -v "ok\. "
    echo "passing test binaries: $(grep -c '^test result: ok' "$JOB_RESULTS/test.log")"
    echo "== deep_nesting, release"; cargo test --release --locked -p boa_engine --features $features --test deep_nesting || status=1
    mutant() {
        echo "== mutant: $1 (a failure is wanted)"
        if git diff --quiet; then echo "NOT APPLIED"; status=1; return; fi
        if cargo test --locked -p boa_engine --features $features --test deep_nesting comma; then echo "SURVIVED"; status=1; else echo "CAUGHT"; fi
        git checkout -q -- core
    }
    sed -i 's|if bottom > stack::MAX_TREE_DEPTH {|if bottom > stack::MAX_TREE_DEPTH * 100 {|' $cur
    mutant "the levels of a list are not counted"
    sed -i 's|&& left == right|\&\& *left == usize::MAX \&\& *right == 0|' $expr
    mutant "no balancing while reading"
    ;;
2 | 3)
    if [ "$JOB_PART" = 3 ]; then git checkout -q "$base" -- $expr $cur; name=before; else name=after; fi
    runtime='boa_runtime = { version = "~0.22.0", path = "core/runtime"'
    sed -i "s|^${runtime} }|${runtime}, default-features = false }|" Cargo.toml
    cargo build -q --locked --release -p boa_tester --no-default-features --features annex-b,boa_engine/xsum,boa_engine/intl_bundled || exit 1
    ./target/release/boa_tester run -O --test262-commit 48221d7c1f7745dc13e420a2e850a248c0b2afb4 -o "$HOME/t262" > "$HOME/t262.log" 2>&1 || status=1
    tail -8 "$HOME/t262.log"
    cp "$(find "$HOME/t262" -name latest.json)" "$JOB_RESULTS/$name.json" || status=1
    ;;
esac
exit $status
