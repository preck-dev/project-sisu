#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Our Boa fork, topic intl-enumeration: format, Clippy, tests, mutants, Test262 before and after.
set -u
export RUSTUP_TOOLCHAIN=1.99.1
out=$JOB_RESULTS
head=c5c9fba63737f028dbbd5af9237d5d8bcc735399
base=b1bdf537a323dd1e2300c310d8f241133271d938
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
git clone -q https://github.com/Preckster/boa "$RUNNER_TEMP/boa" && cd "$RUNNER_TEMP/boa" || exit 1
git checkout -q "$head" || exit 1
: > rustfmt.toml
features=annex-b,float16

echo "== fmt"
cargo fmt --all
git diff -- '*.rs' > "$out/fmt.diff"
wc -l < "$out/fmt.diff"
git checkout -q .
echo "== clippy"
cargo clippy -q --locked -p boa_engine --features $features,intl_bundled --all-targets -- -D warnings > "$out/clippy.log" 2>&1
echo "clippy exit $?"
tail -40 "$out/clippy.log"
echo "== new tests"
cargo test --locked -p boa_engine --features $features,intl_bundled --test intl_enumeration 2>&1 | tail -30
echo "== all tests"
cargo test --locked -p boa_engine --features $features > "$out/tests.log" 2>&1
echo "tests exit $?"
grep -E 'FAILED|panicked|^error' -A5 "$out/tests.log" | head -40
grep -E '^test result' "$out/tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'

mutant() { # name, file, sed script
    sed -i "$3" "$2"
    echo "== mutant $1 (want a failure)"
    if git diff --quiet -- core; then
        echo "NOT APPLIED"
    else
        cargo test --locked -p boa_engine --features $features,intl_bundled --test intl_enumeration 2>&1 |
            grep -E '^test |^test result|^error|left:' | tail -8
    fi
    git checkout -q core
}
info=core/engine/src/builtins/intl/locale/info.rs
mutant short-type $info 's/(3..=8)/(2..=8)/'
mutant direction-unmaximized $info 's/\.get(&id)/.get(\&locale.id)/'
mutant no-rg $info 's/subdivision(key!("rg"))/subdivision(key!("xx"))/'
mutant fw-not-kept core/engine/src/builtins/intl/locale/mod.rs '/keywords\.set(key!("fw"), fw);/d'
mutant root-collations-only $info 's/|| validate_extension/\&\& validate_extension/;s/collation == "emoji"$/collation == "emoji"/;s/|| collation == "eor"/|| collation == "none"/'
mutant number-for-day $info 's/"0" => "sun",/"0" => "0",/'

tester() { # name
    cargo build -q --locked --release -p boa_tester --no-default-features --features annex-b,boa_engine/xsum,boa_engine/intl_bundled || return 1
    ./target/release/boa_tester run -O --test262-commit 48221d7c1f7745dc13e420a2e850a248c0b2afb4 -o "$out/t262-$1" > "$out/t262-$1.log" 2>&1 || echo "tester $?"
    tail -5 "$out/t262-$1.log"
    cp "$(find "$out/t262-$1" -name latest.json)" "$out/$1.json"
    rm -rf "$out/t262-$1"
}
runtime='boa_runtime = { version = "~0.22.0", path = "core/runtime"'
for side in after before; do
    [ "$side" = before ] && { git checkout -q Cargo.toml && git checkout -q $base; }
    sed -i "s|^${runtime} }|${runtime}, default-features = false }|" Cargo.toml
    echo "== test262 $side"
    tester $side
done
./target/release/boa_tester compare "$out/before.json" "$out/after.json" | tail -80
echo done
