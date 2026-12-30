#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""How much of the script text of one recorded visit was already there in an earlier one.

Usage: same_scripts.py EARLIER LATER     (folders with one recording of record.py for each position)

A script is an answer with a script's content type, or the text of a <script> element in an HTML answer.
Prints only sizes and shares by position.
"""

import gzip
import hashlib
import json
import re
import sys
import zlib
from pathlib import Path

INLINE = re.compile(rb"<script\b([^>]*)>(.*?)</script", re.DOTALL | re.IGNORECASE)


def text(entry: dict, data: bytes) -> bytes | None:
    coding = next((v.lower() for k, v in entry["headers"] if k.lower() == "content-encoding"), "")
    if coding in ("", "identity"):
        return data
    if coding == "gzip":
        return gzip.decompress(data)
    if coding == "deflate":
        return zlib.decompress(data)
    return None  # br, zstd: compared as sent


def scripts(folder: Path) -> tuple[dict[str, int], dict[str, int], int]:
    """Sums and sizes of the loaded scripts and of those in the pages, and how many answers stayed packed."""
    loaded, inline, packed = {}, {}, 0
    for note in sorted(folder.glob("*.json")):
        entry = json.loads(note.read_text())
        kind = next((v.lower() for k, v in entry["headers"] if k.lower() == "content-type"), "")
        body = note.with_suffix(".body")
        if entry["status"] != 200 or not body.exists():
            continue
        raw = body.read_bytes()
        if "javascript" in kind or "ecmascript" in kind:
            data = text(entry, raw)
            if data is None:
                packed += 1
                data = raw
            loaded[hashlib.sha256(data).hexdigest()] = len(data)
        elif "html" in kind:
            data = text(entry, raw)
            if data is None:
                packed += 1
                continue
            for attributes, code in INLINE.findall(data):
                if b"src=" not in attributes.lower() and b"json" not in attributes.lower() and code.strip():
                    inline[hashlib.sha256(code).hexdigest()] = len(code)
    return loaded, inline, packed


def main() -> None:
    before, after = Path(sys.argv[1]), Path(sys.argv[2])
    print("position  loaded KB  same %  in the page KB  same %  packed answers")
    sums = [0, 0, 0, 0]
    shares = []
    for folder in sorted((p for p in after.iterdir() if p.name.isdigit()), key=lambda p: int(p.name)):
        old_loaded, old_inline, _ = scripts(before / folder.name)
        loaded, inline, packed = scripts(folder)
        a, b = sum(loaded.values()), sum(v for k, v in loaded.items() if k in old_loaded)
        c, d = sum(inline.values()), sum(v for k, v in inline.items() if k in old_inline)
        sums = [x + y for x, y in zip(sums, (a, b, c, d))]
        if a + c:
            shares.append((b + d) / (a + c))
        print(
            f"{folder.name:>8} {a / 1000:10.0f} {100 * b / (a or 1):6.1f} {c / 1000:15.0f} {100 * d / (c or 1):6.1f} {packed:6}"
        )
    a, b, c, d = sums
    print(f"     all {a / 1000:10.0f} {100 * b / (a or 1):6.1f} {c / 1000:15.0f} {100 * d / (c or 1):6.1f}")
    print(
        f"both kinds, all sites: {100 * (b + d) / (a + c):.1f} %, the middle site {100 * sorted(shares)[len(shares) // 2]:.1f} %"
    )


main()
