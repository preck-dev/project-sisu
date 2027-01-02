#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue #2896: the calls of the first job again, with the requests for a key picture read in our own
# interceptor. All offered by Chrome.

set -o errexit
set -o nounset
set -o pipefail

part=${JOB_PART}
all=${JOB_RESULTS}
export JOB_PART=1 TRIAL_CASES=begin TRIAL_OFFERS=browser TRIAL_SECONDS=8 TRIAL_KEEP=3 TRIAL_VERBOSE=1
export TRIAL_LIBRARIES=rtc-taken TRIAL_BAD=100 TRIAL_BLIND=0

# series <name> <first round> <rounds> [dice]
series() {
    export JOB_RESULTS="${all}/$1" TRIAL_FIRST=$2 TRIAL_ROUNDS=$3
    unset TRIAL_DICE
    [[ -z "${4:-}" ]] || export TRIAL_DICE=$4
    mkdir -p "${JOB_RESULTS}"
    docs/design/calls/trial/browsers.sh
    echo "$1: $(grep -c 'FAILED' "${JOB_RESULTS}/chrome.txt" || true) failed of $(wc -l < "${JOB_RESULTS}/chrome.txt")" |
        tee -a "${all}/summary.md"
}

if [[ "${part}" == 1 ]]; then
    series same-dice-taken 1 260 1
else
    series new-dice-taken 1001 260
fi
