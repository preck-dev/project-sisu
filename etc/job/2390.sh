#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The network's tests and one test of the first process for #2390, before the push.
failed=0
run() {
  name=$1
  shift
  "$@" > "$JOB_RESULTS/$name.log" 2>&1
  code=$?
  echo "$name: exit $code" | tee -a "$JOB_RESULTS/summary.md"
  if [ $code != 0 ]; then
    failed=1
    grep -E -A14 '^error|panicked|^failures|^test result: FAILED' "$JOB_RESULTS/$name.log" | cut -c1-300 | head -150
  fi
}
run net cargo test --locked -p servo-net --no-fail-fast
run broker cargo test --locked -p preck-broker --test embedded_cookies
exit $failed
