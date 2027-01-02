# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Takes each rule of the content processes' sound out once and sees that a test fails."""

import os
import pathlib
import subprocess

ROOT = pathlib.Path("components/media/backends/rust")
MUTANTS = [
    ("content: a sample that is not a number", "content.rs", "silent || !value.is_finite()", "silent"),
    ("content: no limit of -1 and 1", "content.rs", "value.clamp(-1., 1.)", "value"),
    ("content: mute ignored", "content.rs", "silent || !value.is_finite()", "!value.is_finite()"),
    ("content: half a frame dropped", "content.rs", "kept = have - whole;", "kept = 0;"),
    ("content: not taken out of the mix at the end", "content.rs", "            remove();\n", "            drop(remove);\n"),
    ("content: the thread goes on after the end", "content.rs", "if ended.load(Ordering::Relaxed) {", "if false {"),
    ("content: the pipe is filled", "content.rs", "if waiting <= PERIOD_BYTES as u64 {", "if waiting <= u64::MAX {"),
    ("device: opening counts as silence", "device.rs", "        buffer.lock().took = Instant::now();\n", ""),
    ("output: a late device stays open", "output.rs", "matches!(answer.try_recv(), Err(mpsc::TryRecvError::Empty))", "true"),
]

out = pathlib.Path(os.environ["OUT"])
for name, file, old, new in MUTANTS:
    path = ROOT / file
    text = path.read_text()
    if text.count(old) != 1:
        line = f"NOT APPLIED ({text.count(old)} places): {name}"
    else:
        path.write_text(text.replace(old, new))
        result = subprocess.run(
            ["timeout", "600", "cargo", "test", "--locked", "-p", "servo-media-rust"],
            capture_output=True,
            text=True,
        )
        path.write_text(text)
        log = result.stdout + result.stderr
        failed = [part.split()[1] for part in log.splitlines() if part.startswith("test ") and part.endswith("FAILED")]
        if result.returncode == 0:
            line = f"SURVIVED: {name}"
        elif "could not compile" in log:
            line = f"DOES NOT COMPILE: {name}"
        else:
            line = f"killed (exit {result.returncode}): {name}: {' '.join(failed[:3])}"
    print(line, flush=True)
    with (out / "summary.md").open("a") as report:
        report.write(line + "\n")
