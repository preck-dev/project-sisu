#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""A profile of the script threads by what a compiler could take away (issue #2110).

Usage: parts.py FOLDER_OF_REPORT SYMBOLS PROFILE...

The profiles are those of pages.py, and report.py is beside it (see README.md).

Each sample counts for its innermost function, by the groups of bound.py (own time), with memory, collector, built-ins
and the parser apart. Below that, how many times shorter it gets if a compiler takes the groups away.
"""

import gzip
import json
import re
import sys
from collections import Counter

sys.path.insert(0, sys.argv[1])
args = sys.argv[2:]
import report  # noqa: E402

NOT = re.compile(r"bytecompiler|ByteCompiler|boa_parser|boa_ast|boa_interner|scope_analyzer")
GROUPS = [
    ("collector", r"boa_gc::|::Collector|BoaGc|trace_non_roots|as boa_gc::trace::Trace>"),
    ("1 loop", r"^<boa_engine::context::Context>::run('\d+)?$"),
    ("6 environments", r"environments|_binding"),
    (
        "3 calls and frames",
        r"function::function_call|push_frame|drop_frame|handle_return|CallFrame|function_construct|recursion::guard"
        r"|opcode::handle_call|pop_arguments|opcode::handle_return|JsObject>::call_unchecked",
    ),
    ("2 handlers", r"boa_engine::vm::opcode::"),
    (
        "4 caches, keys, values",
        r"inline_cache|to_property_key|base_class|NanBoxedValue"
        r"|JsValue>::(strict_equals|to_boolean|equals|add|sub|mul|rem|as_|to_|shl|shr|ushr|bit)"
        r"|drop_glue::<alloc::vec::Vec<boa_engine::value::JsValue>>",
    ),
    (
        "5 properties in tables",
        r"PropertyKey|ordinary_|read_own_property|property_map|shape::|array_exotic|DescriptorKind"
        r"|validate_and_apply|internal_methods",
    ),
    ("strings", r"boa_string"),
    ("built-ins", r"boa_engine::builtins|native_function"),
    ("memory", r"_rjem|malloc|sdallocx"),
    ("the rest of Boa", r"boa_engine"),
]
GROUPS = [(n, re.compile(p)) for n, p in GROUPS]
symbols = report.Symbols(args[0])
columns = []
for path in args[1:]:
    data = json.load(gzip.open(path, "rt"))
    module = next(i for i, n in enumerate(data["modules"]) if "servoshell" in n)
    tools = [(a, b) for name, a, b in data["steps"] if name == "tool"]
    counts, total = Counter(), 0
    for stamp, _tid, _kernel, frames in data["samples"]:
        if any(a <= stamp <= b for a, b in tools):
            continue
        total += 1
        names = [symbols.name(a - (1 if i else 0)) if m == module else "lib" for i, (m, a) in enumerate(frames)]
        if any("boa_gc::Collector" in n or "BoaGc" in n and "alloc_gc" not in n for n in names[:12]) and any(
            re.search(r"<boa_gc::Collector>::", n) for n in names
        ):
            counts["collector"] += 1
            continue
        running = any(GROUPS[1][1].search(n) for n in names)
        inner = names[: next((i for i, n in enumerate(names) if GROUPS[1][1].search(n)), len(names))]
        if any(NOT.search(n) for n in inner):
            counts["parse, scopes, compile"] += 1
            continue
        if not running:
            counts["not in the loop"] += 1
            continue
        first = next((n for n in names if n != "lib"), "lib")
        if names[0] == "lib":  # copies and the like: with the memory
            counts["memory"] += 1
            continue
        counts[next((g for g, p in GROUPS if p.search(first)), "the browser, called by scripts")] += 1
    columns.append((data["position"], total / data["hz"], {k: 100 * v / total for k, v in counts.items()}))
rows = sorted({k for _, _, c in columns for k in c}, key=lambda k: (not k[0].isdigit(), k))
print("share of samples, %".ljust(34) + "".join(f"{p:>8}" for p, _, _ in columns))
print("seconds".ljust(34) + "".join(f"{s:8.1f}" for _, s, _ in columns))
shares = [c for _, _, c in columns]
for r in rows:
    print(r.ljust(34) + "".join(f"{c.get(r, 0):8.1f}" for _, _, c in columns))
# Machine code took 1 / 3.7 of the interpreter for the same opcodes: 3.5 and 12.9 ns a round (section 4 of the note).
for label, groups in (
    ("loop, handlers, calls", "123"),
    ("and caches, keys, values", "1234"),
    ("and properties, environments", "123456"),
):
    for name, left in (("at the speed of the experiment", 1 / 3.7), ("free", 0)):
        taken = [sum(v for k, v in c.items() if k[0] in groups) / 100 for c in shares]
        print(f"{label}, {name}".ljust(62) + "".join(f"{1 / (1 - t * (1 - left)):7.2f}" for t in taken))
