#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The Boa fork's topic fold-parentheses (issue #2019): times, tests with mutants, Test262. Not for merging.
set -u
here=$PWD/etc/job/fold
base=3c8099a5
# -O: Boa's command line and its Test262 runner leave the optimiser off; the browser has it on.
topic=origin/topic/fold-parentheses
table=origin/topic/switch-table
unset RUSTFLAGS
export RUSTC_WRAPPER= CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
status=0
cd "$(dirname "$PWD")" || exit 1
git config --global user.name job && git config --global user.email job@example.org
git clone -q https://github.com/Preckster/boa boa && cd boa || exit 1
features=boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum

case "$JOB_PART" in
1)
    export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
    python3 "$here/obfuscated.py" >bench.js
    cp bench.js "$JOB_RESULTS/"
    build() {
        cargo build --release -p boa_cli >"$JOB_RESULTS/build-$1.log" 2>&1 || { tail -40 "$JOB_RESULTS/build-$1.log"; exit 1; }
        cp target/release/boa "$JOB_RESULTS/boa-$1"
    }
    git checkout -q $base && build before
    git checkout -q $topic && build fold
    git merge -q --no-edit $table || { git checkout --theirs PRECK.md && git add PRECK.md && git commit -q --no-edit; } || exit 1
    build both
    curl -fsSL -o js.zip https://ftp.mozilla.org/pub/firefox/nightly/latest-mozilla-central/jsshell-linux-x86_64.zip
    unzip -q -o js.zip -d jsshell
    {
        grep -m1 "model name" /proc/cpuinfo
        for round in 1 2 3; do
            for name in before fold both; do
                echo "== $name, round $round"
                "$JOB_RESULTS/boa-$name" -O bench.js
            done
        done
        echo "== SpiderMonkey"
        LD_LIBRARY_PATH=jsshell jsshell/js bench.js
        echo "== SpiderMonkey, its interpreter only"
        LD_LIBRARY_PATH=jsshell jsshell/js --no-ion --no-baseline --no-blinterp bench.js
    } 2>&1 | tee "$JOB_RESULTS/bench.txt"
    ;;
2)
    git checkout -q $topic && git log -1 --oneline
    cargo fmt --all --check | head -60
    cargo test --no-fail-fast -p boa_engine --features "$features" >"$JOB_RESULTS/tests.log" 2>&1 || status=1
    grep -a -E -A8 "^error|^test result|panicked|FAILED" "$JOB_RESULTS/tests.log" | grep -v "\.\.\. ok$" | cut -c1-400 | head -80
    cargo clippy -p boa_engine --all-targets --features "$features" -- --deny warnings >"$JOB_RESULTS/clippy.log" 2>&1 || status=1
    grep -a -E -A10 "^(error|warning)" "$JOB_RESULTS/clippy.log" | head -40
    python3 "$here/mutate.py" "$here/list_fold.py" "$PWD" "$(dirname "$PWD")/mutants" 2 | tee "$JOB_RESULTS/summary.md"
    ;;
3)
    export CARGO_PROFILE_RELEASE_LTO=off
    for pair in before=$base fold=$topic; do
        git checkout -q "${pair#*=}"
        cargo run --release -p boa_tester --features "$features" -- run -O -o "$JOB_RESULTS/t262-${pair%%=*}" \
            >"$JOB_RESULTS/t262-${pair%%=*}.log" 2>&1 || status=1
        cp target/release/boa_tester "../tester"
        grep -a -E "^(Passed|Failed|Ignored|Panics|Conformance)|^error" "$JOB_RESULTS/t262-${pair%%=*}.log"
    done
    ../tester compare "$(find "$JOB_RESULTS/t262-before" -name latest.json | head -1)" \
        "$(find "$JOB_RESULTS/t262-fold" -name latest.json | head -1)" 2>&1 | tail -40
    ;;
esac
exit $status
