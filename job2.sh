#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# #2008: the engine and net tests, then mutants. Part 1: net. Part 2: engine.
set -u
R="$JOB_RESULTS"

note() { echo "$*" | tee -a "$R/summary.md"; }
net_tests() {
    ./mach test-unit -p net -- -E 'test(/navigation|timing|secure_connection/)'
}
engine_tests() {
    ./mach test-unit -p servo -- -E 'binary(multiprocess) & test(/performance_/)'
}
mutant() { # name file sed-expression tests
    cp "$2" /tmp/mutant.orig
    sed -i "$3" "$2"
    if cmp -s "$2" /tmp/mutant.orig; then note "- mutant $1: NOT APPLIED"; return; fi
    if "$4" >"$R/mutant-$1.log" 2>&1; then note "- mutant $1: SURVIVES"
    elif grep -qE "tests? run:" "$R/mutant-$1.log"; then note "- mutant $1: caught"
    else note "- mutant $1: DID NOT BUILD"; fi
    cp /tmp/mutant.orig "$2"
    touch "$2"
}
baseline() { # name tests
    if "$2" >"$R/$1.log" 2>&1; then note "- $1: pass"; return 0; fi
    note "- $1: FAIL"
    grep -E "^error|panicked|FAIL|assert|left:|right:" "$R/$1.log" | head -40 >>"$R/summary.md"
    return 1
}

case "$JOB_PART" in
1)
    baseline net-tests net_tests || exit 0
    mutant connect-end components/net/connector.rs \
        's/connection_end_time: Some(CrossProcessInstant::now()),/connection_end_time: None,/' net_tests
    mutant request-start components/net/http_loader.rs \
        's/timing.request_start = timing.request_start.max(timing_info.connection_end_time);/let _ = 0;/' net_tests
    mutant response-start components/net/http_loader.rs \
        's/set_attribute(ResourceAttribute::ResponseStart)/set_attribute(ResourceAttribute::FinalServiceWorkerStartTime)/' net_tests
    mutant navigation-fill components/net/fetch/methods.rs \
        's/let navigation = request.mode == RequestMode::Navigate \&\& !response.is_network_error();/let navigation = false;/' net_tests
    ;;
2)
    baseline engine-tests engine_tests || exit 0
    mutant early-timing components/script/dom/servoparser/mod.rs \
        's/if let Some(timing) = response_timing {/if let Some(timing) = response_timing.filter(|_| false) {/' engine_tests
    ;;
esac
note "done part $JOB_PART"
