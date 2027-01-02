#!/usr/bin/env python3
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Job for preck-dev/project-sisu#2985, not for merging.

Part 1: the tests of the scroll bar, then each with one rule taken out. Part 2: the web
platform tests in css/css-scrollbars with the change. Part 3: the same on `dev`.
"""

import os
import pathlib
import shutil
import subprocess

PART = int(os.environ["JOB_PART"])
RESULTS = pathlib.Path(os.environ["JOB_RESULTS"])
BASE = "15af28973b76f2659d5724f7fa33e39368df4f6c"


def run(command, check=True):
    print("+", command, flush=True)
    return subprocess.run(command, shell=True, check=check).returncode


def note(text):
    print(text, flush=True)
    with open(RESULTS / "summary.md", "a") as summary:
        summary.write(text + "\n")


def tests(name):
    paint = run(f"./mach test-unit -p servo-paint scroll_bar > {RESULTS}/{name}-paint.log 2>&1", check=False)
    engine = run(f"./mach test-unit -p servo scroll_bar > {RESULTS}/{name}-engine.log 2>&1", check=False)
    run(f"grep -E 'Summary|FAIL|^error' -A3 {RESULTS}/{name}-paint.log {RESULTS}/{name}-engine.log | head -60", check=False)
    return paint, engine


# A name, the file, what stands there, what the mutant has.
MUTANTS = [
    ("no-new-list", "components/layout/layout_impl.rs",
     "            self.need_new_stacking_context_tree.set(true);\n            self.need_new_display_list.set(true);\n        }\n\n        *layout_context.style_changes",
     "        }\n\n        *layout_context.style_changes"),
    ("sheets-not-looked-at", "components/layout/scroll_bar_style.rs",
     "stylist.iter_origins().any(|(data, _)| names(data))",
     "{ let _ = (stylist, names); false }"),
    ("root-not-told", "components/layout/display_list/stacking_context.rs",
     "stacking_context_tree.set_scrollbar_widths(root_scroll_node_id, widths);",
     "let _ = widths;"),
    ("colour-does-not-win", "components/layout/scroll_bar_style.rs",
     "if !matches!(*style.get_inherited_ui().scrollbar_color, ScrollbarColor::Auto) =>",
     "if false && !matches!(*style.get_inherited_ui().scrollbar_color, ScrollbarColor::Auto) =>"),
    ("width-and-height-swapped", "components/layout/scroll_bar_style.rs",
     "vertical: none || is_zero(&position.width),\n        horizontal: none || is_zero(&position.height),",
     "vertical: none || is_zero(&position.height),\n        horizontal: none || is_zero(&position.width),"),
    ("none-still-drawn", "components/paint/scroll_bar.rs",
     "position(tree, node, zoomed, axis).filter(|it| it.width != ScrollbarWidth::None)",
     "position(tree, node, zoomed, axis)"),
    ("thin-as-wide", "components/paint/scroll_bar.rs",
     "thumb_wide_thin: size(6.),", "thumb_wide_thin: size(8.),"),
    ("property-off", "components/config/prefs.rs",
     '"layout.css.scrollbar-styling.enabled", true', '"layout.css.scrollbar-styling.enabled", false'),
]


def wpt(name):
    run("./mach build -r")
    log = RESULTS / f"{name}.log"
    run(f"./mach test-wpt -r css/css-scrollbars --log-raw {log} > {RESULTS}/{name}.txt 2>&1", check=False)
    run(f"tail -80 {RESULTS}/{name}.txt", check=False)
    run(f"./mach update-wpt {log}", check=False)
    meta = pathlib.Path("tests/wpt/meta/css/css-scrollbars")
    if meta.exists():
        shutil.copytree(meta, RESULTS / f"meta-{name}")
    run(f"grep -A25 -E '^Ran [0-9]+' {RESULTS}/{name}.txt | head -40 >> {RESULTS}/summary.md", check=False)


if PART == 1:
    paint, engine = tests("as-it-is")
    note(f"as it is: paint {paint}, engine {engine}")
    for name, path, old, new in MUTANTS:
        file = pathlib.Path(path)
        text = file.read_text()
        if text.count(old) != 1:
            note(f"{name}: NOT APPLIED")
            continue
        file.write_text(text.replace(old, new))
        paint, engine = tests(name)
        note(f"{name}: paint {paint}, engine {engine}")
        file.write_text(text)
elif PART == 2:
    wpt("after")
else:
    run(f"git fetch --depth 1 origin {BASE}")
    run(f"git checkout -q -f {BASE}")
    include = pathlib.Path("tests/wpt/include.ini")
    include.write_text(include.read_text().replace("[css-scrollbars]\n    skip: true", "[css-scrollbars]\n    skip: false"))
    wpt("before")
