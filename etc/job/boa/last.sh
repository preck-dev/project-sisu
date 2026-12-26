#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Format, Clippy, tests and mutants of the last commit of text-search (issue 561). Not for merging.
export OUT=$JOB_RESULTS
unset RUSTFLAGS
export RUSTUP_TOOLCHAIN=1.99.1
rustup toolchain install 1.99.1 --profile minimal -c rustfmt -c clippy
bash etc/job/boa/mutants-search3.sh 11a2d770205b06fff3b7efe852f2a32efbb0c538
