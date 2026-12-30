#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The unit tests, the checks of the first process and Clippy for #2390, before the push.
export RUSTFLAGS="-D warnings"
failed=0
run() {
  name=$1
  shift
  "$@" > "$JOB_RESULTS/$name.log" 2>&1
  code=$?
  echo "$name: exit $code" | tee -a "$JOB_RESULTS/summary.md"
  if [ $code != 0 ]; then
    failed=1
    grep -E -A14 '^error|panicked| FAIL | TMT |Summary|assertion' "$JOB_RESULTS/$name.log" | cut -c1-300 | head -150
  fi
}
run unit ./mach test-unit --nextest-profile ci --no-fail-fast
run broker cargo nextest run --locked -p preck-broker --profile broker --no-fail-fast
run clippy cargo clippy --locked -p servo-script-traits -p servo-net-traits -p servo-constellation -p preck-broker -p servo-net -p servo --all-targets -- -D warnings
exit $failed
