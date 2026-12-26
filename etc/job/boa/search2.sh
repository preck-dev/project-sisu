#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The second form of text-search (issue 561): tests, format, Clippy, figures, Test262, browser. Not for merging.
# Usage: search2.sh BASE SEARCH; the browser's tree of the fork is m-src/.
set -o nounset
tree=$PWD
base=$1
search=$2
export RUSTC_WRAPPER= RUST_BACKTRACE=1
features=boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum
mkdir -p "$OUT"
work=$(mktemp -d "$OUT/search2-XXXXXX")
step() { echo "=== $(date +%H:%M:%S) $*"; }
git clone -q https://github.com/Preckster/boa.git "$work/search" && git -C "$work/search" checkout -q "$search" || exit 1
git clone -q "$work/search" "$work/base" && git -C "$work/base" checkout -q "$base" || exit 1

step TESTS
(
    cd "$work/search" || exit 1
    export CARGO_TARGET_DIR=$work/target-tests
    cargo fmt -p boa_string --check
    echo "fmt=$?"
    cargo test -p boa_string 2>&1 | grep -E '^error|^warning|FAILED|panicked|^test result|-->' | head -40
    cargo clippy -p boa_string --all-targets -- -D warnings > "$OUT/clippy-search2.txt" 2>&1
    echo "clippy=$?"
    grep -E '^error' -A9 "$OUT/clippy-search2.txt" | head -60
    cargo test -p boa_engine --features "$features" --lib -- builtins::string 2>&1 | grep -E '^error|FAILED|panicked|^test result'
)
step FIGURES
for kind in base search; do
    CARGO_PROFILE_RELEASE_STRIP=none CARGO_TARGET_DIR="$work/target-pjm" cargo build --release -p preck-js-measure \
        --no-default-features --features boa \
        --config "patch.'https://github.com/Preckster/boa'.boa_engine.path='$work/$kind/core/engine'" \
        --config "patch.'https://github.com/Preckster/boa'.boa_gc.path='$work/$kind/core/gc'" > "$OUT/pjm-$kind.txt" 2>&1
    echo "pjm $kind: $?"
    grep -E '^error' -A9 "$OUT/pjm-$kind.txt" | head -30
    cp "$work/target-pjm/release/preck-js-measure" "$OUT/pjm2-$kind"
done
for run in 1 2 3; do for kind in base search; do
    echo "$kind $run $("$OUT/pjm2-$kind" --prelude docs/measurements/boa-vs-spidermonkey/print.js --after '__flush()' etc/job/search.js 2>&1 | grep -o 'BENCH.*' | tr '\n' ';')"
done; done
step TEST262
git clone -q "$work/search" "$work/t262src" && git -C "$work/t262src" checkout -q -B t262 "$search"
BOA_REPOSITORY="file://$work/t262src" BOA_REF=t262 BOA_COMMIT=$search CARGO_TARGET_DIR=$work/target-t262 \
    bash docs/design/boa-swap/measure/run_test262.sh "$work/t262" ours-intl > "$OUT/t262-search2.txt" 2>&1
grep -E '^(Passed|Failed|Ignored) tests' "$OUT/t262-search2.txt"
cp "$(find "$work/t262/results-ours-intl" -name latest.json | head -1)" "$OUT/t262-search2.json"
cp "$work/t262/results-ours-intl.log" "$OUT/t262-search2.log"
grep -n -a -i 'panicked at\|last panic' "$OUT/t262-search2.log" | head
step END
