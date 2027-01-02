#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# The media_source engine tests with the Rust media stack, and three mutants.
set -uo pipefail
OUT="${OUT:-$JOB_RESULTS}"
out="$OUT/result.txt"
: >"$out"

say() { echo "$*" | tee -a "$out"; }
show() { grep -E 'test result|Summary|tests run|PASS .*media_source|FAIL|FAILED|panicked|^error|^warning|left:|right:' -A3 "$1" | head -"${2:-80}" | tee -a "$out"; }

# `--media-stack rust` does not set the feature when a package is named, so it is named too,
# with `=`, or the list of features takes the test filter as well.
engine() { ./mach test-unit -p servo --media-stack rust --features=media-rust media_source >"$1" 2>&1; }
export -f engine

mutant() { # name file sed-expression
    cp "$2" "$OUT/saved"
    sed -i "$3" "$2"
    if cmp -s "$OUT/saved" "$2"; then
        say "$1: DID NOT APPLY"
    else
        # `timeout` runs programs only, so the runner is called through a shell.
        timeout 2400 bash -c 'engine "$0"' "$OUT/$1.log"
        local status=$?
        if [ "$status" = 0 ]; then
            say "$1: SURVIVED"
        else
            say "$1: exit $status: $(grep -E '^test .*FAILED|FAIL \[|panicked|^error(\[|:)' "$OUT/$1.log" | head -6 | tr '\n' ' ')"
        fi
    fi
    cp "$OUT/saved" "$2"
}

engine "$OUT/engine-rust.log"
code=$?
say "engine, rust media: $code"
show "$OUT/engine-rust.log"
if [ "$code" = 0 ]; then
    mutant element-duration components/script/dom/html/embedded_content/htmlmediaelement.rs 's/Some(source) => source\.Duration(),/Some(_) => f64::INFINITY,/'
    mutant ended components/script/dom/media/mediasource.rs 's/element\.media_source_ended();/let _ = element;/'
    mutant sound components/script/dom/media/sourcebuffer.rs 's/element\.media_source_sound(cx, self\.track, sound);/let _ = sound;/'
fi
