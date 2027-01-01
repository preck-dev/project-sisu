#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The sites of a recording whose scripts turn the bits of a number: `x >>> n | x << m` or the other way round.

Usage: turned_bits.py REC.tar.zst OUT.tsv

OUT.tsv has positions and counts of places, no text. `written`: n and m are written numbers that add up to a multiple of
32, and x is the same name on both sides. `assigned`: the same, but the first x is something in parentheses, such as an
assignment; what stands in them is not looked at. `held`: n or m is a variable or `32 - n`.
"""

import collections
import re
import subprocess
import sys
import tarfile

NUMBER, NAME = rb"(0x[\da-fA-F]{1,4}|\d{1,2})", rb"([A-Za-z_$][\w$]{0,40})"
# Only the 90 bytes before and after a `>>>` are looked at: an open search takes hours on long encoded texts.
NEAR = 90
LEFT_AFTER = re.compile(rb"\s*" + NUMBER + rb"\s*\)?\s*\|\s*\(?\s*" + NAME + rb"\s*<<\s*" + NUMBER + rb"(?![\w.])")
NUMBER_AFTER = re.compile(rb"\s*" + NUMBER + rb"(?![\w.])")
LEFT_BEFORE = re.compile(rb"(?<![\w$])" + NAME + rb"\s*<<\s*" + NUMBER + rb"\s*\)?\s*\|\s*\(?\s*" + NAME + rb"\s*$")
NAME_BEFORE = re.compile(rb"(?<![\w$.])" + NAME + rb"\s*$")
HELD_AFTER = re.compile(
    rb"\s*(?:" + NAME + rb"|\(?\s*32\s*-\s*" + NAME + rb"\s*\)?)\s*\)?\s*\|\s*\(?\s*" + NAME + rb"\s*<<"
)
HELD_BEFORE = re.compile(rb"<<\s*" + NAME + rb"\s*\)?\s*\|\s*\(?\s*" + NAME + rb"\s*$")


def kind(text: bytes, at: int) -> str:
    before, after = text[max(0, at - NEAR) : at], text[at + 3 : at + 3 + NEAR]
    if m := LEFT_AFTER.match(after):
        if (int(m[1], 0) + int(m[3], 0)) % 32:
            return ""
        name = NAME_BEFORE.search(before)
        if name:
            return "written" if name[1] == m[2] else ""
        return "assigned" if before.rstrip().endswith(b")") else ""
    if (m := LEFT_BEFORE.search(before)) and (n := NUMBER_AFTER.match(after)):
        return "written" if m[1] == m[3] and (int(m[2], 0) + int(n[1], 0)) % 32 == 0 else ""
    return "held" if HELD_AFTER.match(after) or HELD_BEFORE.search(before) else ""


found: dict[int, collections.Counter] = {}
run = subprocess.Popen(["zstd", "-dc", sys.argv[1]], stdout=subprocess.PIPE)
with tarfile.open(fileobj=run.stdout, mode="r|") as tar:
    for item in tar:
        place = re.search(r"/(\d{3})/\d+\.js$", item.name)
        file = tar.extractfile(item) if place else None
        if not place or not file:
            continue
        text, of = file.read(), found.setdefault(int(place[1]), collections.Counter())
        at = text.find(b">>>")
        while at >= 0:
            of[kind(text, at)] += 1
            at = text.find(b">>>", at + 3)
with open(sys.argv[2], "w", encoding="utf-8") as out:
    print("position", "written", "assigned", "held", sep="\t", file=out)
    for position, of in sorted(found.items()):
        print(position, of["written"], of["assigned"], of["held"], sep="\t", file=out)
either = sum(of["written"] + of["assigned"] > 0 for of in found.values())
held = sum(of["held"] > 0 and not of["written"] + of["assigned"] for of in found.values())
print(f"{len(found)} sites: {either} with written numbers, {held} only with a variable")
