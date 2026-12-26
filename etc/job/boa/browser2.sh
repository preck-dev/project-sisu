#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

set -o nounset
tree=$PWD
mkdir -p "$OUT"
work=$(mktemp -d "$OUT/browser-XXXXXX")
mv "$tree/m-src" "$work/m"
step() { echo "=== $(date +%H:%M:%S) $*"; }
step BROWSER
printf '\n[patch."https://github.com/Preckster/boa"]\nboa_engine = { path = "%s/core/engine" }\nboa_gc = { path = "%s/core/gc" }\n' "$work/m" "$work/m" >> Cargo.toml
./mach build --release --features boa > "$OUT/servoshell2.txt" 2>&1
echo "servoshell: $?"
grep -E '^error' -A12 "$OUT/servoshell2.txt" | head -n 40
cp target/release/servoshell "$OUT/servoshell-m2"
step END
