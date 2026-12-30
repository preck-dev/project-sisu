#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# Issue #2188, step B. Part 1: the tests. Part 2: each rule taken out once.
set -u
out="$JOB_RESULTS"
./mach build > "$out/build.log" 2>&1 || { tail -80 "$out/build.log"; exit 1; }

new="_mozilla/mozilla/svg/foreign-object-queries.html
    _mozilla/mozilla/svg/foreign-object-switch.html
    _mozilla/mozilla/svg/percentages-without-viewbox.html"

if [ "$JOB_PART" = 1 ]; then
    ./mach test-wpt _mozilla/mozilla/svg svg/extensibility/foreignObject > "$out/wpt-first.log" 2>&1
    echo "first $?" >> "$out/summary.md"
    ./mach test-unit -p servo -- -E 'test(/inline_svg|accessibility/)' --no-fail-fast > "$out/unit.log" 2>&1
    echo "unit $?" >> "$out/summary.md"
    ./mach clippy -p layout -p script -p layout_api > "$out/clippy.log" 2>&1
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
        ./mach test-unit -p servo -- -E 'test(/inline_svg|accessibility/)' --no-fail-fast > "$out/$1.log" 2>&1
    else
        ./mach build > "$out/$1.log" 2>&1 && ./mach test-wpt $new >> "$out/$1.log" 2>&1
    fi
    echo "$1: exit $? (not 0 is wanted)" >> "$out/summary.md"
    git checkout -q -- "$2"
}

parts=components/script/dom/svg/html_parts.rs
mutant no-switch $parts '"switch" => switch_child(&parent).as_ref() == path.last(),' '' wpt
mutant no-choice $parts 'self.take_choice(cx, &child);' '' wpt
mutant no-extensions $parts 'value.is_empty() ||' 'false &&' wpt
mutant no-size components/layout/replaced.rs 'if *follows_size {' 'if false && *follows_size {' wpt
mutant no-focus components/script/dom/element/focus.rs \
    '&**element.local_name() != "foreignObject" ||' 'true ||' wpt
mutant no-inner-text components/layout/query.rs \
    'state.svg_content = SvgContent::No;
        } else if' 'return vec![];
        } else if' wpt
mutant no-left-out components/layout/query.rs \
    '!holds_laid_out_html(node)
            {' 'false
            {' wpt
mutant no-accessibility components/layout/accessibility/accessibility_node.rs \
    'is_in_picture && !holds_laid_out_html(*dom_node)' 'is_in_picture' unit
