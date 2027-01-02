#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Issue 2805, review round 6: grid lanes, aspect-ratio and the reftest after the chain merge.
# Not committed.
set -o nounset -o pipefail
out=${JOB_RESULTS:-${OUT:-}/a8}
mkdir -p "$out"

if ! ./mach build -r; then
    echo "build: FAILED" > "$out/summary.md"
    exit 1
fi
./mach test-wpt -r --log-raw "$out/raw.log" \
    tests/wpt/tests/css/css-grid/grid-lanes \
    tests/wpt/tests/css/css-sizing/aspect-ratio \
    tests/wpt/mozilla/tests/css/aspect-ratio-auto-minimum.html > "$out/wpt.txt" 2>&1
status=$?
{
    echo "head: $(git rev-parse HEAD)"
    echo "test-wpt exit status: $status"
    echo "tests run: $(grep -c '"action": *"test_end"' "$out/raw.log")"
    echo
    echo "Unexpected results (end of the test-wpt output):"
    sed -n '/^Ran [0-9]/,$p' "$out/wpt.txt"
} > "$out/summary.md"
cat "$out/summary.md"
