#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Issue #1993: the engine test of the mend, as it is and with each half of the mend taken out.
set -uo pipefail
summary="$JOB_RESULTS/summary.md"
options=components/script/dom/html/document_metadata/processingoptions.rs
favicon=components/script/dom/document/favicon.rs
wrong=0

try_test() {
    local name=$1 expected=$2 log="$JOB_RESULTS/$1.log" got=failed ran=no
    ./mach test-unit -p servo page_of_an_icon >"$log" 2>&1 && got=passed
    grep -q 'test_icons_and_links_name_their_page' "$log" && ran=yes
    echo "- $name: the test $got (expected: $expected), ran: $ran" | tee -a "$summary"
    grep -E -A3 'panicked at|^error' "$log" | head -20
    if [ "$got" != "$expected" ] || [ "$ran" != yes ]; then wrong=1; fi
}

try_test as-it-is passed

sed -i '/\.pipeline_id(Some(global\.pipeline_id()))/d' "$options"
git diff --stat
git diff --quiet "$options" && { echo "mutant 1 did not apply" | tee -a "$summary"; wrong=1; }
try_test link-request-names-no-pipeline failed
git checkout "$options"

sed -i -e 's/\.with_global_scope(window\.as_global_scope())/.pipeline_id(Some(window.pipeline_id()))/' \
    -e 's/^use crate::fetch::fetch::{/#[allow(unused_imports)]\n&/' "$favicon"
git diff --stat
git diff --quiet "$favicon" && { echo "mutant 2 did not apply" | tee -a "$summary"; wrong=1; }
try_test fallback-icon-has-no-client failed
git checkout "$favicon"

exit $wrong
