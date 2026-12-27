#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Build, the tests of the change, and its mutants.
cd "${GITHUB_WORKSPACE:-.}" || exit 1
: "${JOB_RESULTS:=$OUT}"
R="$JOB_RESULTS/summary.md"
: >"$R"
status=0
step() {
    name="$1"; shift
    if "$@" >"$JOB_RESULTS/$name.log" 2>&1; then echo "- $name: ok" >>"$R"; else echo "- $name: FAILED" >>"$R"; status=1; fi
    tail -60 "$JOB_RESULTS/$name.log"
}
TEST=tests/wpt/mozilla/tests/mozilla/svg
step unit cargo test -p servo-pixels --test conic
step build ./mach build -d
step wpt ./mach test-wpt -d "$TEST"
step clippy ./mach clippy -p servo-pixels -p servo-script

if [ "$status" != 0 ]; then
    echo "- mutants: not run" >>"$R"
    cat "$R"
    exit 1
fi

cp components/pixels/conic.rs /tmp/conic.rs.keep
mutant() {
    sed -i "$1" components/pixels/conic.rs
    if cmp -s components/pixels/conic.rs /tmp/conic.rs.keep; then echo "- mutant $2: NOT APPLIED" >>"$R"; return; fi
    if cargo test -p servo-pixels --test conic >"$JOB_RESULTS/mutant-$2.log" 2>&1; then
        echo "- mutant $2: SURVIVED" >>"$R"
    else
        echo "- mutant $2: caught ($(grep -cE "^test .*FAILED" "$JOB_RESULTS/mutant-$2.log") tests failed)" >>"$R"
    fi
    cp /tmp/conic.rs.keep components/pixels/conic.rs
}
mutant 's/\*position = largest;/let _ = largest;/' no-monotonic-places
mutant 's/x.atan2(-y) - self.angle/x.atan2(-y)/' no-start-angle
mutant 's/if repeating {/if repeating \&\& false {/' no-repeat
mutant 's/f32::from(from\[3\]) \* (1. - share)/255. * (1. - share)/' no-premultiply

cp components/script/dom/svg/foreign_object.rs /tmp/foreign.rs.keep
script_mutant() {
    sed -i "$1" components/script/dom/svg/foreign_object.rs
    if cmp -s components/script/dom/svg/foreign_object.rs /tmp/foreign.rs.keep; then echo "- mutant $2: NOT APPLIED" >>"$R"; return; fi
    if ! ./mach build -d >"$JOB_RESULTS/mutant-$2-build.log" 2>&1; then
        echo "- mutant $2: did not build" >>"$R"
    elif ./mach test-wpt -d "$TEST/foreign-object-fill.html" >"$JOB_RESULTS/mutant-$2.log" 2>&1; then
        echo "- mutant $2: SURVIVED" >>"$R"
    else
        echo "- mutant $2: caught" >>"$R"
    fi
    cp /tmp/foreign.rs.keep components/script/dom/svg/foreign_object.rs
}
script_mutant 's/!is_empty(content.upcast())/false/' text-is-filled
script_mutant 's/!is_plain_block(&style)/false/' any-box-is-filled
script_mutant 's/| "requiredExtensions" | "requiredFeatures"//' conditions-kept

sed -i 's/foreign_object.apply(cx, nodes);/let _ = foreign_object;/' components/script/dom/svg/picture_style.rs
if grep -q "let _ = foreign_object;" components/script/dom/svg/picture_style.rs; then
    ./mach build -d >"$JOB_RESULTS/mutant-build.log" 2>&1
    if ./mach test-wpt -d "$TEST/foreign-object-fill.html" >"$JOB_RESULTS/mutant-nothing-drawn.log" 2>&1; then
        echo "- mutant nothing-drawn: SURVIVED" >>"$R"
    else
        echo "- mutant nothing-drawn: caught" >>"$R"
    fi
    tail -20 "$JOB_RESULTS/mutant-nothing-drawn.log"
else
    echo "- mutant nothing-drawn: NOT APPLIED" >>"$R"
fi
cat "$R"
exit $status
