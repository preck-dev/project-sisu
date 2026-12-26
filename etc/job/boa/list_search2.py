# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Mutants of the topic text-search of the Boa fork, second form (issue #561)."""

TESTS = [["-p", "boa_string", "--lib"]]
TEXT = "core/string/src/str.rs"

MUTANTS = [
    ("no comparison of the whole", TEXT, "if same == search.len() {", "if same >= 1 {"),
    ("the place in the block is lost", TEXT, "let place = block * BLOCK + i;", "let place = block * BLOCK + i / 2;"),
    ("from is not added", TEXT, "        found.map(|i| i + from_index)\n", "        found\n"),
    ("the place of the change is not added", TEXT, "search).map(|i| i + place)", "search)"),
    ("the prepared search starts one place too late", TEXT, "memchr::memmem::find(&text[place..], search).map(|i| i + place)",
     "memchr::memmem::find(&text[place + 1..], search).map(|i| i + place + 1)"),
    ("the prepared search finds nothing", TEXT, "memchr::memmem::find(&text[place..], search).map(|i| i + place)", "None"),
    ("the last place is left out", TEXT, "let starts = &text[..ends.len()];",
     "let ends = &ends[..ends.len() - usize::from(ends.len() > 1)];\n    let starts = &text[..ends.len()];"),
    ("the change never comes (only slower, should survive)", TEXT, "if compared > most {", "if compared > most && most == 1 {"),
]  # fmt: skip
