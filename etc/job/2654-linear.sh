#!/usr/bin/env bash
# Boa fork, topic linear-search (part 1): format, Clippy, tests, a comparison with node, the longest
# single searches. Part 2: the tests of preck-js with the new pin on today's dev.

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

set -u
out=$JOB_RESULTS
here=$PWD
if [ "$JOB_PART" = 2 ]; then
    export RUSTFLAGS="-D warnings"
    cargo test --locked -p preck-js -p preck-js-check -p preck-dom-check --no-default-features --features boa > "$out/preck-js.log" 2>&1
    code=$?
    echo "preck-js exit $code"
    grep -E '^test result|FAILED|panicked|^error' "$out/preck-js.log" | head -60
    exit $code
fi
unset CARGO_TARGET_DIR RUSTFLAGS
export RUSTUP_TOOLCHAIN=1.99.1
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
dir=$(mktemp -d "$RUNNER_TEMP/clone.XXXXXX")
trap 'rm -rf "$dir"' EXIT
git clone -q https://github.com/Preckster/boa "$dir/boa" && cd "$dir/boa" || exit 1
git checkout -q cc8ebc63e548c47fe1fde4678292c7c6e4b22c64 || exit 1
features=boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum
: > rustfmt.toml
cargo fmt --all --check > "$out/fmt.log" 2>&1
echo "fmt exit $?"
rm rustfmt.toml
mkdir -p core/engine/examples
cp "$here/etc/job/2654-run.rs" core/engine/examples/nor_run.rs
cargo build --locked --release -p boa_engine --features $features --example nor_run > "$out/build.log" 2>&1
echo "build exit $?"
timeout 1200 target/release/examples/nor_run compare > "$out/boa.txt" 2>&1
echo "compare exit $? $(wc -l < "$out/boa.txt") lines"
timeout 1500 target/release/examples/nor_run slow > "$out/slow.txt" 2>&1
echo "slow exit $?"
cat "$out/slow.txt"
rm -r core/engine/examples/nor_run.rs
cargo clippy -q --locked -p boa_engine --features $features --all-targets -- -D warnings > "$out/clippy.log" 2>&1
echo "clippy exit $?"
head -40 "$out/clippy.log"
cargo test --locked --no-fail-fast -p boa_engine -p regress --features $features > "$out/tests.log" 2>&1
echo "tests exit $?"
grep -E 'FAILED|panicked|^error' -A6 "$out/tests.log" | head -60
grep -E '^test result' "$out/tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'
