#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# #2681: formatting, Clippy and the engine's tests on the fork's merged head.
set -u
HEAD_SHA=$(printf %s 0382942af)
git clone -q https://github.com/Preckster/boa ../fork && cd ../fork || exit 1
git checkout -q "$HEAD_SHA" || exit 1
git log -1 --oneline
export RUSTUP_TOOLCHAIN=1.99.1
rustup toolchain install 1.99.1 --profile minimal -c clippy -c rustfmt > "$OUT/rustup.log" 2>&1 || { tail -5 "$OUT/rustup.log"; exit 1; }
status=0
cargo fmt --all --check > "$OUT/fmt.log" 2>&1; f=$?
cargo clippy -p boa_engine --features annex-b,float16 --all-targets -- -D warnings > "$OUT/clippy.log" 2>&1; c=$?
cargo test --no-fail-fast -p boa_engine --features annex-b,float16 > "$OUT/tests.log" 2>&1; t=$?
{
    echo "fmt exit $f, clippy exit $c, tests exit $t"
    grep -E '^test result' "$OUT/tests.log" | awk '{p+=$4; q+=$6} END {print "tests " p " passed, " q " failed"}'
    grep -E '\.\.\. FAILED|^error|panicked at' "$OUT/tests.log" "$OUT/clippy.log" | head -20
} | tee "$OUT/summary.txt"
[ "$f$c$t" = 000 ]
