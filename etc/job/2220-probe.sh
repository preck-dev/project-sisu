#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
set -u
export PYTHONUNBUFFERED=1 PYTHONFAULTHANDLER=1
R="$JOB_RESULTS"
mkdir -p "$R"
S=components/script/dom/svg
M=tests/wpt/mozilla/tests/mozilla/svg
T=tests/wpt/tests
OWN=$M/text-shadow.html

build() {
    ./mach build --release >"$R/build-$1.log" 2>&1 || {
        echo "$1: build failed"
        grep -E -A20 "^(error|warning)" "$R/build-$1.log" | head -60
        return 1
    }
}

shot() { # name, page
    timeout 90 ./target/release/servoshell --headless --exit --window-size=800x600 \
        --output="$R/$1.png" "file://$PWD/$2" >"$R/$1.log" 2>&1
    echo "shot $1: exit $?"
}

pair() { # name, test page, reference page
    shot "$1" "$2"
    shot "$1-ref" "$3"
    .venv/bin/python - "$1" "$R/$1.png" "$R/$1-ref.png" <<'EOF' | tee -a "$R/summary.txt"
import sys
from PIL import Image, ImageChops
name, a, b = sys.argv[1:]
d = ImageChops.difference(Image.open(a).convert("RGB"), Image.open(b).convert("RGB"))
pixels = [max(p) for p in d.getdata()]
print(f"{name}: differing pixels {sum(1 for p in pixels if p)}, largest difference {max(pixels)}")
EOF
}

# The pages that need no server.
pages() { # side
    pair "$1-own" $OWN $M/text-shadow-ref.html
}

wpt() { # name, tests...
    local name=$1
    shift
    timeout -s ABRT -k 30 600 ./mach test-wpt --release --log-raw "$R/$name.raw" "$@" >"$R/$name.log" 2>&1
    local code=$?
    echo "wpt $name: exit $code" | tee -a "$R/summary.txt"
    tail -60 "$R/$name.log"
    return $code
}

build change || exit 1
if [ "$JOB_PART" = 1 ]; then
pages change

TESTS="$T/css/css-text-decor/text-shadow $T/svg/painting/reftests/text-shadow-01.html
$T/svg/painting/reftests/text-shadow-02.html $T/svg/painting/reftests/text-shadow-03.html
$T/css/css-text/word-break/word-break-break-all-005.html $T/svg/text $M"

# Does the runner work for one test that was on dev before? Then the whole list.
# shellcheck disable=SC2086
if wpt one $T/svg/painting/reftests/text-shadow-01.html; then :; fi
# shellcheck disable=SC2086
wpt change $TESTS
fi

mutant() { # name, file, old, new
    cp "$2" "$2.orig"
    .venv/bin/python - "$2" "$3" "$4" <<'EOF'
import sys
path, old, new = sys.argv[1:]
text = open(path).read()
assert text.count(old) == 1, (old, text.count(old))
open(path, "w").write(text.replace(old, new))
EOF
    if build "$1"; then pages "$1"; fi
    mv "$2.orig" "$2"
    touch "$2"
}

if [ "$JOB_PART" = 2 ]; then
mutant no-definitions $S/svgsvgelement.rs "definitions.extend(filters);" "drop(filters);"
mutant small-region $S/text_shadow.rs "(reach / SMALLEST_TEXT).clamp(0.1, LARGEST_MARGIN)" "(reach * 0.0).clamp(0.1, LARGEST_MARGIN)"
mutant list-order $S/text_shadow.rs "(0..shadows.len()).rev()" "0..shadows.len()"
mutant own-filter-lost $S/picture_style.rs 'filter = format!("{filter} {own}");' 'let _ = own;'
mutant copies-without $S/svgsvgelement.rs "filters.extend(copy.style.filters());" ""
mutant no-current-color $S/text_shadow.rs "resolve_to_absolute(current_color)" "resolve_to_absolute(&style::color::AbsoluteColor::BLACK)"
exit 0
fi

# Without the change.
git fetch --depth 1 origin d3062e2df9febd6a7d77bafd8a5509786980512f || exit 1
for f in mod.rs picture_style.rs svgsvgelement.rs; do git show FETCH_HEAD:$S/$f >$S/$f; done
mv $S/text_shadow.rs "$R/text_shadow.rs.kept"
if build without; then
    pages without
    # shellcheck disable=SC2086
    wpt without $TESTS
fi
echo done | tee -a "$R/summary.txt"
