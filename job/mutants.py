# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Takes each rule of the output out once and sees that a test fails."""

import os
import pathlib
import subprocess

ROOT = pathlib.Path("components/media/backends/rust")
MUTANTS = [
    ("output: no pace without a device", "output.rs", "thread::sleep(due.saturating_duration_since(Instant::now()));", ""),
    ("output: the device is closed on the mixer's thread", "output.rs", ".spawn(move || drop(device));", ".spawn(|| ()).map(|_| drop(device));"),
    ("device: the mixer waits as long as the device is silent", "device.rs", "if silent >= late {", "if silent >= stalled {"),
    ("device: given up after half a second", "device.rs", "const STALLED: Duration = Duration::from_secs(5);", "const STALLED: Duration = Duration::from_millis(500);"),
    ("device: a stalled device stays", "device.rs", "return Err(\"the device takes nothing\".to_owned());", "return Ok(false);"),
    ("device: its period is not waited for", "device.rs", "let late = late + period;", "let late = late + period * 0;"),
    ("device: asking is not noted", "device.rs", "waiting.took = Instant::now();\n", "\n"),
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
