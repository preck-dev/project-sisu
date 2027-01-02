#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The calls of content processes (etc/ci/lockdown_calls.sh) on the merge of Servo (parts 1 and 2)
# and on dev (parts 3 and 4), for issue 678. Odd parts: SpiderMonkey; even ones: Boa.
set -o nounset
set -o pipefail

MERGE=9b0a48a4db091dd80e106227f6fa68f32c3cc694
DEV=31990a2eab0c06c5ebc75ebbd8734cd42d0b98bf

main() {
    local commit="${MERGE}"
    if ((JOB_PART > 2)); then
        commit="${DEV}"
    fi
    git fetch -q --depth 1 origin "${commit}" || exit 1
    git checkout -q -f --detach "${commit}" || exit 1
    git log --oneline -1
    export JOB_PART=$(((JOB_PART - 1) % 2 + 1))
    export LOCKDOWN_CALLS_MINUTES=110
    bash etc/ci/lockdown_calls.sh
}
main; exit
