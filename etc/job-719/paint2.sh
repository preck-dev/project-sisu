#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# #719: the broker's tests of painting's queue, then with rules taken out.
set -u
out="${JOB_RESULTS:-/tmp/results}"
mkdir -p "$out"
tests() {
    echo "=== $1" | tee -a "$out/summary.md"
    shift
    timeout 1500 cargo test -p preck-broker "$@" 2>&1 |
        tee -a "$out/log.txt" |
        grep -E "^test .*(FAILED|paint)|test result|panicked|^error|Running" |
        tee -a "$out/summary.md"
    echo "exit ${PIPESTATUS[0]}" | tee -a "$out/summary.md"
}
mutant() {
    if git diff --quiet; then
        echo "$1: NOT APPLIED" >>"$out/summary.md"
    else
        tests "$1" --test paint_waiting
    fi
    git checkout -q -- preck
}
file=preck/broker/src/paint.rs
tests head --test paint_waiting
sed -i 's/message => only_what_is_given_back(message)?,/_ => return None,/' $file
mutant nothing-given-back
sed -i 's/PaintMessage::PipelineExited(..) => message,$/PaintMessage::PipelineExited(..) => return None,/' $file
mutant no-page-exit
sed -i 's/if full \&\& keys.is_empty() \&\& instances.is_empty() {/if false {/' $file
mutant empty-fonts-pass
