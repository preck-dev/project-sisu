# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Issue #2478: which tab is in front. Rounds without retries, then one fault at a time."""

import os
import re
import subprocess
import sys
from pathlib import Path

RESULTS = Path(os.environ["JOB_RESULTS"])
ROOM = "components/constellation/room_for_scripts.rs"
CONSTELLATION = "components/constellation/constellation.rs"
ANY_SHOWN = ".or_else(|| self.webviews.iter().find(|(_, webview)| !webview.hidden()).map(|(id, _)| *id))"
MUTANTS = {
    "none": None,
    "any shown tab when the one in front is hidden or closed": (
        CONSTELLATION,
        "        let front = self\n            .shown_front_tab()\n",
        f"        let front = self\n            .shown_front_tab()\n            {ANY_SHOWN}\n",
    ),
    "a hidden tab counts as shown": (
        CONSTELLATION,
        "self.room_for_scripts.front.get().filter(|id| {\n",
        "self.room_for_scripts.front.get().filter(|id| {\n            true ||\n",
    ),
    "a tab shown without the focus takes the room": (ROOM, "if has_focus || !front_is_shown {", "if has_focus || !front_is_shown || true {"),
    "a tab shown after the one in front was hidden gets nothing": (ROOM, "if has_focus || !front_is_shown {", "if has_focus || (!front_is_shown && false) {"),
    "the focus moves nothing": (CONSTELLATION, "            self.room_for_scripts.front.focus(webview_id);\n", ""),
    "a closed tab stays in front": (ROOM, "if self.0 == Some(webview_id) {", "if false && self.0 == Some(webview_id) {"),
}
UNIT = ["cargo", "test", "-p", "servo-constellation", "--lib", "--features", "servo-constellation/multiprocess", "--", "room_for_scripts"]
ENGINE = ["./mach", "test-unit", "-p", "servo", "--nextest-profile", "ci", "the_room", "--test", "multiprocess", "--retries=0"]
SHOWN = r"^(?:error.*|test .*|\s+(?:PASS|FAIL|TIMEOUT|ABORT) .*|\s+Summary .*|.*panicked at.*|the (?:other|only) tab.*)$"


def run(label: str, command: list[str]) -> tuple[int, str]:
    log = RESULTS / (re.sub(r"[^a-z0-9]+", "-", label) + ".log")
    with open(log, "w") as out:
        code = subprocess.run(command, stdout=out, stderr=subprocess.STDOUT).returncode
    text = re.sub(r"\x1b\[[0-9;]*m", "", log.read_text(errors="replace"))
    print(f"--- {label}: exit {code}", flush=True)
    print("\n".join(re.findall(SHOWN, text, re.M)[:120]), flush=True)
    return code, text


worst = 0
for name, mutant in MUTANTS.items():
    if mutant:
        path, old, new = mutant
        before = Path(path).read_text()
        if before.count(old) != 1:
            print(f"--- {name}: NOT CHANGED", flush=True)
            worst = 1
            continue
        Path(path).write_text(before.replace(old, new))
    engine, text = run(f"engine, {name}", [*ENGINE, f"--stress-count={1 if mutant else 10}"])
    unit, unit_text = run(f"unit, {name}", UNIT)
    if mutant:
        Path(path).write_text(before)
    elif engine or unit:
        print("\n".join((text if engine else unit_text).splitlines()[-60:]), flush=True)
        worst = 1
        if "PASS" not in text:
            break
sys.exit(worst)
