#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Our Boa fork, topic using-bodies: format check, Clippy and tests of the final head.
set -u
export RUSTUP_TOOLCHAIN=1.99.1
head=4577a907
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
dir=$(mktemp -d)
git clone -q https://github.com/Preckster/boa "$dir/boa" && cd "$dir/boa" || exit 1
git checkout -q "$head" || exit 1
git rev-parse HEAD
: > rustfmt.toml
status=0
echo "== fmt"
cargo fmt --all --check || status=1
echo "== clippy"
cargo clippy -q --locked -p boa_engine -p boa_parser -p boa_ast --features boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled --all-targets -- -D warnings > clippy.log 2>&1
code=$?
echo "clippy exit $code"
[ $code = 0 ] || { status=1; tail -40 clippy.log; }
echo "== tests"
cargo test --locked -p boa_engine -p boa_parser -p boa_ast --features boa_engine/annex-b,boa_engine/float16 > tests.log 2>&1
code=$?
echo "tests exit $code"
[ $code = 0 ] || status=1
grep -E 'FAILED|panicked|^error' -A5 tests.log | head -40
grep -E '^test result' tests.log | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'
cd / && rm -rf "$dir"
exit $status
