#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Mutants of text-search, second form (issue 561). Not for merging. Usage: mutants-search2.sh COMMIT
set -o nounset
tree=$PWD
export RUSTC_WRAPPER=
mkdir -p "$OUT"
work=$(mktemp -d "$OUT/mutants-XXXXXX")
git clone -q https://github.com/Preckster/boa.git "$work/boa" && cd "$work/boa" && git checkout -q "$1" || exit 1
cargo fmt -p boa_string --check
echo "fmt=$?"
cargo clippy -p boa_string --all-targets -- -D warnings > "$OUT/clippy-m.txt" 2>&1
echo "clippy=$?"
python3 "$tree/etc/job/boa/mutate.py" "$tree/etc/job/boa/list_search2.py" "$work/boa" "$work/mutants" 2
