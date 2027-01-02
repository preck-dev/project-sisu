#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# A review's probe of pull request 2811: the tests of the isolated worlds, with some more in `probe`.

set -o errexit
set -o nounset
set -o pipefail

# As the step of the Linux check: the warnings of the Boa build are not errors.
status=0
cargo test --locked -p script_tests --no-default-features --features boa,gc-stress -- isolated_worlds:: \
    2>&1 | tee "${JOB_RESULTS}/tests.log" || status=$?
{
    echo "exit ${status}"
    grep -E "^test |test result" "${JOB_RESULTS}/tests.log" || true
} > "${JOB_RESULTS}/summary.md"
exit 0
