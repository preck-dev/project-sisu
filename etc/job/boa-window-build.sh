#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Job for issue #2014, two parts: part 1 builds the window on SpiderMonkey, part 2 on Boa.

set -o errexit
set -o nounset
set -o pipefail

engines=(sm boa)
engine=${engines[$((JOB_PART - 1))]}
out="${PWD}/target/boa-window"
results="${JOB_RESULTS}"
if command -v cygpath >/dev/null; then
    results=$(cygpath -u "${JOB_RESULTS}")
else
    # The runner's 16 GB are too few to link the instrumented program as one (exit code 143).
    sudo fallocate -l 32G /mnt/swap-build || sudo fallocate -l 24G /swap-build
    swap=/mnt/swap-build
    [[ -e ${swap} ]] || swap=/swap-build
    sudo chmod 600 "${swap}"
    sudo mkswap "${swap}"
    sudo swapon "${swap}"
    free -h
    df -h / /mnt
    # What the memory and the disk were when it ended, if it ends badly again.
    (while sleep 60; do
        free -m | tail -n 2
        df -h / | tail -n 1
    done) &
    trap 'kill $! 2>/dev/null || true' EXIT
fi

bash docs/measurements/boa-window/run.sh "${out}" build "${engine}"
tar -C "${out}/bin" -cf - . | xz -T0 -6 >"${results}/bin-${engine}.tar.xz"
ls -l "${results}"
