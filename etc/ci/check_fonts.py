# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The fonts inside a built program: each family has to be named on the program's licence page.

Crates bring fonts with them (`include_bytes!`), which `cargo about` knows nothing of: a font has a
licence of its own. This reads the font tables of every font that lies in the program, as it is
published, and fails on a family that the page does not name.

    python3 etc/ci/check_fonts.py PAGE PROGRAM [PROGRAM ...]
    python3 etc/ci/check_fonts.py --self-test

A page names a family with `<b class="font-family">NAME</b>` (etc/about.hbs), beside its notice and
licence: the bare word would also be found in other words ("Inter" in "Internet").

Only fonts that lie in the file as they are can be read: TrueType, OpenType and collections of
them. A WOFF or WOFF2 file is compressed, so one found in a program fails the check, and so does a
font without a family name.
"""

import argparse
import html
import mmap
import re
import struct
import sys
from pathlib import Path

# How an sfnt font begins: TrueType outlines, CFF outlines, Apple's TrueType. A collection (`ttcf`)
# holds fonts that begin so, which are found on their own.
SFNT = re.compile(rb"\x00\x01\x00\x00|OTTO|true")
WOFF = re.compile(rb"wOF[F2](?:\x00\x01\x00\x00|OTTO|true|ttcf)")
NAMED = '<b class="font-family">{}</b>'


def tables(data, start: int) -> dict:
    """The tables of the font that begins at `start`: tag -> (position, length). Empty if the bytes
    there are no font. A table's offset counts from the start of the font, and in a collection from the
    start of the collection, which is before it: both are tried by `families`."""
    if start + 12 > len(data):
        return {}
    count, search, selector, shift = struct.unpack_from(">HHHH", data, start + 4)
    if not 1 <= count <= 100:
        return {}
    power = 1 << (count.bit_length() - 1)
    # The three numbers after the count follow from it. Bytes of a program rarely agree by chance,
    # and some tools write them wrong, so the tags below have to be right as well.
    right = (search, selector, shift) == (power * 16, count.bit_length() - 1, count * 16 - power * 16)
    if start + 12 + 16 * count > len(data):
        return {}
    found = {}
    for index in range(count):
        tag, _, offset, length = struct.unpack_from(">4sIII", data, start + 12 + 16 * index)
        if not all(32 <= byte < 127 for byte in tag):
            return {}
        found[tag] = (offset, length)
    known = {b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name"} & found.keys()
    return found if len(known) >= (3 if right else 5) else {}


def family_of(data, position: int, length: int) -> str | None:
    """The family that the `name` table at `position` gives: the typographic one (16), else the
    family (1). None if the bytes there are not a `name` table that holds one."""
    if position < 0 or length < 6 or position + length > len(data):
        return None
    table = data[position : position + length]
    version, count, strings = struct.unpack_from(">HHH", table, 0)
    if version > 1 or 6 + 12 * count > length:
        return None
    names: dict = {}
    for index in range(count):
        platform, _, language, name, size, offset = struct.unpack_from(">HHHHHH", table, 6 + 12 * index)
        if name not in (1, 16):
            continue
        raw = table[strings + offset : strings + offset + size]
        text = raw.decode("utf-16-be" if platform in (0, 3) else "mac-roman", errors="replace").strip("\0 ")
        # English of Windows first, so that a font with names in many languages gives one answer.
        rank = 0 if (platform, language) == (3, 0x409) else 1
        if text and (name not in names or rank < names[name][0]):
            names[name] = (rank, text)
    for name in (16, 1):
        if name in names:
            return names[name][1]
    return None


def families(data) -> dict:
    """The fonts that lie in `data`: position -> family, or None for a font that names none."""
    found = {}
    collections = [match.start() for match in re.finditer(rb"ttcf\x00[\x01\x02]\x00\x00", data)]
    for match in SFNT.finditer(data):
        start = match.start()
        directory = tables(data, start)
        if not directory:
            continue
        bases = [start] + [base for base in collections if base < start]
        family = None
        if b"name" in directory:
            offset, length = directory[b"name"]
            for base in reversed(bases):
                family = family_of(data, base + offset, length)
                if family:
                    break
        found[start] = family
    return found


def problems_of(program: str, data, page: str) -> list:
    problems = [
        f"{program}: a WOFF font at byte {match.start()}, which cannot be read" for match in WOFF.finditer(data)
    ]
    fonts = families(data)
    for position, family in fonts.items():
        if family is None:
            problems.append(f"{program}: the font at byte {position} names no family")
        elif NAMED.format(family) not in page:
            problems.append(f"{program}: holds the font '{family}', which the licence page does not name")
    names = sorted({family for family in fonts.values() if family})
    print(f"{program}: {len(fonts)} fonts, families: {', '.join(names) or 'none'}")
    return problems


def check(page_path: str, programs: list) -> int:
    page = html.unescape(Path(page_path).read_text(encoding="utf-8"))
    problems = []
    for program in programs:
        with open(program, "rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as data:
            found = problems_of(Path(program).name, data, page)
            # The window is drawn with Inter, so a program of it without a font was not read.
            if Path(program).name.startswith("preck-shell") and not families(data):
                found.append(f"{Path(program).name}: no font was found, so the check proves nothing")
        problems += found
    for problem in problems:
        print(f"- {problem}", file=sys.stderr)
    if problems:
        print(
            f"font check: FAILED. Name each family in etc/about.hbs as {NAMED.format('NAME')}, with its "
            f"notice and licence, and write the pages again.",
            file=sys.stderr,
        )
        return 1
    print("font check: ok")
    return 0


def made_up_font(family: str | None) -> bytes:
    """A font of four tables with a `name` table that holds `family`, or no name for None."""
    text = (family or "").encode("utf-16-be")
    records = struct.pack(">HHHHHH", 3, 1, 0x409, 1 if family else 4, len(text), 0)
    name = struct.pack(">HHH", 0, 1, 18) + records + text
    tags = [b"cmap", b"head", b"maxp", b"name"]
    header = b"\x00\x01\x00\x00" + struct.pack(">HHHH", 4, 64, 2, 0)
    body = 12 + 16 * len(tags)
    directory = b"".join(struct.pack(">4sIII", tag, 0, body, len(name) if tag == b"name" else 0) for tag in tags)
    return header + directory + name


def self_test() -> int:
    program = b"code" * 10 + made_up_font("Cantarell") + b"\x00\x01\x00\x00 more code " * 5 + made_up_font("Inter")
    assert sorted(families(program).values()) == ["Cantarell", "Inter"], families(program)
    page = NAMED.format("Inter") + NAMED.format("Cantarell")
    assert problems_of("p", program, page) == []
    # Without the part about Cantarell, and with a page that only has the word.
    for lacking in (NAMED.format("Inter"), NAMED.format("Inter") + "Cantarell"):
        assert problems_of("p", program, lacking) == [
            "p: holds the font 'Cantarell', which the licence page does not name"
        ]
    assert "names no family" in problems_of("p", made_up_font(None), page)[0]
    assert "WOFF" in problems_of("p", b"xxwOF2\x00\x01\x00\x00", page)[0]
    # A collection: the offsets of its fonts count from the start of the collection.
    font = made_up_font("Inter")
    moved = bytearray(font)
    for index in range(4):
        offset = struct.unpack_from(">I", moved, 12 + 16 * index + 8)[0]
        struct.pack_into(">I", moved, 12 + 16 * index + 8, offset + 16)
    collection = b"ttcf\x00\x01\x00\x00" + struct.pack(">II", 1, 16) + bytes(moved)
    assert list(families(collection).values()) == ["Inter"], families(collection)
    print("check_fonts.py self-test: ok")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("page", nargs="?", help="the licence page, LICENCES.html")
    parser.add_argument("programs", nargs="*", help="the built programs that the page belongs to")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if not args.page or not args.programs:
        parser.error("needs the page and at least one program")
    return check(args.page, args.programs)


if __name__ == "__main__":
    sys.exit(main())
