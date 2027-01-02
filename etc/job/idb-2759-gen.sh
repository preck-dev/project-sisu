#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# One mutant of the IndexedDB transactions against the unit tests (#2759).
cd "$(dirname "$0")/../.." || exit 1
export OUT=${JOB_RESULTS:-${OUT:-.}}
F=components/storage/indexeddb/mod.rs python3 - <<'EOF' || exit 1
import os
p = os.environ["F"]
old = ".fold(committed, |number, reached| number.max(*reached))"
new = ".fold(committed, |number, _| number)"
s = open(p).read()
assert s.count(old) == 1, s.count(old)
open(p, "w").write(s.replace(old, new))
EOF
./mach test-unit -p servo-storage -- indexeddb delete_database > "$OUT/m-no-generated.log" 2>&1
echo "m-no-generated: $?"
grep -E "Summary|^ +FAIL|^error|left:|right:" "$OUT/m-no-generated.log" | sort -u | head -20
