#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Runs the script that nine sites share with the stand-in's `atob`, which gives its text back, and with a real one.

Usage: one_script.py preck-js-measure shim.js SCRIPT.js

The script hashes its own text, and asks `[10, 13, 32].includes(...)` once for each character. The last run counts those
calls and notes when the first and the last of them came.
"""

import os
import statistics
import subprocess
import sys
import tempfile

SITE = "globalThis.__site = 'https://example.org/';\n"
ATOB = """
(function () {
  const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  globalThis.atob = function (text) {
    let out = "", bits = 0, count = 0;
    for (const letter of String(text).replace(/[\\t\\n\\f\\r ]/g, "").replace(/={1,2}$/, "")) {
      const value = letters.indexOf(letter);
      if (value < 0) { throw new Error("InvalidCharacterError"); }
      bits = (bits << 6) | value;
      count += 6;
      if (count >= 8) {
        count -= 8;
        out += String.fromCharCode((bits >> count) & 255);
        bits &= (1 << count) - 1;
      }
    }
    return out;
  };
  if (atob("aGVsbG8=") !== "hello") { throw new Error("atob"); }
})();
"""
COUNT = """
(function () {
  const real = Array.prototype.includes, start = Date.now(), seen = { calls: 0, first: 0, last: 0 };
  Array.prototype.includes = function (x) {
    if (this.length === 3 && this[0] === 10) {
      if (seen.calls++ === 0) { seen.first = Date.now() - start; }
      if (seen.calls % 1000 === 0) { seen.last = Date.now() - start; }
    }
    return real.call(this, x);
  };
  globalThis.__seen = () => `${seen.calls} calls, from ${seen.first} to ${seen.last} of ${Date.now() - start} ms`;
})();
"""


def main() -> None:
    program, shim, script = sys.argv[1:4]
    with tempfile.TemporaryDirectory() as folder:

        def prelude(name: str, text: str) -> str:
            path = os.path.join(folder, name)
            with open(path, "w", encoding="utf-8") as handle:
                handle.write(text)
            return path

        site, atob, count = prelude("site.js", SITE), prelude("atob.js", ATOB), prelude("count.js", COUNT)

        def run(preludes: list[str], after: str) -> tuple[list[str], str]:
            command = [program, *(part for path in (site, shim, *preludes) for part in ("--prelude", path))]
            command += ["--after", after, script]
            lines = subprocess.run(command, capture_output=True, text=True, check=True).stdout.splitlines()
            return next(line for line in lines if line.startswith("RESULT")).split("\t"), lines[-1]

        for name, more in (("the stand-in's atob", []), ("a real atob", [atob])):
            rows = [run(more, "0")[0] for _ in range(5)]
            ends = {f"{row[2]} {row[5][:33]}".strip() for row in rows}
            print(f"{name}: {statistics.median(float(row[3]) for row in rows):.0f} ms, {', '.join(sorted(ends))}")
            print(f"  counted: {run([*more, count], '__seen()')[1].removeprefix('PRINT').strip()}")


if __name__ == "__main__":
    main()
