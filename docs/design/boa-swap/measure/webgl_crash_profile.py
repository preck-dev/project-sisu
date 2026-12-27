#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Sums the samples of `perf script -F comm,ip,sym,dso` by thread and by part of the browser (webgl_crash.sh).

Only the time in a function itself is counted, not in what it calls.
"""

import collections
import re
import sys

LINE = re.compile(r"^\s*(.+?)\s+([0-9a-f]+)\s+(.*)\s+\((.*)\)\s*$")

# The first part that matches names a sample. `where` is the symbol and the file it is in.
PARTS = [
    ("kernel", r"\[kernel"),
    ("GL driver", r"libgallium|_dri\.so|libGL|libEGL|libLLVM|llvmpipe|libglapi"),
    ("copying memory", r"memcpy|memmove|memset"),
    ("allocator", r"\b(_?rjem_|je_|_int_malloc|_int_free|malloc|cfree)"),
    ("generated glue", r"script_bindings"),
    ("garbage collector", r"boa_gc|js::gc::"),
    ("typed arrays", r"typed_array|array_buffer|TypedArray|ArrayBuffer"),
    ("elements of arrays", r"element|property_key|get_by_value|set_by_value"),
    ("Boa (interpreter and built-ins)", r"boa_|regress"),
    ("layer between the engine and the browser", r"preck_js|mozjs::|\bjs::rust::|glue::"),
    ("SpiderMonkey", r"\bjs::|\bJS::|mozjs|\bjit\b|\[JIT\]|perf-\d+\.map|//anon|\[unknown\]"),
    ("WebGL calls of the browser", r"(?i)webgl|canvas_traits|surfman|glow::|sparkle"),
]


def part(where: str) -> str:
    return next((name for name, pattern in PARTS if re.search(pattern, where)), "other")


def main() -> None:
    threads: collections.Counter = collections.Counter()
    parts: collections.defaultdict = collections.defaultdict(collections.Counter)
    symbols: collections.defaultdict = collections.defaultdict(collections.Counter)
    for line in sys.stdin:
        match = LINE.match(line)
        if not match:
            continue
        thread, _, symbol, dso = match.groups()
        if thread.startswith(("swapper", "perf")):
            continue
        threads[thread] += 1
        parts[thread][part(f"{symbol} {dso}")] += 1
        symbols[thread][f"{symbol[:150]} ({dso.rsplit('/', 1)[-1]})"] += 1
    total = sum(threads.values())
    print(f"\n### {sys.argv[1]}: {total} samples at 199 a second\n")
    for thread, count in threads.most_common(5):
        print(f"**{thread}**: {count / 199:.1f} s\n")
        print("| Part | Share of the thread |\n| --- | ---: |")
        for name, samples in parts[thread].most_common():
            if samples * 100 >= count:
                print(f"| {name} | {samples * 100 / count:.0f} % |")
        print("\n```")
        for symbol, samples in symbols[thread].most_common(25 if count * 10 > total else 5):
            print(f"{samples * 100 / count:5.1f} % {symbol}")
        print("```\n")


if __name__ == "__main__":
    main()
