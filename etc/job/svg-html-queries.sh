#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Issue #2188, step B. Part 1: the tests and one rule taken out. Part 2: tests that passed
# unexpectedly, run without the change.
set -u
out="$JOB_RESULTS"
base=f0709dba4a27767fb02b94f17c6811a5746143b9
unit() {
    ./mach test-unit -p servo -- -E 'test(/inline_svg|accessibility/)' > "$out/$1.log" 2>&1
}

if [ "$JOB_PART" = 1 ]; then
    ./mach build > "$out/build.log" 2>&1 || { tail -80 "$out/build.log"; exit 1; }
    unit unit
    echo "unit $?" >> "$out/summary.md"
    ./mach clippy -p servo-layout -p servo-script -p servo-layout-api > "$out/clippy.log" 2>&1
    echo "clippy $?" >> "$out/summary.md"
    ./mach test-wpt _mozilla/mozilla/svg svg/extensibility/foreignObject > "$out/wpt-first.log" 2>&1
    echo "first $?" >> "$out/summary.md"
    sed -i 's/let Some(outermost) = outermost else {/let Some(outermost) = outermost.filter(|_| false) else {/' \
        components/layout/query.rs
    git diff --quiet && { echo "no-placement: text not found" >> "$out/summary.md"; exit 0; }
    unit no-placement
    echo "no-placement: exit $? (not 0 is wanted)" >> "$out/summary.md"
    exit 0
fi

git fetch -q --depth 1 origin "$base" && git checkout -q "$base" -- components &&
    ./mach build > "$out/build-base.log" 2>&1 || exit 1
./mach test-wpt \
    svg/pservers/reftests/gradient-on-tspan-after-font-size-change.html \
    svg/pservers/reftests/gradient-on-use-context-fill-after-font-size-change.html \
    svg/styling/use-element-non-rendered-has-selector.html \
    > "$out/wpt-base.log" 2>&1
echo "base $?" >> "$out/summary.md"
