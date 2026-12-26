#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The Boa fork's topic tester-optimiser (issue #2019): the runner's default is the optimiser. Not for merging.
set -u
unset RUSTFLAGS
export RUSTC_WRAPPER= CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_RELEASE_LTO=off
status=0
cd "$(dirname "$PWD")" || exit 1
git clone -q https://github.com/Preckster/boa boa && cd boa || exit 1
git checkout -q origin/topic/tester-optimiser && git log -1 --oneline
features=boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum
cargo fmt --all --check | head -40
cargo build --release -p boa_tester --features "$features" >"$JOB_RESULTS/build.log" 2>&1 || { tail -40 "$JOB_RESULTS/build.log"; exit 1; }
run() {
    name=$1
    shift
    echo "== $name: $*"
    target/release/boa_tester run "$@" -o "$JOB_RESULTS/$name" >"$JOB_RESULTS/$name.log" 2>&1 || status=1
    grep -a -E "^(Passed|Failed|Ignored|Conformance)|^error" "$JOB_RESULTS/$name.log"
}
run default
run with-flag -O
run without --no-optimize
json() { find "$JOB_RESULTS/$1" -name latest.json | head -1; }
echo "== default against -O (must be the same)"
target/release/boa_tester compare "$(json with-flag)" "$(json default)" | tail -15
echo "== without against default"
target/release/boa_tester compare "$(json without)" "$(json default)" | tail -30
echo "== both flags (must be refused)"
target/release/boa_tester run -O --no-optimize 2>&1 | head -5
cargo clippy -p boa_tester --all-targets --features "$features" -- --deny warnings >"$JOB_RESULTS/clippy.log" 2>&1 || status=1
grep -a -E -A10 "^error" "$JOB_RESULTS/clippy.log" | head -40
tail -1 "$JOB_RESULTS/clippy.log"
exit $status
