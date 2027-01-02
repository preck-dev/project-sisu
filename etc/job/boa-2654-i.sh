#!/usr/bin/env bash
# Boa fork, topic duplicate-named-groups (it holds intl-enumeration).

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

set -u
unset CARGO_TARGET_DIR
export RUSTUP_TOOLCHAIN=1.99.1
out=$JOB_RESULTS
base=00ff4609a65db5c5923f09c3d2ff05520ae2345f
dup=5741e7120bc2e4e17c9ed1e64ad81921ce31b70b
features=annex-b,float16
commit=48221d7c1f7745dc13e420a2e850a248c0b2afb4
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
# Outside the tree of the machine, or cargo fmt takes the clone for a part of it.
dir=$(mktemp -d "$RUNNER_TEMP/clone.XXXXXX")
trap 'rm -rf "$dir"' EXIT
git clone -q https://github.com/Preckster/boa "$dir/boa" && cd "$dir/boa" || exit 1
git checkout -q "$dup" || exit 1

: > rustfmt.toml
echo "== fmt"
cargo fmt --all --check > "$out/fmt.log" 2>&1
echo "fmt exit $?"
head -20 "$out/fmt.log"
rm rustfmt.toml
echo "== clippy"
cargo clippy -q --locked -p boa_engine --features $features,intl_bundled --all-targets -- -D warnings > "$out/clippy.log" 2>&1
echo "clippy exit $?"
tail -20 "$out/clippy.log"
echo "== tests"
cargo test --locked -p boa_engine --features $features,intl_bundled > "$out/tests.log" 2>&1
echo "tests exit $?"
grep -E 'FAILED|panicked|^error' -A5 "$out/tests.log" | head -40
grep -E '^test result' "$out/tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'
grep -E '^test (the_group|back_references|a_back_reference)' "$out/tests.log"

echo "== mutant: parse.rs as before (want a failure)"
git checkout -q "$base" -- vendor/regress/src/parse.rs
cargo test --locked -p boa_engine --features $features --test duplicate_group_names 2>&1 | grep -E '^test |^test result|^error|left:' | tail -8
git checkout -q "$dup" -- vendor/regress/src/parse.rs

echo "== test262"
runtime='boa_runtime = { version = "~0.22.0", path = "core/runtime"'
sed -i "s|^${runtime} }|${runtime}, default-features = false }|" Cargo.toml
if cargo build -q --locked --release -p boa_tester --no-default-features --features annex-b,boa_engine/xsum,boa_engine/intl_bundled > "$out/build.log" 2>&1; then
    ./target/release/boa_tester run -O --test262-commit $commit -o "$out/t262" > "$out/t262.log" 2>&1 || echo "tester $?"
    tail -5 "$out/t262.log"
    cp "$(find "$out/t262" -name latest.json)" "$out/dup.json"
    rm -rf "$out/t262"
else
    echo "build failed"
    tail -20 "$out/build.log"
fi
echo done
