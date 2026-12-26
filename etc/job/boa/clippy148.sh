#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Format and Clippy of the last commit of the elements of arrays, with the fork's compiler (issue 561). Not for merging.
unset RUSTFLAGS
export RUSTUP_TOOLCHAIN=1.99.1 RUSTC_WRAPPER=
rustup toolchain install 1.99.1 --profile minimal -c rustfmt -c clippy
side=$(dirname "$PWD")/elements
git clone -q https://github.com/Preckster/boa.git "$side" && cd "$side" && git checkout -q 75ded19ae425fec767f55402f4ee18835cc35f61 || exit 1
cargo fmt --all --check
echo "fmt=$?"
cargo clippy --keep-going -p boa_engine --all-targets \
    --features boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum -- -D warnings \
    -A clippy::assert_is_empty -A clippy::struct_excessive_bools > "$JOB_RESULTS/clippy.txt" 2>&1
echo "clippy=$?"
grep -E '^error' -A8 "$JOB_RESULTS/clippy.txt" | head -60
