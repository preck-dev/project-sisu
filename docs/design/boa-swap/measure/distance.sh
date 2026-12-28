#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The figures of docs/design/boa-swap/distance.md (issue #1817), as a job by hand in four parts
# (docs/checks.md, "Jobs by hand"). That page says how to start it and how to read the results.
#
#   1  the web platform tests of milestones 6, 7 and 8 on SpiderMonkey's build
#   2  those of 6a to 6d on Boa's build
#   3  those of 6e, 7 and 8 on Boa's build
#   4  the six kernels and the collection pause, release builds of both engines, in turns on one machine
#
# Without $JOB_PART it does one part on your own machine: `JOB_PART=4 JOB_RESULTS=/tmp/out <this script>`.
set -o errexit
set -o nounset
set -o pipefail

script_element=html/semantics/scripting-1/the-script-element
first=(encoding FileAPI fetch/api/body streams fetch/api/response
    "${script_element}/module" "${script_element}/json-module" "${script_element}/css-module" import-maps
    html/infrastructure/safe-passing-of-structured-data html/webappapis/structured-clone webmessaging IndexedDB)
second=(html/browsers/the-window-object html/browsers/origin/cross-origin-objects html/browsers/windows
    workers wasm/jsapi wasm/webapi)

tests() {
    local name="${1}"
    shift
    # The runner compares with tests/wpt/meta, so its exit code says nothing about Boa.
    ./mach test-wpt --processes 4 --log-raw "${JOB_RESULTS}/${name}.log" "$@" >"${JOB_RESULTS}/${name}.txt" 2>&1 || true
    tail -n 30 "${JOB_RESULTS}/${name}.txt"
    grep -q '"suite_end"' "${JOB_RESULTS}/${name}.log" || {
        echo "the run of ${name} did not end"
        exit 1
    }
    gzip -f "${JOB_RESULTS}/${name}.log" "${JOB_RESULTS}/${name}.txt"
}

case "${JOB_PART}" in
1)
    ./mach build --locked --features spidermonkey
    tests sm "${first[@]}" "${second[@]}"
    ;;
2)
    ./mach build --locked --features boa
    tests boa-first "${first[@]}"
    ;;
3)
    ./mach build --locked --features boa
    tests boa-second "${second[@]}"
    ;;
4)
    programs="$(mktemp -d)"
    ./mach build --release --locked --features boa
    cp target/release/servoshell "${programs}/boa"
    ./mach build --release --locked --features spidermonkey
    cp target/release/servoshell "${programs}/sm"
    measure=docs/design/boa-swap/measure
    export RUNS=1
    for _ in 1 2 3 4 5 6 7; do
        "${measure}/run_kernels.sh" "${programs}/boa" boa
        "${measure}/run_kernels.sh" "${programs}/sm" sm-nojit --pref js_disable_jit=true
        "${measure}/run_kernels.sh" "${programs}/sm" sm
    done | tee "${JOB_RESULTS}/kernels.txt"
    python3 "${measure}/kernel_table.py" <"${JOB_RESULTS}/kernels.txt" | tee "${JOB_RESULTS}/summary.md"
    python3 "${measure}/gc_pause.py" --runs 5 "boa=${programs}/boa" \
        "sm-nojit=${programs}/sm,--pref,js_disable_jit=true" | tee "${JOB_RESULTS}/pause.txt"
    ;;
*)
    echo "there is no part ${JOB_PART}"
    exit 2
    ;;
esac
