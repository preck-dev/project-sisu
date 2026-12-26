#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The named properties object on Boa (#1821). Part 1: the head. Part 2: the mutant, the object as before.
set -u
OUT=$JOB_RESULTS
BASE=134093d88562d8ebfa6dc6105255374a2f2d27dd
if [ "${JOB_PART}" = 2 ]; then
    git fetch --quiet --depth 1 origin "${BASE}" || exit 1
    git show "${BASE}:preck/js/src/boa/dom/named_properties.rs" >preck/js/src/boa/dom/named_properties.rs || exit 1
fi
cargo test --locked -p preck-js --no-default-features --features boa --test dom_named_properties >"${OUT}/test.txt" 2>&1
echo "test=$?"
grep -E 'test result|panicked|^error' -A2 "${OUT}/test.txt" | head -30
./mach build --locked --features boa >"${OUT}/build.txt" 2>&1 || {
    grep -A10 -E '^error' "${OUT}/build.txt" | head -60
    exit 1
}
python3 tests/boa/window-proxy/run.py target/debug/servoshell >"${OUT}/pages.txt" 2>&1
echo "pages=$?"
grep -E 'W[0-9]+ FAIL|^window-proxy|panicked' "${OUT}/pages.txt" | head -20
if [ "${JOB_PART}" = 1 ]; then
    # The runner compares with tests/wpt/meta, which describes SpiderMonkey: its exit code says nothing here.
    ./mach test-wpt --processes 4 --log-raw "${OUT}/wpt.log" \
        tests/wpt/tests/html/browsers/the-window-object \
        >"${OUT}/wpt.txt" 2>&1 || true
    grep -E 'Ran [0-9]+ tests|Unable to find' "${OUT}/wpt.txt" || true
    gzip -f "${OUT}/wpt.log" "${OUT}/wpt.txt"
fi
gzip -f "${OUT}/build.txt"
exit 0
