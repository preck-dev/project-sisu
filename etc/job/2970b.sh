#!/bin/sh
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Web platform tests and mutants of #2970.
set -u
OUT="${JOB_RESULTS:?}"
mkdir -p "$OUT"
DIRS="css/css-counter-styles css/css-lists html/semantics/grouping-content _mozilla/css/list_numbers.html _mozilla/css/list_numbers_change.html _mozilla/css/counter_styles.html _mozilla/css/counter_styles_change.html _mozilla/css/file_input_type_set_back.html _mozilla/mozilla/interfaces.https.html"

say() { echo "== $* $(date +%T)"; }

build() {
    say "build $1"
    ./mach build -r >"$OUT/build-$1.log" 2>&1
    status=$?
    if [ $status -ne 0 ]; then
        grep -E -A12 '^(error|warning: unused)' "$OUT/build-$1.log" | head -150
        say "build $1 FAILED"
        exit 1
    fi
}

mutant() {
    name=$1
    file=$2
    expression=$3
    cp "$file" "$OUT/saved"
    sed -i "$expression" "$file"
    if cmp -s "$file" "$OUT/saved"; then
        say "mutant $name DID NOT APPLY"
        return
    fi
    build "$name"
    ./mach test-wpt -r _mozilla/css/counter_styles_change.html _mozilla/css/list_numbers_change.html >"$OUT/mutant-$name.log" 2>&1
    echo "mutant $name: exit $?"
    tail -20 "$OUT/mutant-$name.log"
    cp "$OUT/saved" "$file"
}

build new
say wpt
# shellcheck disable=SC2086
./mach test-wpt -r --log-raw "$OUT/after.raw" $DIRS >"$OUT/wpt-after.log" 2>&1
tail -60 "$OUT/wpt-after.log"
# The expectations that the run asks for.
./mach update-wpt "$OUT/after.raw" >"$OUT/update.log" 2>&1
git status --porcelain tests/wpt >"$OUT/meta-status.txt"
git diff --binary tests/wpt >"$OUT/meta.patch"
git ls-files --others --exclude-standard tests/wpt | tar -cf "$OUT/meta-new.tar" -T -
git checkout -q -- tests/wpt
git clean -qfd tests/wpt
mutant elements-left components/script/dom/node/node.rs 's/\(document\|self.owner_document()\)\.note_element_left_tree();/();/'
mutant rules-changed components/layout/layout_impl.rs 's/counter_styles_changed = !first_counter_use;/counter_styles_changed = false;/'
say done
