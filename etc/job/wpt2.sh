#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Second run of the web platform tests of #2862. Part 1: with the change, the corrected test and
# the new expectations. Part 2: `font` left in `style`.
set -euo pipefail
tests=(tests/wpt/mozilla/tests/mozilla/svg)
case "$JOB_PART" in
  1) tests+=(svg/styling svg/painting/reftests svg/text/reftests) ;;
  2) file=components/script/dom/svg/picture_style.rs
     sed -i "s/None if is_font => .*/None if is_font => { others.push_str(declaration.trim()); others.push(';'); },/" "$file"
     grep -q 'None if is_font => { others' "$file" ;;
esac
./mach build --release
./mach test-wpt --release --always-succeed --log-raw "$JOB_RESULTS/raw-$JOB_PART.log" "${tests[@]}"
