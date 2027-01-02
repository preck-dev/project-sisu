#!/bin/bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Part 1: the change. Part 2: two mutants of it.
set -u
export PYTHONUNBUFFERED=1
R="$JOB_RESULTS"
mkdir -p "$R"
S=components/script/dom/svg
M=tests/wpt/mozilla/tests/mozilla/svg

python3 -m http.server 8765 --bind 127.0.0.1 --directory $M >"$R/server.log" 2>&1 &
SERVER=$!
trap 'kill $SERVER' EXIT

build() {
    ./mach build --release >"$R/build-$1.log" 2>&1 || {
        echo "$1: build failed"
        grep -E -A20 "^error" "$R/build-$1.log" | head -60
        return 1
    }
}

shot() { # name, page
    timeout 90 ./target/release/servoshell --headless --exit --window-size=800x900 \
        --output="$R/$1.png" "http://127.0.0.1:8765/$2" >"$R/$1.log" 2>&1
    echo "shot $1: exit $?"
}

pair() { # name
    shot "$1" text-shadow.html
    shot "$1-ref" text-shadow-ref.html
    .venv/bin/python - "$1" "$R/$1.png" "$R/$1-ref.png" <<'EOF' | tee -a "$R/summary.txt"
import sys
from PIL import Image, ImageChops
name, a, b = sys.argv[1:]
d = ImageChops.difference(Image.open(a).convert("RGB"), Image.open(b).convert("RGB"))
pixels = [max(p) for p in d.getdata()]
print(f"{name}: differing pixels {sum(1 for p in pixels if p)}, above 2: {sum(1 for p in pixels if p > 2)}, largest {max(pixels)}")
EOF
}

mutant() { # name, python edit of the file $1
    cp "$2" "$2.orig"
    .venv/bin/python -c "$3" "$2"
    if cmp -s "$2" "$2.orig"; then
        echo "$1: mutant did not apply" | tee -a "$R/summary.txt"
    elif build "$1"; then
        pair "$1"
    fi
    mv "$2.orig" "$2"
    touch "$2"
}

build change || exit 1
if [ "$JOB_PART" = 1 ]; then
    pair change
    timeout -s ABRT -k 30 900 ./mach test-wpt --release --log-raw "$R/change.raw" $M >"$R/change.log" 2>&1
    echo "wpt mozilla/svg: exit $?" | tee -a "$R/summary.txt"
    tail -60 "$R/change.log"
else
    mutant old-order $S/svgsvgelement.rs '
import sys
p = sys.argv[1]
t = open(p).read()
call = "                copy.style.apply_text_shadows(cx, &nodes);\n"
at = "                let is_first = ids.is_first"
assert t.count(call) == 1 and t.count(at) == 1
open(p, "w").write(t.replace(call, "").replace(at, call + at))
'
    mutant own-filter-lost $S/picture_style.rs '
import sys
p = sys.argv[1]
t = open(p).read()
old = "filter = format!(\"{filter} {own}\");"
assert t.count(old) == 1
open(p, "w").write(t.replace(old, "let _ = own;"))
'
fi
exit 0
