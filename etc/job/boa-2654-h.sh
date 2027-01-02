#!/usr/bin/env bash
# Boa fork, topics intl-enumeration and duplicate-named-groups on preck-0.22 00ff4609.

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
intl=3e9a3cd50fbe7ed08836d929c4b98a9df47b924f
dup=f08a75a868f04ebf35f15c5feea2e8af1ae0eaac
features=annex-b,float16
commit=48221d7c1f7745dc13e420a2e850a248c0b2afb4
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
# Outside the tree of the machine, or cargo fmt takes the clone for a part of it.
dir=$(mktemp -d "$RUNNER_TEMP/clone.XXXXXX")
trap 'rm -rf "$dir"' EXIT
git clone -q https://github.com/Preckster/boa "$dir/boa" && cd "$dir/boa" || exit 1

check() { # name, commit
    git checkout -q . && git checkout -q "$2" || exit 1
    : > rustfmt.toml
    echo "== $1 fmt"
    cargo fmt --all --check > "$out/$1-fmt.log" 2>&1
    echo "fmt exit $?"
    head -20 "$out/$1-fmt.log"
    rm rustfmt.toml
    echo "== $1 clippy"
    cargo clippy -q --locked -p boa_engine --features $features,intl_bundled --all-targets -- -D warnings > "$out/$1-clippy.log" 2>&1
    echo "clippy exit $?"
    tail -20 "$out/$1-clippy.log"
    echo "== $1 tests"
    cargo test --locked -p boa_engine --features $features,intl_bundled > "$out/$1-tests.log" 2>&1
    echo "tests exit $?"
    grep -E 'FAILED|panicked|^error' -A5 "$out/$1-tests.log" | head -40
    grep -E '^test result' "$out/$1-tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'
    grep -E '^test (the_group|back_references|a_locale|every_supported)' "$out/$1-tests.log"
}

runtime='boa_runtime = { version = "~0.22.0", path = "core/runtime"'
tester() { # name, commit
    git checkout -q . && git checkout -q "$2" || exit 1
    sed -i "s|^${runtime} }|${runtime}, default-features = false }|" Cargo.toml
    echo "== test262 $1"
    cargo build -q --locked --release -p boa_tester --no-default-features --features annex-b,boa_engine/xsum,boa_engine/intl_bundled > "$out/$1-build.log" 2>&1 || { echo "build failed"; tail -20 "$out/$1-build.log"; return 1; }
    ./target/release/boa_tester run -O --test262-commit $commit -o "$out/t262-$1" > "$out/t262-$1.log" 2>&1 || echo "tester $?"
    tail -5 "$out/t262-$1.log"
    cp "$(find "$out/t262-$1" -name latest.json)" "$out/$1.json"
    rm -rf "$out/t262-$1"
}

tester intl "$intl"
echo "== why the newly run Temporal tests fail"
for t in PlainDate/prototype/toLocaleString/calendar-mismatch \
    ZonedDateTime/supported-values-of \
    ZonedDateTime/prototype/equals/timezone-case-insensitive \
    ZonedDateTime/prototype/equals/canonical-not-equal \
    ZonedDateTime/prototype/getTimeZoneTransition/transition-at-instant-boundaries \
    ZonedDateTime/prototype/toString/timezone; do
    echo "--- $t"
    ./target/release/boa_tester run -O -vvv --test262-commit $commit -s "test/intl402/Temporal/$t.js" 2>&1 | grep -v '^ *$' | tail -15 | cut -c1-400
done
tester base "$base"
tester dup "$dup"
check intl "$intl"
check dup "$dup"
echo done
