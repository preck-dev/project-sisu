#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The elements of arrays, last commit (issue 561). Not for merging.
# Part 1: format, all tests, Clippy, Test262 against the base. Part 2: mutants.
export OUT=$JOB_RESULTS
unset RUSTFLAGS
export RUSTUP_TOOLCHAIN=1.99.1
rustup toolchain install 1.99.1 --profile minimal -c rustfmt -c clippy
case $JOB_PART in
1) bash etc/job/boa/t262-each.sh base=1507cdb202c72082800475c5f4f07afb5629fd1a elements=40eebd8fa177e45c86cd01808dff012a2ab07781 ;;
2) bash etc/job/boa/mutants.sh 40eebd8fa177e45c86cd01808dff012a2ab07781 list_elements3.py ;;
esac
