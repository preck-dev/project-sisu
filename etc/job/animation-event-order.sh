#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# The order of animation events (issue #1230): the engine tests, each rule taken out once, and
# the expectations of web-animations/.
#   part 1: SpiderMonkey: writes tests/wpt/meta/web-animations and runs the directory again.
#   part 2: Boa: the engine tests with the change, without it and with one rule taken out, then
#           the directory against part 1's kind of expectations.
set -uo pipefail
out="$JOB_RESULTS"
dir=tests/wpt/tests/web-animations
base=ca01c267e625985879354d0fa33d797847b3eb1c

wpt() { # name
  ./mach test-wpt --log-raw "$out/$1.raw.log" "$dir" >"$out/$1.txt" 2>&1
  echo "test-wpt $1: exit $?" >>"$out/summary.md"
  tail -n 120 "$out/$1.txt"
}

unit() { # name
  ./mach test-unit -p servo animation >"$out/test-$1.txt" 2>&1
  local code=$?
  echo "engine tests, $1: exit $code" >>"$out/summary.md"
  grep -E 'PASS|FAIL|TIMEOUT|Summary|^error|panicked|left:|right:' "$out/test-$1.txt" | tail -n 60
}

if [ "$JOB_PART" = 1 ]; then
  ./mach build --locked --features spidermonkey >"$out/build.txt" 2>&1 || { tail -n 80 "$out/build.txt"; exit 1; }
  wpt first
  ./mach update-wpt "$out/first.raw.log" >"$out/update.txt" 2>&1
  echo "update-wpt: exit $?" >>"$out/summary.md"
  cp -r tests/wpt/meta/web-animations "$out/meta"
  wpt second
else
  unit with-the-change
  D=components/script/dom
  E=$D/animations/eventorder.rs
  mutant() { # name, file, sed expression
    cp "$2" /tmp/kept
    sed -i "$3" "$2"
    if cmp -s "$2" /tmp/kept; then
      echo "MUTANT $1 DID NOT APPLY" >>"$out/summary.md"
    else
      unit "mutant-$1"
    fi
    cp /tmp/kept "$2"
  }
  mutant no-sort $E 's/events.sort_by_cached_key(.*;$/let _ = \&mut positions;/'
  mutant elements-not-after-objects $E 's/^            for_element,$/            for_element: false,/'
  mutant no-pseudo-order $E 's/Some(PseudoElement::Before) => 2,/Some(PseudoElement::Before) => 4,/'
  mutant shadow-root-last $E 's/path.push(0);/path.push(usize::MAX);/'
  mutant one-class $E 's/key.class = 1;/key.class = 0;/'
  mutant negative-delay $D/document/animation_manager.rs 's/animation.delay.min(0.)$/animation.delay/'
  mutant no-flush-on-cancel $D/animations/animation.rs 's/document.script_animations().tell_canceled(cx);/{}/'
  # Without the change at all: the test on the script crate of dev.
  git fetch -q --depth 1 origin "$base"
  cp -r components/script /tmp/script-new
  git checkout -q "$base" -- components/script
  unit without-the-change
  cp -r /tmp/script-new/. components/script/
  ./mach build --locked >"$out/build.txt" 2>&1 || { tail -n 80 "$out/build.txt"; exit 1; }
  wpt boa
  ./mach update-wpt "$out/boa.raw.log" >"$out/update.txt" 2>&1
  cp -r tests/wpt/meta/web-animations "$out/meta"
fi
cat "$out/summary.md"
