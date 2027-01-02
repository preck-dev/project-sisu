#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Issue #2760: the rule for a page that is left is asked in two places. Takes out both, and
# then only the second while the next page has idle callbacks of its own.
set -uo pipefail

OUT=${JOB_RESULTS:-$OUT}
summary="$OUT/summary.md"
thread=components/script/event_loop/script_thread.rs
test=components/servo/tests/idle_callbacks.rs
export NEXTEST_STATUS_LEVEL=pass

run() { # name
    timeout 3000 ./mach test-unit -p servo a_page_that_is_left_has_no_callbacks > "$OUT/$1.log" 2>&1
    local got=$?
    {
        echo "- $1: exit $got"
        grep -E '^ +(PASS|FAIL|TIMEOUT|SIG[A-Z]+) |Summary|panicked at|^ +(left|right):|waited for|^error' "$OUT/$1.log" |
            sort -u | head -20 | sed 's/^/    /'
    } >> "$summary"
}

replace() { # file, sed expression, number of changed lines
    cp "$1" "$OUT/before.rs"
    sed -i "$2" "$1"
    local changed
    changed=$(diff "$OUT/before.rs" "$1" | grep -c '^>')
    if [[ "$changed" != "$3" ]]; then
        echo "- NOT APPLIED: $2 changed $changed lines" >> "$summary"
        exit 1
    fi
}

first='/fn next_event/,/if idle_callbacks_wait/s/document\.is_fully_active() \&\& //'
second='/fn run_an_idle_callback/,/let mut hidden_until/s/document\.is_fully_active())$/document.is_fully_active() || true)/'
busy='/wait_for("location.pathname === .\/next/a\    page.run("(function tick() { requestIdleCallback(tick); })(); 0");'

run unchanged

replace "$thread" "$first" 1
replace "$thread" "$second" 1
run both-filters-out
git checkout -q "$thread"

replace "$test" "$busy" 1
run next-page-busy-unchanged
replace "$thread" "$second" 1
run next-page-busy-second-filter-out
git checkout -q "$thread" "$test"
