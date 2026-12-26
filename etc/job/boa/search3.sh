#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The third form of text-search (issue 561): figures first, then mutants, tests, Clippy, Test262. Not for merging.
# Usage: search3.sh BASE SEARCH
set -o nounset
tree=$PWD
export RUSTC_WRAPPER= RUST_BACKTRACE=1
mkdir -p "$OUT"
work=$(mktemp -d "$OUT/search3-XXXXXX")
step() { echo "=== $(date +%H:%M:%S) $*"; }
git clone -q https://github.com/Preckster/boa.git "$work/search" && git -C "$work/search" checkout -q "$2" || exit 1
git clone -q "$work/search" "$work/base" && git -C "$work/base" checkout -q "$1" || exit 1
step FIGURES
for kind in base search; do
    (cd "$work/$kind" && CARGO_TARGET_DIR=$work/target-$kind cargo build --locked -q --release -p boa_cli \
        --features boa_engine/annex-b > "$OUT/cli-$kind.txt" 2>&1)
    echo "boa $kind: $?"
    grep -E '^error' -A9 "$OUT/cli-$kind.txt" | head -30
    cp "$work/target-$kind/release/boa" "$OUT/boa-$kind"
done
{ echo 'var print = console.log;'; cat etc/job/search.js; } > "$work/search.js"
for run in 1 2; do for kind in base search; do
    "$OUT/boa-$kind" etc/job/nor-bench.js > "$OUT/nor-$kind-$run.txt" 2>&1
    echo "$kind $run $("$OUT/boa-$kind" "$work/search.js" 2>&1 | grep -o 'BENCH.*' | tr '\n' ';')"
done; done
echo "case | found: base/search | ms: base base search search"
paste "$OUT/nor-base-1.txt" "$OUT/nor-base-2.txt" "$OUT/nor-search-1.txt" "$OUT/nor-search-2.txt" |
    awk -F'\t' '{print $1 " | " $2 "/" $8 " | " $3 " " $6 " " $9 " " $12}'
step MUTANTS
python3 "$tree/etc/job/boa/mutate.py" "$tree/etc/job/boa/list_search3.py" "$work/search" "$work/mutants" 2 | grep -a -P '^\d+\t|mutants,'
step TESTS AND TEST262
bash etc/job/boa/t262-each.sh "base=$1" "search=$2"
