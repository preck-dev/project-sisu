#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Every web platform test on both builds, for the first two lines of the switch's gate (issue #1817, milestone-6.md,
# 10-3), as a job by hand in many short parts (docs/checks.md, "Jobs by hand"). Of JOB_PARTS parts the first
# 5 in 12 run SpiderMonkey's build with its default preferences, the others Boa's build, which is slower. Either
# build runs every test: its parts share them out. 24 parts make 10 and 14.
#
# Left out are the reference tests without script: reftests-on-boa.md has them, and they do not depend on the engine.
# Each part runs two slices, so that a part that reaches its time limit keeps the slice that ended.
# Read the logs with wpt_both_builds.py.
set -o errexit
set -o nounset
set -o pipefail

sm_parts=$((JOB_PARTS * 5 / 12))
if ((sm_parts < 1)); then
    echo "at least 3 parts are needed, not ${JOB_PARTS}"
    exit 2
fi
if ((JOB_PART <= sm_parts)); then
    name=sm features=(--features spidermonkey) parts=${sm_parts} part=${JOB_PART}
else
    name=boa features=(--features boa) parts=$((JOB_PARTS - sm_parts)) part=$((JOB_PART - sm_parts))
fi

./mach build --locked "${features[@]}"
echo "built: ${SECONDS} s since the start"
ended=0
for slice in "${part}" "$((part + parts))"; do
    log="${JOB_RESULTS}/${name}-${slice}.log"
    # The runner compares with tests/wpt/meta, so its exit code says nothing about Boa.
    ./mach test-wpt --processes 4 --total-chunks "$((parts * 2))" --this-chunk "${slice}" --chunk-type id_hash \
        --exclude-file docs/design/boa-swap/baseline/script-free-reftests.txt \
        --log-raw "${log}" >"${JOB_RESULTS}/${name}-${slice}.txt" 2>&1 || true
    if grep -q '"suite_end"' "${log}"; then
        ended=$((ended + 1))
    else
        echo "slice ${slice} did not end"
        tail -n 30 "${JOB_RESULTS}/${name}-${slice}.txt"
    fi
    gzip -f "${log}" "${JOB_RESULTS}/${name}-${slice}.txt"
    echo "slice ${slice}: ${SECONDS} s since the start"
done
[[ "${ended}" == 2 ]]
