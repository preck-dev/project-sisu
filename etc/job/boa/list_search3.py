# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Mutants of the topic text-search of the Boa fork, third form (issue #561)."""

TESTS = [["-p", "boa_string", "--lib"]]
TEXT = "core/string/src/str.rs"

MUTANTS = [
    ("no comparison of the whole", TEXT, "&& same(&text[place..place + search.len()], search)", "&& (search.len() > 1 || same(&text[place..place + search.len()], search))"),
    ("the place in the block is lost", TEXT, "let place = block * BLOCK + i;", "let place = block * BLOCK + i / 2;"),
    ("from is not added", TEXT, "        found.map(|i| i + from_index)\n", "        found\n"),
    ("the last place is left out", TEXT, "let starts = &text[..ends.len()];",
     "let ends = &ends[..ends.len() - usize::from(ends.len() > 1)];\n    let starts = &text[..ends.len()];"),
    ("of two widths only the first block is compared", TEXT, "        .zip(search.chunks(BLOCK))\n", "        .zip(search.chunks(BLOCK))\n        .take(1)\n"),
    ("of two widths the last block is left out", TEXT, "        .zip(search.chunks(BLOCK))\n", "        .zip(search.chunks(BLOCK).filter(|b| b.len() == BLOCK || search.len() < BLOCK))\n"),
    ("of two widths a difference is lost", TEXT, "differs | (a.into() ^ b.into())", "differs & (a.into() ^ b.into())"),
    ("of two widths only the low byte counts", TEXT, "differs == 0\n", "differs & 0xff == 0\n"),
]  # fmt: skip
