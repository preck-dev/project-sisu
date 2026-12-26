#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue #2031. Part 1 (SpiderMonkey) and part 2 (Boa): the web platform tests that use a
# BroadcastChannel, with the change and with the comparison as it was before. Part 3: the new
# tests, and what they say when a rule is taken out.
set -euo pipefail

summary="${JOB_RESULTS}/summary.md"
constellation=components/constellation/constellation.rs
pipeline=components/constellation/pipeline.rs
gate=preck/broker/src/constellation.rs

# change <file> <sed expression>: fails if nothing changes.
change() {
    cp "$1" "${RUNNER_TEMP}/kept.rs"
    sed -i "$2" "$1"
    if cmp -s "$1" "${RUNNER_TEMP}/kept.rs"; then
        echo "nothing changed: $2" | tee -a "${summary}"
        exit 1
    fi
}

as_before='s/pipeline\.origin(), pipeline\.event_loop/pipeline.load_data.url.origin(), pipeline.event_loop/'

if [[ "${JOB_PART}" != 3 ]]; then
    features=()
    engine=sm
    if [[ "${JOB_PART}" = 2 ]]; then
        features=(--features boa)
        engine=boa
    fi
    tests=(webmessaging html/browsers/the-window-object html/browsers/windows
        html/browsers/origin html/cross-origin-opener-policy html/semantics/links
        html/infrastructure/safe-passing-of-structured-data
        html/browsers/browsing-the-web/back-forward-cache workers/SharedWorker-creator-gone-broadcastchannel.https.window.js)
    for state in after before; do
        rm -f target/debug/servoshell
        if [[ "${state}" = before ]]; then
            change "${constellation}" "${as_before}"
        fi
        ./mach build --locked "${features[@]}"
        ./mach test-wpt --processes 4 --log-raw "${JOB_RESULTS}/${engine}-${state}.raw.log" \
            "${tests[@]}" > "${JOB_RESULTS}/${engine}-${state}.txt" 2>&1 || true
        ./mach test-wpt --multiprocess --processes 4 \
            --log-raw "${JOB_RESULTS}/${engine}-${state}-processes.raw.log" \
            webmessaging/broadcastchannel > "${JOB_RESULTS}/${engine}-${state}-processes.txt" 2>&1 || true
        for log in "${engine}-${state}" "${engine}-${state}-processes"; do
            jq -R -r 'fromjson? | select(.action == "test_status" or .action == "test_end")
                | [.test, (.subtest // "-"), .status] | @tsv' \
                "${JOB_RESULTS}/${log}.raw.log" | sort > "${JOB_RESULTS}/${log}.tsv"
            echo "${log}: $(cut -f 2 "${JOB_RESULTS}/${log}.tsv" | grep -c '^-$') tests ended" >> "${summary}"
            gzip -f "${JOB_RESULTS}/${log}.raw.log"
        done
    done
    for kind in "" "-processes"; do
        {
            echo "Before (<) and after (>), ${engine}${kind}:"
            echo '```'
            diff "${JOB_RESULTS}/${engine}-before${kind}.tsv" "${JOB_RESULTS}/${engine}-after${kind}.tsv" || true
            echo '```'
        } >> "${summary}"
    done
    exit 0
fi

engine_tests() { cargo nextest run --locked --no-fail-fast -p servo --test multiprocess -E 'test(/^test_pages_of_an_origin/)'; }
unit_tests() { cargo nextest run --locked --no-fail-fast -p servo-constellation --features multiprocess -E 'test(/^pipeline::tests::/)'; }
gate_tests() { cargo test --locked -p preck-broker --test pages check_1; }

# try <name> <tests> <file> <sed expression>
try() {
    local result=0
    if [[ -n "$3" ]]; then
        change "$3" "$4"
    fi
    "$2" > "${JOB_RESULTS}/$1.log" 2>&1 || result=$?
    {
        echo "$1: exit ${result}"
        echo '```'
        grep -E 'could not compile|^ +(FAIL|PASS|TIMEOUT) |^ +Summary|^test .* \.\.\. FAILED|^test result|waited for' \
            "${JOB_RESULTS}/$1.log" | sort -u || true
        echo '```'
    } >> "${summary}"
    if [[ -n "$3" ]]; then
        cp "${RUNNER_TEMP}/kept.rs" "$3"
        touch "$3"
    fi
}

try gate-unchanged gate_tests "" ""
try gate-any-final-address gate_tests "${gate}" 's/if record\.may_be_final_url_of(pipeline, url) {/if record.may_be_final_url_of(pipeline, url) || true {/'
try gate-any-history-address gate_tests "${gate}" 's/if record\.may_change_history_to(pipeline, url) {/if record.may_change_history_to(pipeline, url) || true {/'
try unit-unchanged unit_tests "" ""
try unit-no-flags unit_tests "${pipeline}" 's/determine_the_origin(Some(&url), sandboxing_flags, /determine_the_origin(Some(\&url), sandboxing_flags \& SandboxingFlagSet::empty(), /'
try unit-keeps-fragment unit_tests "${pipeline}" 's/^    url\.set_fragment(None);/    url.set_fragment(Some("top"));/'
try unit-no-initiator unit_tests "${pipeline}" 's/=> Some(MutableOrigin::from_snapshot(origin\.clone())),/=> Some(MutableOrigin::from_snapshot(origin.clone())).filter(|_| false),/'
try engine-unchanged engine_tests "" ""
try engine-as-before engine_tests "${constellation}" "${as_before}"
