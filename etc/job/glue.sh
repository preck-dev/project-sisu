#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The generated glue of the real interfaces on Boa (#1821), as the Linux check runs it.
set -u
timeout 2700 cargo test --locked -p script_tests --no-default-features --features boa,gc-stress -- glue:: size_of:: >"${JOB_RESULTS}/glue.txt" 2>&1
status=$?
echo "glue=${status}"
grep -E '^error|test result|FAILED|panicked|running for over|the_window_proxy' "${JOB_RESULTS}/glue.txt" | head -40
exit "${status}"
