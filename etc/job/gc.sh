#!/bin/sh
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Job only, not committed. The collection of a hidden tab (#2638): test, mutants, SpiderMonkey build.
OUT="$JOB_RESULTS"; mkdir -p "$OUT"
F=components/script/event_loop/script_thread.rs
cp "$F" /tmp/orig.rs
run() {
  ./mach test-unit -p servo -- test_a_hidden_tab test_a_page_on_view_is_not_collected_soon test_a_discarded_page_of_a_hidden >"$OUT/$1.log" 2>&1
  echo "$1 $?" >>"$OUT/summary.txt"
  grep -E "PASS|FAIL|TIMEOUT|panicked|Summary|^error" "$OUT/$1.log" | tee -a "$OUT/summary.txt"
}
# m1: never collected. m2: once only. m3: at every look. m4: also on view. m5: also with sound.
mutant() {
  case $1 in
    1) sed -i 's/^                collect_all_and_shrink(cx);/                let _ = \&cx;/' "$F" ;;
    2) sed -i 's/\.is_none_or(|after| script_heap_bytes(cx) >= after + GROWTH);/.is_none();/' "$F" ;;
    3) sed -i 's/\.is_none_or(|after| script_heap_bytes(cx) >= after + GROWTH);/.is_none_or(|_| GROWTH > 0);/' "$F" ;;
    4) sed -i 's/if delay <= 0 || !self\.nothing_is_on_view() || /if delay <= 0 || /' "$F" ;;
    5) sed -i 's/ || self\.a_pause_would_be_noticed() {/ {/' "$F" ;;
  esac
  cmp -s "$F" /tmp/orig.rs && echo "m$1 not applied" >>"$OUT/summary.txt"
  run "m$1"
  cp /tmp/orig.rs "$F"
}
case $JOB_PART in
  1) run as-it-is; mutant 1 ;;
  2) mutant 2; mutant 3 ;;
  3) mutant 4; mutant 5
     ./mach check -p servoshell --no-default-features --features spidermonkey >"$OUT/sm.log" 2>&1
     echo "sm-check $?" >>"$OUT/summary.txt"
     grep -E -A10 "^error" "$OUT/sm.log" | head -60 ;;
esac
cat "$OUT/summary.txt"
