#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# The frame source of the player: the Clippy line of the checks, the tests of the two
# crates, the media_source engine tests with the Rust media stack, and four mutants.
set -uo pipefail
OUT="${OUT:-$JOB_RESULTS}"
out="$OUT/result.txt"
: >"$out"
rust=components/media/backends/rust

say() { echo "$*" | tee -a "$out"; }
show() { grep -E 'test result|Summary|tests run|PASS .*media_source|FAIL|FAILED|panicked|^error|^warning|left:|right:' -A3 "$1" | head -"${2:-80}" | tee -a "$out"; }

crates() { cargo test --locked -p servo-media-segments -p servo-media-rust >"$1" 2>&1; }
# `--media-stack rust` does not set the feature when a package is named, so it is named too.
engine() { ./mach test-unit -p servo --media-stack rust --features media-rust media_source >"$1" 2>&1; }
export -f crates engine

mutant() { # name runner file sed-expression
    cp "$3" "$OUT/saved"
    sed -i "$4" "$3"
    if cmp -s "$OUT/saved" "$3"; then
        say "$1: DID NOT APPLY"
    else
        # `timeout` runs programs only, so the runner is called through a shell.
        timeout 2400 bash -c '"$0" "$1"' "$2" "$OUT/$1.log"
        local status=$?
        if [ "$status" = 0 ]; then
            say "$1: SURVIVED"
        else
            say "$1: exit $status: $(grep -E '^test .*FAILED|FAIL \[|panicked|^error(\[|:)' "$OUT/$1.log" | head -6 | tr '\n' ' ')"
        fi
    fi
    cp "$OUT/saved" "$3"
}

./mach clippy --locked -- -- --deny warnings >"$OUT/clippy-servo.log" 2>&1
say "clippy (as the check): $?"
show "$OUT/clippy-servo.log" 60

crates "$OUT/unit.log"
code=$?
say "unit: $code"
show "$OUT/unit.log"
cargo clippy --locked -p servo-media-segments -p servo-media-rust -p servo-media-player --all-targets -- -D warnings >"$OUT/clippy.log" 2>&1
say "crate clippy: $?"
show "$OUT/clippy.log" 40
if [ "$code" = 0 ]; then
    mutant removed crates $rust/frames.rs 's/FrameChange::Removed(number) => self\.remove(number),/FrameChange::Removed(_) => {},/'
fi

engine "$OUT/engine-rust.log"
code=$?
say "engine, rust media: $code"
show "$OUT/engine-rust.log"
if [ "$code" = 0 ]; then
    mutant element-duration engine components/script/dom/html/embedded_content/htmlmediaelement.rs 's/Some(source) => source\.Duration(),/Some(_) => f64::INFINITY,/'
    mutant ended engine components/script/dom/media/mediasource.rs 's/element\.media_source_ended();/let _ = element;/'
    mutant sound engine components/script/dom/media/sourcebuffer.rs 's/element\.media_source_sound(cx, self\.track, sound);/let _ = sound;/'
fi
