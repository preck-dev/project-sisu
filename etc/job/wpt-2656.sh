#!/usr/bin/env bash

# Copyright (c) Preck.Dev

# Issue #2656: Web Platform Tests before (part 1) and after (part 2). A job by hand, not for dev.
set -o errexit
set -o nounset
set -o pipefail

side=after
if [[ "${JOB_PART}" == 1 ]]; then
  side=before
  git fetch -q --depth 1 origin 845703a79d908a0cc0d5664bdc3a54a68ed2292f
  git checkout -q FETCH_HEAD
fi
git log -1 --format=%H > "${JOB_RESULTS}/commit-${side}.txt"
./mach build --release
work="$(mktemp -d)"
status=0
timeout -k 30 5400 ./mach test-wpt --release --log-raw "${work}/wpt-${side}.log" \
  tests/wpt/tests/html/browsers/browsing-the-web tests/wpt/tests/html/browsers/history \
  > "${work}/wpt-${side}.out" 2>&1 || status=$?
tail -80 "${work}/wpt-${side}.out" > "${JOB_RESULTS}/wpt-${side}.tail"
gzip -c "${work}/wpt-${side}.log" > "${JOB_RESULTS}/wpt-${side}.log.gz"
echo "wpt ${side}: exit ${status}" >> "${JOB_RESULTS}/summary.md"
