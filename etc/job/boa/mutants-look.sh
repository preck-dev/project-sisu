#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Mutants of a topic of the Boa fork (issue 561). Not for merging. Usage: mutants.sh COMMIT LIST
set -o nounset
tree=$PWD
export RUSTC_WRAPPER=
mkdir -p "$OUT"
work=$(mktemp -d "$OUT/mutants-XXXXXX")
git clone -q https://github.com/Preckster/boa.git "$work/boa" && cd "$work/boa" && git checkout -q "$1" || exit 1
cargo test -p boa_engine --features boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum --lib -- typed_array conversions neg_of_the_smallest value::tests 2>&1 | grep -E "^error|FAILED|panicked|^test result|-->" | head -40
python3 "$tree/etc/job/boa/mutate.py" "$tree/etc/job/boa/$2" "$work/boa" "$work/mutants" 2
