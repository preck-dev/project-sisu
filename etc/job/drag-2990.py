# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Issue #2990: release builds of preck-shell with log lines for each display list. Part 1
"after": as checked out. Part 2 "before": with no limit on the list that is being built."""

import os
import shutil
import subprocess

LAYOUT = "components/layout/layout_impl.rs"
NOW = "std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros())"
BUILD = [
    "cmd", "/c", "mach.bat", "build", "--release", "--media-stack", "dummy", "--locked",
    "-p", "preck-shell", "--no-default-features", "--features", "window,spidermonkey",
]
PROGRAM = "target/release/preck-shell.exe"

name = "after" if os.environ["JOB_PART"] == "1" else "before"

with open(LAYOUT, encoding="utf-8", newline="") as file:
    text = file.read()
if name == "before":
    limit = "self.last_list.most_bytes_of_next(gliding),"
    assert text.count(limit) == 1
    text = text.replace(limit, "None,")
marker = "let (payload, descriptor) = built_display_list.into_data();"
assert text.count(marker) == 1
line = (
    f'        eprintln!("T2856 0 {{}} list bytes={{}} cut={{}}", {NOW}, payload.items_data.len(), '
    "!self.last_list.areas().is_empty());"
)
text = text.replace(marker, marker + "\n" + line)
with open(LAYOUT, "w", encoding="utf-8", newline="") as file:
    file.write(text)

# mach ends with "No Servo binary found" after a good build of preck-shell.
print(" ".join(BUILD), flush=True)
subprocess.run(BUILD, check=False)
assert os.path.exists(PROGRAM), "the build failed"
target = os.path.join(os.environ["JOB_RESULTS"], name)
os.makedirs(target, exist_ok=True)
shutil.copy(PROGRAM, os.path.join(target, "preck-shell.exe"))
