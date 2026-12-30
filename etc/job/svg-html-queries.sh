#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Issue #2188, step B. Part 1: the tests. Part 2: rules taken out, and the failures without the change.
set -u
out="$JOB_RESULTS"
base=f0709dba4a27767fb02b94f17c6811a5746143b9
./mach build > "$out/build.log" 2>&1 || { tail -80 "$out/build.log"; exit 1; }

new="_mozilla/mozilla/svg/foreign-object-queries.html
    _mozilla/mozilla/svg/percentages-without-viewbox.html
    svg/extensibility/foreignObject/getboundingclientrect.html"
unit() {
    ./mach test-unit -p servo -- -E 'test(/inline_svg|accessibility/)' > "$out/$1.log" 2>&1
}

if [ "$JOB_PART" = 1 ]; then
    ./mach test-wpt _mozilla/mozilla/svg svg/extensibility/foreignObject > "$out/wpt-first.log" 2>&1
    echo "first $?" >> "$out/summary.md"
    unit unit
    echo "unit $?" >> "$out/summary.md"
    ./mach clippy -p servo-layout -p servo-script -p servo-layout-api > "$out/clippy.log" 2>&1
    echo "clippy $?" >> "$out/summary.md"
    ./mach test-wpt svg css/cssom-view html/dom/elements/the-innertext-and-outertext-properties \
        > "$out/wpt-wide.log" 2>&1
    echo "wide $?" >> "$out/summary.md"
    exit 0
fi

# mutant <name> <file> <text> <replacement> <wpt|unit>
mutant() {
    python3 - "$2" "$3" "$4" <<'END' || { echo "$1: text not found" >> "$out/summary.md"; return; }
import pathlib, sys
path, old, new = sys.argv[1:]
text = pathlib.Path(path).read_text()
assert text.count(old) == 1
pathlib.Path(path).write_text(text.replace(old, new))
END
    if [ "$5" = unit ]; then
        unit "$1"
    else
        ./mach build > "$out/$1.log" 2>&1 && ./mach test-wpt $new >> "$out/$1.log" 2>&1
    fi
    echo "$1: exit $? (not 0 is wanted)" >> "$out/summary.md"
    git checkout -q -- "$2"
}

mutant no-second-reflow components/script/dom/window/window.rs \
    'if self.new_svg_html.take() {' 'if false {' wpt
mutant no-size components/layout/replaced.rs 'if *follows_size {' 'if false && *follows_size {' wpt
mutant no-accessibility components/layout/accessibility/accessibility_node.rs \
    'is_in_picture && !holds_laid_out_html(*dom_node)' 'is_in_picture' unit

# The same /svg tests without the change.
git fetch -q --depth 1 origin "$base" && git checkout -q "$base" -- components &&
    ./mach build > "$out/build-base.log" 2>&1 || exit 1
./mach test-wpt \
    svg/coordinate-systems/viewBox-scaling-text-001.html \
    svg/painting/reftests/non-scaling-stroke-text-css-transform.html \
    svg/painting/reftests/paint-context-006.svg \
    svg/render/reftests/blending-svg-foreign-object.html \
    svg/struct/reftests/sync-svg-attributes.svg \
    svg/styling/presentation-attributes-irrelevant.html \
    svg/styling/presentation-attributes-relevant.html \
    svg/styling/presentation-attributes-unknown.html \
    svg/styling/use-element-transitions.tentative.html \
    svg/text/reftests \
    > "$out/wpt-base.log" 2>&1
echo "base $?" >> "$out/summary.md"
