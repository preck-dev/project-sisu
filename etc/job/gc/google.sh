#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Part 1 of run.sh on another machine: run.sh works in the folder above its checkout, so it gets a folder of its own.
set -u
work=$PWD/inner
[ -e "$work" ] && { echo "$work exists already"; exit 1; }
mkdir -p "$work/sisu" || exit 1
cp -r etc docs rust-toolchain.toml "$work/sisu/" || exit 1
# Boa is formatted and built by its own settings, not by those of the checkout around it.
: > rustfmt.toml
[ -e .cargo/config.toml ] && mv .cargo/config.toml .cargo/config.toml.away
export JOB_PART=1 JOB_RESULTS=$OUT/young-tests
mkdir -p "$JOB_RESULTS" || exit 1
cd "$work/sisu" || exit 1
bash etc/job/gc/run.sh
