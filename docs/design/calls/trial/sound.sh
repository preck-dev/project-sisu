#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Two programs exchange sound over UDP on this computer: each library with itself and the two
# with each other, without loss and with 5 % of the datagrams thrown away on each side.
# Run it in this folder: ./sound.sh [seconds]
set -eu
seconds=${1:-20}
cargo build --release --locked -p trial-common -p sound-rtc -p sound-str0m
bin=${CARGO_TARGET_DIR:-target}/release
cat /proc/loadavg
for loss in 0 50; do
    for pair in "str0m str0m" "rtc rtc" "str0m rtc" "rtc str0m"; do
        set -- $pair
        for round in 1 2 3; do
            folder=$(mktemp -d)
            echo "== $1 offers, $2 answers, $loss of 1000 thrown away, round $round"
            "$bin/sound-$1" offer "$folder" "$seconds" "$loss" &
            first=$!
            "$bin/sound-$2" answer "$folder" "$seconds" "$loss" && second=0 || second=$?
            wait $first && first=0 || first=$?
            if [ "$first$second" = 00 ]; then
                "$bin/judge" "$folder" "$seconds" || echo "judge: FAILED"
            else
                echo "FAILED: $first $second"
            fi
        done
    done
done
cat /proc/loadavg
echo "== what each library brings (crates, without the trial's own)"
for library in rtc str0m; do
    cargo tree --locked -p "sound-$library" -e normal --prefix none | sort -u > "$library.tree"
    echo "$library: $(grep -vcE '^(trial-common|sound-|opus-pure|libc)' "$library.tree") crates"
    ls -l "$bin/sound-$library"
done
