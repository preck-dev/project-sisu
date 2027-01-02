#!/usr/bin/env bash

# Copyright (c) Preck.Dev
# Our Boa fork, topic intl-dates: format, tests, Clippy, Test262 before and after, cost of format.
set -u
export RUSTUP_TOOLCHAIN=1.99.1
out=$JOB_RESULTS
head=ff6650acde25603f583d0a2e62bc04a36980480b
base=fc0089401
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
command -v valgrind > /dev/null || { sudo apt-get update -qq && sudo apt-get install -qq -y valgrind > /dev/null; }
git clone -q https://github.com/Preckster/boa "$RUNNER_TEMP/boa" && cd "$RUNNER_TEMP/boa" || exit 1
git checkout -q "$head" || exit 1
features=annex-b,float16
: > rustfmt.toml
cargo fmt --all
echo "== fmt: $(git status --porcelain -- core | wc -l) files changed"
git diff -- core > "$out/fmt.diff"
git checkout -q -- core

printf '%s\n' \
    'const f = new Intl.DateTimeFormat("en-US", { timeZone: "UTC", hour: "numeric", minute: "2-digit", month: "short", day: "numeric" });' \
    'let n = 0; for (let i = 0; i < 100000; i++) n += f.format(i * 3600000).length; console.log(n);' > "$RUNNER_TEMP/cost-format.js"
printf '%s\n' \
    'let n = 0; for (let i = 0; i < 2000; i++) n += new Date(i * 3600000).toLocaleString("en-US", { timeZone: "UTC" }).length; console.log(n);' > "$RUNNER_TEMP/cost-locale.js"

runtime='boa_runtime = { version = "~0.22.0", path = "core/runtime"'
for side in before after; do
    [ $side = before ] && rev=$base || rev=$head
    git checkout -qf "$rev" || exit 1
    sed -i "s|^${runtime} }|${runtime}, default-features = false }|" Cargo.toml
    cargo build -q --locked --release -p boa_tester --no-default-features --features annex-b,boa_engine/xsum,boa_engine/intl_bundled 2> "$out/build-$side.log" || exit 1
    ./target/release/boa_tester run -O --test262-commit 48221d7c1f7745dc13e420a2e850a248c0b2afb4 -o "$out/t262-$side" > "$out/t262-$side.log" 2>&1 || echo "tester $?"
    cp "$(find "$out/t262-$side" -name latest.json)" "$out/$side.json"
    rm -rf "$out/t262-$side"
    echo "== test262 $side"
    tail -6 "$out/t262-$side.log"
    cargo build -q --locked --release -p boa_cli --no-default-features --features boa_engine/annex-b,boa_engine/intl_bundled 2>> "$out/build-$side.log" || exit 1
    echo "== instructions $side"
    for js in "$RUNNER_TEMP"/cost-*.js; do
        echo "$(basename "$js") $(valgrind --tool=callgrind --callgrind-out-file=/dev/null ./target/release/boa "$js" 2>&1 | grep -o 'Collected : [0-9]*')"
    done
done
git checkout -qf "$head"
echo "== compare"
./target/release/boa_tester compare "$out/before.json" "$out/after.json" | tail -60
echo "== tests"
cargo test --locked -p boa_engine --features $features,intl_bundled > "$out/tests.log" 2>&1
echo "tests exit $?"
grep -E 'panicked|^error|FAILED' -A5 "$out/tests.log" | head -40
grep -E '^test result' "$out/tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'
echo "== clippy"
cargo clippy -q --locked -p boa_engine --features $features,intl_bundled --all-targets -- -D warnings > "$out/clippy.log" 2>&1
echo "clippy exit $?"
head -40 "$out/clippy.log"
