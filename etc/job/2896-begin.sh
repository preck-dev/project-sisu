#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Many calls that only look at the first picture (issue #2896), all offered by Chrome. Four parts:
# 1 the dice of round 1 again and again, 2 new dice, 3 the first 60 ms of ours lost on purpose,
# 4 as 2 with a key picture of our own.

set -o errexit
set -o nounset
set -o pipefail

part=${JOB_PART}
all=${JOB_RESULTS}
export JOB_PART=1 TRIAL_CASES=begin TRIAL_OFFERS=browser TRIAL_SECONDS=8 TRIAL_KEEP=3 TRIAL_VERBOSE=1

# series <name> <library> <bad> <first round> <rounds> <blind for ms> [dice]
series() {
    export JOB_RESULTS="${all}/$1" TRIAL_LIBRARIES=$2 TRIAL_BAD=$3 TRIAL_FIRST=$4 TRIAL_ROUNDS=$5 TRIAL_BLIND=$6
    unset TRIAL_DICE
    [[ -z "${7:-}" ]] || export TRIAL_DICE=$7
    mkdir -p "${JOB_RESULTS}"
    docs/design/calls/trial/browsers.sh
    echo "$1: $(grep -c 'FAILED' "${JOB_RESULTS}/chrome.txt" || true) failed of $(wc -l < "${JOB_RESULTS}/chrome.txt")" |
        tee -a "${all}/summary.md"
}

case "${part}" in
    1) series same-dice rtc 100 1 260 0 1 ;;
    2) series new-dice rtc 100 1001 260 0 ;;
    3)
        series blind-good-line rtc 0 1 40 60
        series blind-bad-line rtc 100 2001 120 60
        series blind-bad-line-key rtc-key 100 2001 90 60
        ;;
    4) series new-dice-key rtc-key 100 1001 260 0 ;;
esac
