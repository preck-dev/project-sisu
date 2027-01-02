# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Job for issue #2756 (text filled with a background), after the first review.

Part 1: the unit tests of the change, the engine test in one and in several processes, and the
web platform tests of `background-clip` with and without `-M`. Part 2: mutants."""

import os
import pathlib
import subprocess

PART = int(os.environ["JOB_PART"])
RESULTS = pathlib.Path(os.environ["JOB_RESULTS"]).resolve()
ENGINE = ["./mach", "test-unit", "-p", "servo", "--", "-E", "test(/cut_to_the_text/)"]
BOUND = ["./mach", "test-unit", "-p", "servo-paint-api", "--", "-E", "test(/scene_work/)"]
GATE = ["./mach", "test-unit", "-p", "preck-broker", "--", "-E", "test(/check_18/)"]
LAYOUT = "components/layout/display_list/mod.rs"
BROKER = "preck/broker/src/display_list.rs"

MUTANTS = [
    ("the gate does not take the unset key", BROKER,
     "!(key == PropertyBindingKey::new(UNSET_BINDING_KEY) &&",
     "!(false && key == PropertyBindingKey::new(UNSET_BINDING_KEY) &&", [GATE, ENGINE]),
    ("the gate takes the unset key with any colour", BROKER,
     "color == ColorF::TRANSPARENT)", "(color == ColorF::TRANSPARENT || true))", [GATE]),
    ("a moved box is painted like any other", LAYOUT,
     "paint_text_mask_of_transformed_box(builder, state, &box_fragment);",
     "paint_text_mask_of_children(builder, state, &box_fragment);", [ENGINE]),
    ("the clips from outside are lost in a moved box", LAYOUT,
     "let clip_chain_id =\n        (state.clip_id != ClipId::INVALID)",
     "let clip_chain_id =\n        (false && state.clip_id != ClipId::INVALID)", [ENGINE]),
    ("the glyphs of masks are not counted", LAYOUT,
     ".take_mask_work(builder.glyph_buffer.len())", ".take_mask_work(0)", [ENGINE]),
]


def say(text):
    print(text, flush=True)
    with (RESULTS / "summary.md").open("a") as out:
        out.write(text + "\n")


def run(name, command):
    log = RESULTS / f"{name}.log"
    with log.open("w") as out:
        code = subprocess.run(command, stdout=out, stderr=subprocess.STDOUT).returncode
    lines = log.read_text(errors="replace").splitlines()
    words = ("FAIL", "Summary", "error[", "error:", "panicked", " at 1", " at 2", " at 3", "the ")
    wanted = [line for line in lines if any(word in line for word in words)
              ] if code else [line for line in lines if "Summary" in line]
    say(f"## {name}: exit {code}\n```\n" + "\n".join(wanted[-30:]) + "\n```")
    return code


failed = False
if PART == 1:
    failed |= run("bound-test", BOUND) != 0
    failed |= run("gate-tests", GATE) != 0
    failed |= run("engine-test", ENGINE) != 0
    run("build", ["./mach", "build", "--release", "--features", "spidermonkey"])
    for name, extra in (("wpt", []), ("wpt-split", ["--multiprocess"])):
        run(name, ["./mach", "test-wpt", "--release", "--always-succeed", *extra,
                   "--log-raw", str(RESULTS / f"{name}-raw.log"),
                   "css/css-backgrounds/background-clip"])
        lines = (RESULTS / f"{name}.log").read_text(errors="replace").splitlines()
        say("```\n" + "\n".join(lines[-40:]) + "\n```")
else:
    for number, (what, file, old, new, commands) in enumerate(MUTANTS, 1):
        path = pathlib.Path(file)
        source = path.read_text()
        if source.count(old) != 1:
            say(f"**Mutant {number}, {what}: the text to change was not found**")
            failed = True
            continue
        path.write_text(source.replace(old, new))
        codes = [run(f"mutant-{number}-{index}", command)
                 for index, command in enumerate(commands)]
        path.write_text(source)
        verdict = "caught" if all(codes) else f"NOT caught by all ({codes})"
        say(f"**Mutant {number}, {what}: {verdict}**")
raise SystemExit(1 if failed else 0)
