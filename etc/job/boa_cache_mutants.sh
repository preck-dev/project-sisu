#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Issue 2681: the engine's tests of the fork branch, then three mutants that must each make a test fail.
set -eu
COMMIT=32a0777e1e5a74391999de445d039fc5dbfdab5e
OUT=$JOB_RESULTS/summary.txt
mkdir -p "$JOB_RESULTS"
git clone -q https://github.com/Preckster/boa.git "$RUNNER_TEMP/boa"
cd "$RUNNER_TEMP/boa"
git checkout -q $COMMIT
rustup toolchain install -q 1.99.1 --profile minimal
file=core/engine/src/vm/inline_cache/mod.rs

tests() { # LOG [filter...]
    local log=$1
    shift
    cargo +1.99.1 test --no-fail-fast -p boa_engine --features annex-b,float16 "$@" > "$log" 2>&1
}
mutant() { # NAME TEXT REPLACEMENT
    git checkout -q -- .
    [ "$(grep -cF -- "$2" $file)" = 1 ] || { echo "$1: the text is not there exactly once" | tee -a "$OUT"; exit 1; }
    OLD=$2 NEW=$3 perl -0pi -e 's/\Q$ENV{OLD}\E/$ENV{NEW}/' $file
    if tests "$JOB_RESULTS/$1.log" --lib; then
        echo "$1 SURVIVED" | tee -a "$OUT"
    elif grep -qE '^test result: FAILED' "$JOB_RESULTS/$1.log"; then
        echo "$1 caught: $(grep -E '\.\.\. FAILED' "$JOB_RESULTS/$1.log" | awk '{print $2}' | tr '\n' ' ')" | tee -a "$OUT"
    else
        echo "$1 DID NOT BUILD" | tee -a "$OUT"
    fi
}

status=0
tests "$JOB_RESULTS/tests.log" || status=$?
grep -E '^test result' "$JOB_RESULTS/tests.log" |
    awk -v s=$status '{p+=$4; f+=$6} END {print "tests: " p " passed, " f " failed, exit " s}' | tee "$OUT"
[ $status = 0 ]

mutant added-epoch-not-kept 'entry.holder_word = chains_epoch();' ''
mutant unique-prototype-never-there 'Self::UniquePrototype(shape) => shape.is_upgradable(),' 'Self::UniquePrototype(_) => false,'
mutant shared-prototype-never-there 'Self::SharedPrototype(shape) => shape.is_upgradable(),' 'Self::SharedPrototype(_) => false,'
