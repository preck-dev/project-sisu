#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Where the time of one loop of shapes.js goes on Boa (issue #2110).

Usage: kernelprof.py FOLDER_OF_SAMPLER PROGRAM SYMBOLS LOOP N

FOLDER_OF_SAMPLER has sampler.py and report.py, SYMBOLS is that of report.py. Runs LOOP alone, five rounds of N, and
prints the functions by their own time ("own") and with everything that they call ("all"), as shares of the samples
in which a script ran.
"""

import collections
import re
import subprocess
import sys
import tempfile
from pathlib import Path

folder, program, symbol_file, name, n = sys.argv[1:]
sys.path.insert(0, folder)
import report  # noqa: E402
import sampler  # noqa: E402

text = (Path(__file__).resolve().parent / "shapes.js").read_text(encoding="utf-8")
text, found = re.subn(r"const kernels = \[.*?\]\];", f'const kernels = [["{name}", {name}, {n}]];', text, flags=re.S)
assert found == 1
with tempfile.TemporaryDirectory() as place:
    (Path(place) / "one.js").write_text(text, encoding="utf-8")
    # The loop starts late, so that the sampler is there before it.
    (Path(place) / "one.html").write_text(
        '<body><script>setTimeout(() => { const s = document.createElement("script"); s.src = "one.js";'
        " document.body.append(s); }, 2500)</script>",
        encoding="utf-8",
    )
    process = subprocess.Popen(
        [program, "--headless", f"file://{place}/one.html"],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    samples = sampler.Sampler(process.pid, ("Script",))
    samples.start()
    for line in process.stdout:
        if "SHAPE" in line:
            break
    samples.stop()
    process.kill()
    process.wait()

symbols = report.Symbols(symbol_file)
own, whole, total = collections.Counter(), collections.Counter(), 0
for _stamp, _tid, _name, _kernel, frames in samples.samples:
    names = [symbols.name(a - (1 if i else 0)) if "servoshell" in m else "lib" for i, (m, a) in enumerate(frames)]
    if not any("Context>::run" in x for x in names):
        continue
    total += 1
    own[names[0]] += 1
    whole.update(set(names))
print(f"{name} {n}, {total} samples")
for x, c in own.most_common(12):
    print(f"own {100 * c / total:5.1f}%  {x[:120]}")
for x, c in whole.most_common(40):
    if re.search(r"opcode|Collector|malloc|builtins", x):
        print(f"all {100 * c / total:5.1f}%  {x[:120]}")
