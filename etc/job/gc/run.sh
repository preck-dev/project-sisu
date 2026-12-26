#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The Boa fork's topic gc-young (issue #1942): tests, mutants, Test262 and measurements. Not for merging.
#   part 1: format, tests and Clippy of boa_gc, mutants
#   part 2: tests of the engine, Test262, and Test262 with checked young collections at random intervals
#   part 3: processor time, pauses and memory of scripts
#   part 4: the browser with both, for a trial on pages
set -u
base=c4a14b6debf983b4c267319d922c9286f96ea915
young=e197ad8792d14a8819226f9b62cf09af37b4054c
here=$PWD/etc/job/gc
top=$(dirname "$PWD")
measure=$PWD/docs/design/boa-swap/measure
bench=$PWD/docs/design/boa-swap/probe/bench
unset RUSTFLAGS
export CARGO_INCREMENTAL=0 RUST_BACKTRACE=1
export GIT_AUTHOR_NAME=job GIT_AUTHOR_EMAIL=job@example.com GIT_COMMITTER_NAME=job GIT_COMMITTER_EMAIL=job@example.com
RUSTUP_TOOLCHAIN=$(grep '^channel' rust-toolchain.toml | cut -d '"' -f 2)
export RUSTUP_TOOLCHAIN
features=boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum
status=0

git clone -q https://github.com/Preckster/boa.git "$top/boa" || exit 1
tree() { # NAME COMMIT [KIND [SEED]]...
    git clone -q "$top/boa" "$top/$1" && git -C "$top/$1" checkout -q -B t262 "$2" || exit 1
    git -C "$top/$1" log -1 --format="$1 %H %s"
}
change() { # NAME KIND [SEED]
    python3 "$here/trial.py" "$2" "$top/$1" ${3:+"$3"} || exit 1
    git -C "$top/$1" commit -q -a -m "For this job: $2"
}
t262() { # NAME
    BOA_REPOSITORY="file://$top/$1" BOA_REF=t262 BOA_COMMIT=$(git -C "$top/$1" rev-parse HEAD) \
        CARGO_TARGET_DIR="$top/target-$1" bash "$measure/run_test262.sh" "$top/t262-$1" ours-intl \
        > "$JOB_RESULTS/t262-$1.txt" 2>&1
    echo "test262 $1: exit $?"
    tail -14 "$JOB_RESULTS/t262-$1.txt"
    [ -x "$top/target-$1/release/boa_tester" ] || { echo "no tester: $1"; exit 1; }
    cp "$(find "$top/t262-$1/results-ours-intl" -name latest.json | head -1)" "$top/$1.json"
    gzip -c "$top/$1.json" > "$JOB_RESULTS/t262-$1.json.gz"
    grep -a -i 'panicked at\|last panic\|would free\|made a handle\|would keep\|count left\|and more' \
        "$top/t262-$1/results-ours-intl.log" | sort | uniq -c | sort -rn | head -20
}

case $JOB_PART in
1)
    tree topic "$young"
    cd "$top/topic" || exit 1
    cargo fmt -p boa_gc
    git diff > "$JOB_RESULTS/format.patch"
    git diff --stat
    for more in "" "--features boa_string"; do
        # shellcheck disable=SC2086
        cargo test --no-fail-fast -p boa_gc $more > "$JOB_RESULTS/gc-tests$more.log" 2>&1 || status=1
        grep -E -A12 '^error|test result|panicked|FAILED' "$JOB_RESULTS/gc-tests$more.log" | grep -v '\.\.\. ok$' | head -90
    done
    cargo test --release -p boa_gc > "$JOB_RESULTS/gc-tests-release.log" 2>&1 || status=1
    grep -E -A12 '^error|test result|panicked|FAILED' "$JOB_RESULTS/gc-tests-release.log" | grep -v '\.\.\. ok$' | head -40
    cargo clippy -p boa_gc --all-targets -- -D warnings > "$JOB_RESULTS/clippy.log" 2>&1
    echo "clippy: exit $?"
    grep -E -A8 '^(error|warning)' "$JOB_RESULTS/clippy.log" | head -80
    echo "== mutants"
    python3 "$here/mutate.py" "$here/list.py" "$top/topic" "$top/mutants" 2 | tee "$JOB_RESULTS/summary.md"
    ;;
2)
    tree checked "$young"
    (
        cd "$top/checked" || exit 1
        cargo test --no-fail-fast -p boa_engine -p boa_runtime -p boa_string --features "$features" > "$JOB_RESULTS/engine-tests.log" 2>&1
        echo "engine tests: exit $?, passed: $(grep -a '^test result' "$JOB_RESULTS/engine-tests.log" | awk '{n += $4} END {print n}')"
        grep -a -E '^error|FAILED|panicked' "$JOB_RESULTS/engine-tests.log" | head -40
        cargo clippy -p boa_engine -p boa_string --all-targets --features "$features" > "$JOB_RESULTS/clippy-engine.log" 2>&1
        echo "clippy: exit $?"
        cargo clean
    )
    tree after "$young"
    t262 after
    change checked checked
    git clone -q "$top/checked" "$top/always"
    git -C "$top/always" checkout -q -B t262
    change checked random 19421227
    t262 checked
    # A checked collection at every allocation is slow, so only what is about weak things, for ten minutes each.
    change always always
    (
        cd "$top/always" || exit 1
        CARGO_TARGET_DIR="$top/target-always" cargo build --release -p boa_tester --no-default-features \
            --features annex-b,boa_engine/xsum,boa_engine/intl_bundled > "$JOB_RESULTS/build-always.log" 2>&1 || { tail -30 "$JOB_RESULTS/build-always.log"; exit 1; }
        cd "$top/t262-checked/boa" || exit 1
        for suite in WeakRef FinalizationRegistry; do
            timeout 600 "$top/target-always/release/boa_tester" run -v -s "test/built-ins/$suite" > "$JOB_RESULTS/always-$suite.log" 2>&1
            echo "every allocation, checked, $suite: exit $?"
            grep -a -E '^(Passed|Failed)|panicked at|would free|made a handle|would keep|count left' "$JOB_RESULTS/always-$suite.log" | sort | uniq -c | head
        done
    )
    ;;
3)
    export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
    tree before "$base"
    tree young "$young"
    for name in before young; do
        change "$name" trial
        # A target directory for each tree: Cargo takes a crate of another tree for its own otherwise.
        (cd "$top/$name" && CARGO_TARGET_DIR="$top/target-$name" cargo build --release -p boa_cli > "$JOB_RESULTS/build-$name.log" 2>&1)
        [ -x "$top/target-$name/release/boa" ] || { tail -30 "$JOB_RESULTS/build-$name.log"; exit 1; }
        cp "$top/target-$name/release/boa" "$top/boa-$name"
    done
    sha256sum "$top"/boa-*
    lscpu | grep -E 'Model name|^CPU\(s\)'
    # Does a size of 0 collect at every allocation? The run of Test262 with it took no longer than the others.
    echo 'var o; for (var i = 0; i < 10000; i++) o = { a: i }; console.log(o.a);' > "$top/zero.js"
    for size in 0 8; do
        echo "size $size: $(BOA_YOUNG=$size "$top/boa-young" "$top/zero.js" 2>&1 | grep -c '^GC young') young collections for 10,000 objects"
    done
    python3 "$here/measure.py" 7 "$JOB_RESULTS/runs.tsv" "$bench/kernels.js" "before=$top/boa-before" \
        "young off=$top/boa-young@1000000" "young 4=$top/boa-young@4" "young 8=$top/boa-young@8" \
        "young 12=$top/boa-young@12" | tee "$JOB_RESULTS/summary.md"
    ;;
4)
    # The browser on both, for the pages. The collector prints each collection.
    python3 "$here/browser.py" || exit 1
    git clone -q "$top/boa" "$top/fork" || exit 1
    {
        echo
        echo '[patch."https://github.com/Preckster/boa"]'
        for crate in ast engine gc interner macros parser string; do
            echo "boa_$crate = { path = \"$top/fork/core/$crate\" }"
        done
        echo "small_btree = { path = \"$top/fork/utils/small_btree\" }"
        echo "tag_ptr = { path = \"$top/fork/utils/tag_ptr\" }"
    } >> .cargo/config.toml
    for name in before young; do
        [ "$name" = before ] && commit=$base || commit=$young
        git -C "$top/fork" checkout -q -f "$commit" || exit 1
        python3 "$here/trial.py" trial "$top/fork" || exit 1
        # The two trees share their files' names: without this Cargo could take the old build for fresh.
        find "$top/fork/core" -name '*.rs' -exec touch {} +
        ./mach build --release --features boa > "$JOB_RESULTS/build-$name.log" 2>&1
        code=$?
        echo "servoshell $name: exit $code"
        grep 'was not used' "$JOB_RESULTS/build-$name.log" | head
        [ $code = 0 ] || { grep -E -A12 '^error' "$JOB_RESULTS/build-$name.log" | head -60; exit 1; }
        nm -n --defined-only target/release/servoshell | c++filt | gzip > "$JOB_RESULTS/symbols-$name.gz"
        gzip -c target/release/servoshell > "$JOB_RESULTS/servoshell-$name.gz"
        sha256sum target/release/servoshell
        rm target/release/servoshell
    done
    ./mach build --release -p preck-headless > "$JOB_RESULTS/build-headless.log" 2>&1
    echo "preck-headless: exit $?"
    gzip -c target/release/preck-headless > "$JOB_RESULTS/preck-headless.gz"
    ;;
esac
exit $status
