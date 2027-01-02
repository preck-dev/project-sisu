# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

OUT=${JOB_RESULTS:-out}
mkdir -p "$OUT"
exec >"$OUT/log.txt" 2>&1
S=components/storage/indexeddb/engines/sqlite.rs
cp "$S" "$S.keep"
sed -i '/let _ = callback.send(within_quota(&connection, &counted, || {$/{N;/index::fill/s/&counted/\&None/}' "$S"
if cmp -s "$S" "$S.keep"; then
  echo "NOT APPLIED fill-unwrapped"
else
  cargo test --no-fail-fast -p servo-storage
  echo "EXIT storage fill-unwrapped $?"
fi
cp "$S.keep" "$S"
rm "$S.keep"
grep -E "EXIT|NOT APPLIED|panicked|^error" "$OUT/log.txt" >"$OUT/summary.md"
