# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Writes the pages that read-screen.ps1 reads, into the folder given.

moving, fading: 40 boxes on a page of 4,000 rows. left: the same, moved by `left`.
tiny: one moving box and nothing else. static: the rows only, to be scrolled (-Scroll). onebox: one
box that changes its colour in every frame, nothing else moves.
"""

import pathlib
import sys

PAGE = """<!doctype html>
<meta charset="utf-8">
<title>screen reading</title>
<style>
  @keyframes move { from { transform: translateX(0px) } to { transform: translateX(600px) } }
  @keyframes left { from { left: 0px } to { left: 600px } }
  @keyframes fade { from { opacity: 0.9 } to { opacity: 0.1 } }
  body { margin: 0; font: 14px sans-serif }
  .row { height: 24px; border-bottom: 1px solid #ccc }
  .box { width: 40px; height: 16px; position: relative; background: COLOUR }
  .box { animation: KIND 2s linear infinite alternate }
</style>
<body>
<script>
  for (let i = 0; i < ROWS; i++) {
    const row = document.createElement("div");
    row.className = "row";
    if (BOXES) {
      row.appendChild(document.createElement("div")).className = "box";
    } else {
      row.textContent = "Row " + i + " of a page with a few boxes";
    }
    document.body.appendChild(row);
  }
  SCRIPT
</script>
"""

MANY = "i % 4 === 0 && i < 160"
CHANGE = """let n = 0;
  const box = document.querySelector(".box");
  (function step() {
    box.style.background = ++n % 2 ? "blue" : "green";
    requestAnimationFrame(step);
  })();"""

# name: the animation, the colour of the boxes, the rows, which rows have a box, the script.
PAGES = {
    "moving": ("move", "blue", 4000, MANY, ""),
    "fading": ("fade", "black", 4000, MANY, ""),
    "left": ("left", "blue", 4000, MANY, ""),
    "tiny": ("move", "blue", 1, MANY, ""),
    "static": ("none", "blue", 4000, "false", ""),
    "onebox": ("none", "blue", 4000, "i === 0", CHANGE),
}


def page(kind: str, colour: str, rows: int, boxes: str, script: str) -> str:
    text = PAGE.replace("KIND", kind).replace("COLOUR", colour).replace("ROWS", str(rows))
    return text.replace("BOXES", boxes).replace("SCRIPT", script)


if __name__ == "__main__":
    folder = pathlib.Path(sys.argv[1])
    folder.mkdir(parents=True, exist_ok=True)
    for name, values in PAGES.items():
        (folder / f"{name}.html").write_text(page(*values))
