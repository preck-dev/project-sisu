#!/bin/sh
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
# Issue 2485. Part 1: memory, times and idlharness before and after. Part 2: mutants of preck-js.
# Part 3: mutants of the Boa topic.
set -ex
case "$JOB_PART" in
1)
    before=072d23ca551c0c36a4431f5c781e799bfb72356a
    f=preck/js/src/boa/dom/interface.rs
    ./mach build --release
    cp target/release/servoshell target/release/servoshell-after
    # Before: the same tree and the same Boa, only interface.rs as it was.
    git fetch --depth 1 origin "$before"
    git checkout FETCH_HEAD -- "$f"
    ./mach build --release
    cp target/release/servoshell target/release/servoshell-before
    git checkout HEAD -- "$f"
    python3 etc/job/late-measure.py measure
    ;;
2)
    python3 etc/job/late-measure.py mutants
    ;;
3)
    git clone --depth 1 -b topic/late-properties https://github.com/Preckster/boa.git ../boa
    python3 etc/job/late-measure.py fork-mutants
    ;;
esac
