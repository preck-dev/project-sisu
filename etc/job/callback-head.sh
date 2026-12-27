#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Issue 2082: fmt, tests and Clippy of the engine at the head of the fork branch, with the browser's features.
set -u
out=$JOB_RESULTS
work=$out/../callback-head
mkdir -p "$out" "$work" && cd "$work" || exit 1
head=01de93cbc889568a9db8f42818cc56a4e20de830
git clone -q https://github.com/Preckster/boa src || exit 1
cd src || exit 1
git checkout -q $head || exit 1
features=annex-b,intl_bundled,xsum
failed=0
cargo fmt --all --check >"$out/fmt.diff" 2>&1; s=$?; echo "fmt: status $s"; [ $s = 0 ] || failed=1
cargo test -p boa_engine --features $features >"$out/test.log" 2>&1; s=$?; echo "tests: status $s"; [ $s = 0 ] || failed=1
grep "test result\|panicked\|FAILED" "$out/test.log" | head -40
cargo clippy -p boa_engine --all-targets --features $features -- --deny warnings >"$out/clippy.log" 2>&1; s=$?; echo "clippy: status $s"; [ $s = 0 ] || failed=1
exit $failed
