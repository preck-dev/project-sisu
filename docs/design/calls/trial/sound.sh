#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Two programs exchange sound over UDP on this computer: each library with itself and the two
# with each other, without loss and with 5 % of the datagrams thrown away on each side. Then
# many short calls, for the time until they are connected.
# Run it in this folder: ./sound.sh [seconds] [short calls of each kind]

set -o errexit
set -o nounset
set -o pipefail

seconds=${1:-20}
short=${2:-40}
cargo build --release -p trial-common -p sound-rtc -p sound-str0m
bin=${CARGO_TARGET_DIR:-target}/release
pairs=("str0m str0m" "rtc rtc" "str0m rtc" "rtc str0m")

# call <offers> <answers> <folder> <seconds> <loss> <round>
call() {
    "${bin}/sound-$1" offer "$3" "$4" "$5" "$6" &
    local first=$! one=0 two=0
    "${bin}/sound-$2" answer "$3" "$4" "$5" "$6" || two=$?
    wait "${first}" || one=$?
    [[ "${one}${two}" == 00 ]] || echo "FAILED: ${one} ${two}"
}

cat /proc/loadavg
for loss in 0 50; do
    for pair in "${pairs[@]}"; do
        read -r offers answers <<< "${pair}"
        for round in 1 2 3; do
            folder=$(mktemp -d)
            echo "== ${offers} offers, ${answers} answers, ${loss} of 1000 thrown away, round ${round}"
            call "${offers}" "${answers}" "${folder}" "${seconds}" "${loss}" "${round}"
            "${bin}/judge" "${folder}" "${seconds}" || echo "judge: FAILED"
        done
    done
done

echo "== the time until the side that offers is connected, ${short} calls of each kind, in ms"
for loss in 0 50 200; do
    for pair in "${pairs[@]}"; do
        read -r offers answers <<< "${pair}"
        for round in $(seq "${short}"); do
            call "${offers}" "${answers}" "$(mktemp -d)" 1 "${loss}" "${round}" 2>&1
        done > short.txt
        # Only a call whose offering side was connected has a time.
        mapfile -t times < <(grep -oP '^offer: connected after \K[0-9.]+' short.txt | sort -n)
        count=${#times[@]}
        failed=$(grep -c FAILED short.txt) || true
        what="${offers} offers, ${answers} answers, ${loss} of 1000 thrown away: ${count} connected, ${failed} failed"
        if [[ "${count}" == 0 ]]; then
            echo "${what}"
            continue
        fi
        half=${times[(count + 1) / 2 - 1]}
        most=${times[count * 9 / 10 - 1]}
        echo "${what}; half within ${half}, nine of ten within ${most}, longest ${times[-1]}"
    done
done
cat /proc/loadavg

echo "== what each library brings (crates, without the trial's own)"
for library in rtc str0m; do
    cargo tree -p "sound-${library}" -e normal --prefix none | sed 's/ (\*)$//' | sort -u > "${library}.tree"
    strip -o "${library}.stripped" "${bin}/sound-${library}"
    crates=$(grep -vcE '^(trial-common|sound-|opus-pure|libc )' "${library}.tree") || true
    echo "${library}: ${crates} crates, $(stat -c %s "${library}.stripped") bytes of program"
done
