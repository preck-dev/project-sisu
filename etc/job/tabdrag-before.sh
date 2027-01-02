#!/usr/bin/env bash

# Copyright (c) Preck.Dev

# Issue #2942: a Windows release program of the window without the change, LTO off, to measure
# dragging a tab from the screen. A job by hand.
set -o errexit
set -o nounset
set -o pipefail

export CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16

# mach ends with "No Servo binary found" after a good build of preck-shell alone.
./mach build --release --media-stack dummy --locked -p preck-shell ||
    test -f target/release/preck-shell.exe
mkdir -p "$JOB_RESULTS/before"
cp target/release/preck-shell.exe "$JOB_RESULTS/before/"
