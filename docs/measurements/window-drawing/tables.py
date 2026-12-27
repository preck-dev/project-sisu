# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The table of compare.ps1: the pictures and trees of the processor against those of wgpu.

    uv run --no-project --with pillow python tables.py FOLDER

Writes FOLDER/summary.md, and for each pair that differs a picture that marks where
(blue: by 1 to 8 of 255, magenta: by 9 to 32, red: by more).
"""

import difflib
import pathlib
import sys

from PIL import Image, ImageChops


def differences(a: Image.Image, b: Image.Image) -> Image.Image:
    """The largest difference of the three colours, pixel by pixel."""
    red, green, blue = ImageChops.difference(a, b).split()
    return ImageChops.lighter(ImageChops.lighter(red, green), blue)


def count(largest: Image.Image, above: int) -> int:
    return sum(largest.histogram()[above + 1 :])


def main() -> None:
    folder = pathlib.Path(sys.argv[1])
    lines = [
        "| picture | tree | pixels that differ | by > 8 | by > 32 | largest | where "
        "| changes by itself: processor / wgpu |",
        "|---|---|---|---|---|---|---|---|",
    ]
    for first in sorted(folder.glob("*-processor.png")):
        name = first.name.removesuffix("-processor.png")
        second = folder / f"{name}-wgpu.png"
        trees = [folder / f"{name}-{drawer}.tree.txt" for drawer in ("processor", "wgpu")]
        if not second.exists() or not all(tree.exists() for tree in trees):
            lines.append(f"| {name} | not read | | | | | | |")
            continue
        old, new = (tree.read_text(encoding="utf-8-sig").splitlines() for tree in trees)
        changed = [line for line in difflib.unified_diff(old, new, lineterm="", n=0)][2:]
        for line in changed:
            print(f"{name} tree: {line}")
        tree = f"{len(changed)} lines of diff" if changed else f"same, {len(old)} lines"
        a, b = (Image.open(path).convert("RGB") for path in (first, second))
        still = []
        for drawer, picture in (("processor", a), ("wgpu", b)):
            again = Image.open(folder / f"{name}-{drawer}-again.png").convert("RGB")
            still.append("size" if again.size != picture.size else str(count(differences(picture, again), 0)))
        if a.size != b.size:
            lines.append(f"| {name} | {tree} | sizes {a.size} and {b.size} | | | | | {' / '.join(still)} |")
            continue
        largest = differences(a, b)
        box = largest.getbbox()
        if box:
            marked = Image.eval(a.convert("L"), lambda v: 192 + v // 4).convert("RGB")
            for low, colour in ((0, (0, 0, 255)), (8, (255, 0, 255)), (32, (255, 0, 0))):
                marked.paste(colour, mask=largest.point(lambda v, low=low: 255 if v > low else 0))
            marked.save(folder / f"{name}-marked.png")
        lines.append(
            f"| {name} ({a.width}x{a.height}) | {tree} | {count(largest, 0)} | {count(largest, 8)} "
            f"| {count(largest, 32)} | {largest.getextrema()[1]} | {box or 'none'} | {' / '.join(still)} |"
        )
    failed = folder / "failed.txt"
    if failed.exists():
        lines += ["", "Failed:", *[f"- {line}" for line in failed.read_text(encoding="utf-8-sig").splitlines()]]
    text = "\n".join(lines) + "\n"
    (folder / "summary.md").write_text(text, encoding="utf-8")
    print(text)


if __name__ == "__main__":
    main()
