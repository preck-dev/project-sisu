#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue #2037. Part 1: the engine test on Boa. Part 2: the unit tests, and what they say when a
# rule is taken out.
set -euo pipefail

summary="${JOB_RESULTS}/summary.md"

# try <name> <file> <sed expression> <command...>: a sed expression that changes nothing is an error.
try() {
    local name="$1" file="$2" expression="$3" result=0
    shift 3
    if [[ -n "${file}" ]]; then
        cp "${file}" "${RUNNER_TEMP}/kept.rs"
        sed -i "${expression}" "${file}"
        if cmp -s "${file}" "${RUNNER_TEMP}/kept.rs"; then
            echo "nothing changed: ${name}" | tee -a "${summary}"
            exit 1
        fi
    fi
    "$@" > "${JOB_RESULTS}/${name}.log" 2>&1 || result=$?
    {
        echo "${name}: exit ${result}"
        echo '```'
        grep -E 'could not compile|^error|^ +(FAIL|PASS|TIMEOUT) |^ +Summary|waited for' \
            "${JOB_RESULTS}/${name}.log" | sort -u || true
        echo '```'
    } >> "${summary}"
    if [[ -n "${file}" ]]; then
        cp "${RUNNER_TEMP}/kept.rs" "${file}"
        touch "${file}"
    fi
}

if [[ "${JOB_PART}" = 1 ]]; then
    # The default features of `servo` with the engine swapped: with both on, SpiderMonkey's side of
    # `script` does not compile beside Boa's.
    try boa-engine "" "" cargo nextest run --locked --no-fail-fast -p servo --no-default-features \
        --features boa,aws-lc-rs,bundled,clipboard,default_tooling,multiprocess \
        --test multiprocess -E 'test(/^test_pages_of_an_origin/)'
    exit 0
fi

unit=(cargo nextest run --locked --no-fail-fast -p servo-constellation --features multiprocess
    -E 'test(/^pipeline::tests::/) | test(/check_2_/)')
try unit-unchanged "" "" "${unit[@]}"
try unit-any-claimed-address components/constellation/pipeline.rs \
    's/^    (origin_of_document(claimed, load_origin, sandboxing_flags) == origin)\.then_some/    (origin_of_document(claimed, load_origin, sandboxing_flags) == origin || true).then_some/' \
    "${unit[@]}"
try unit-any-process components/constellation/event_loop.rs \
    's/return record\.holds_site_of_origin(origin);/return record.holds_site_of_origin(origin) || true;/' \
    "${unit[@]}"
