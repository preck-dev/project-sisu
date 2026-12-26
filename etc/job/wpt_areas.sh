#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The web platform tests of the areas that changed since the first rehearsal of 0.6.0 (issue #1751), on SpiderMonkey,
# to be compared with the whole run on bbb00c5e2 (51938130138). Then every test that was worse than expected, 6 times.
set -euo pipefail

AREAS=(
    tests/wpt/tests/html/browsers
    tests/wpt/tests/html/semantics
    tests/wpt/tests/html/webappapis
    tests/wpt/tests/html/user-activation
    tests/wpt/webgl/tests
    tests/wpt/tests/webgl
    tests/wpt/tests/workers
    tests/wpt/tests/webmessaging
    tests/wpt/tests/hr-time
    tests/wpt/tests/navigation-timing
    tests/wpt/tests/performance-timeline
    tests/wpt/tests/user-timing
    tests/wpt/tests/resource-timing
    tests/wpt/tests/paint-timing
    tests/wpt/tests/largest-contentful-paint
    tests/wpt/tests/page-visibility
    tests/wpt/tests/pointerevents
    tests/wpt/tests/uievents
    tests/wpt/tests/focus
    tests/wpt/tests/preload
    tests/wpt/tests/streams
    tests/wpt/tests/x-frame-options
    tests/wpt/mozilla/tests
)

for area in "${AREAS[@]}"; do
    [[ -d "${area}" ]] || { echo "there is no ${area}"; exit 1; }
done
rm -f target/debug/servoshell
./mach build --locked
echo "built: ${SECONDS} s since the start"

log="${JOB_RESULTS}/sm-areas.log"
# With folders named, the runner does not read include.ini: what that leaves out in these folders is named here.
./mach test-wpt --processes 4 --exclude-file docs/design/boa-swap/baseline/script-free-reftests.txt \
    --exclude /html/semantics/scripting-1/the-script-element/moving-between-documents \
    --log-raw "${log}" "${AREAS[@]}" >"${JOB_RESULTS}/sm-areas.txt" 2>&1 || true
tail -n 5 "${JOB_RESULTS}/sm-areas.txt"
ended="$(grep -c '"action": *"test_end"' "${log}" || true)"
echo "areas: ${ended} tests ended (about 9,960 on bbb00c5e2), ${SECONDS} s since the start" |
    tee "${JOB_RESULTS}/summary.md"
grep -q '"suite_end"' "${log}"
((ended > 9000))
python3 etc/job/worse_than_expected.py "${log}" >"${JOB_RESULTS}/worse.txt"
gzip -f "${log}" "${JOB_RESULTS}/sm-areas.txt"
echo "worse than expected: $(wc -l <"${JOB_RESULTS}/worse.txt") tests" | tee -a "${JOB_RESULTS}/summary.md"

again="${JOB_RESULTS}/again.log"
timeout 3600 ./mach test-wpt --processes 4 --repeat 6 --include-file "${JOB_RESULTS}/worse.txt" --log-raw "${again}" \
    >"${JOB_RESULTS}/again.txt" 2>&1 || true
echo "again: $(grep -c '"action": *"test_end"' "${again}" || true) tests ended, ${SECONDS} s since the start" |
    tee -a "${JOB_RESULTS}/summary.md"
gzip -f "${again}" "${JOB_RESULTS}/again.txt"
