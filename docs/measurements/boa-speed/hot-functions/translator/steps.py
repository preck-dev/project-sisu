#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Says what the translator makes of the three forms of steps.js, and whether Boa, the translator and Node agree.

Usage: steps.py PROGRAM KERNELS_DIR, after kernels.py KERNELS_DIR
"""

import subprocess
import sys
from pathlib import Path

WORDS = ("gives up", '": ', "runs", "quick")


def output(*command: str) -> tuple[str, str]:
    done = subprocess.run(command, capture_output=True, text=True, check=True)
    return done.stdout, done.stderr


for form in range(3):
    script = str(Path(sys.argv[2]) / f"steps-{form}.js")
    plain, _ = output(sys.argv[1], script)
    translated, said = output(sys.argv[1], script, "pulley", "all", "print")
    node, _ = output("node", script)
    print(f"== form {form}", plain.strip(), "the same" if plain == translated == node else "DIFFERENT")
    for line in said.splitlines():
        if line.startswith("TRANSLATE") or any(word in line for word in WORDS):
            print("  ", line[:230])
