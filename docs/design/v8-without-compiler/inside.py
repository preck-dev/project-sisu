#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What Boa's three largest parts consist of, and the share of single functions with all that they call.

Usage: inside.py STACKS.json[.gz] TIMES.tsv[.gz]

In the first tables a sample goes to the innermost function that a rule names. The last table counts a sample for every
rule that names any of its functions, so its rows overlap.
"""

import collections
import csv
import json
import re
import sys

import boa_rules
import parts

SCANNING = [
    ("interner: hash, look up, compare", r"boa_interner"),
    ("numbers", r"lexer::number|fast_float|dec2flt|from_str_radix"),
    ("strings", r"lexer::string|StringLiteral"),
    ("templates", r"lexer::template"),
    ("regular expressions", r"lexer::regex"),
    ("names", r"[Kk]eyword|lexer::identifier"),
    ("tokens read ahead, line ends", r"buffered_lexer|BufferedLexer"),
    ("the lexer's cursor", r"lexer::cursor"),
    ("the lexer itself", r"boa_parser::lexer|boa_parser::source"),
]
PARSING = [
    ("checks on the finished tree", r"boa_ast::operations|declared_names|bound_names"),
    ("giving the tree back", r"drop_glue::<boa_ast"),
    ("scopes made while parsing", r"boa_ast::scope"),
    ("nodes of the tree", r"^<?boa_ast"),
    ("lists that grow", r"RawVec|finish_grow|::realloc"),
    ("the parser's cursor", r"parser::cursor"),
    ("the levels of the grammar", r"boa_parser::parser"),
]
SCOPES = [
    ("optimiser", r"optimizer"),
    ("index of the scopes", r"ScopeIndexVisitor"),
    ("names to scopes", r"BindingCollector"),
    ("which names escape", r"EscapeAnalyzer"),
]
WITH_CALLS = [
    ("memory blocks made larger (realloc)", r"::realloc$"),
    ("opcodes of iteration", r"opcode::handle_(iterator|get_iterator)"),
    ("one step of for-in", r"ForInIterator>::step"),
    ("literals of regular expressions", r"handle_store_regexp"),
    ("new closures", r"handle_get_function$"),
    ("new shapes", r"insert_property_transition"),
    ("searches in finished trees (contains)", r"operations::contains::"),
]


def main() -> None:
    config = "boa-samples"
    with parts.opened(sys.argv[1]) as handle:
        data = json.load(handle)[config]
    with parts.opened(sys.argv[2]) as handle:
        every = [r for r in csv.DictReader(handle, delimiter="\t", quoting=csv.QUOTE_NONE) if r["step"] != "after"]
    ended = {(r["position"], r["step"], r["config"], r["round"]) for r in every if r["outcome"] == "ok"}
    runs = {(r["config"], r["round"]) for r in every}
    good = {(p, s) for p, s, *_ in ended if all((p, s, *run) in ended for run in runs)}
    rows = [(weight, stack) for position, _, step, weight, stack in data["rows"] if (position, step) in good]
    names = data["names"]
    rules = [(part, re.compile(rule)) for part, rule in boa_rules.RULES]
    kind_of = [next((part for part, rule in rules if rule.search(name)), None) for name in names]
    total = sum(weight for weight, _ in rows)

    def table(title: str, kind: str, inside: str | None, groups: list[tuple[str, str]]) -> None:
        members = [(name, {i for i, text in enumerate(names) if re.search(rule, text)}) for name, rule in groups]
        found: collections.Counter[str] = collections.Counter()
        copies = 0
        for weight, stack in rows:
            kinds = [kind_of[f] for f in stack if kind_of[f]]
            if parts.whose(kinds) != kind:
                continue
            if inside and next((k for k in kinds if k in ("CHECK", "PARSE", "SCOPES")), "PARSE") != inside:
                continue
            found[next((name for f in stack for name, group in members if f in group), "other")] += weight
            copies += weight * names[stack[0]].startswith("[libc")
        own = sum(found.values())
        print(f"\n{title}: {own / total:.1%} of all samples; {copies / own:.0%} of it in libc (copies and compares)")
        for name, weight in found.most_common():
            print(f"{weight / own:6.1%} {weight / total:6.2%} {name}")

    print(f"{total} samples")
    table("Scanning for the full parse", "SCAN", "PARSE", SCANNING)
    table("The rest of the full parse", "PARSE", None, PARSING)
    table("Scopes", "SCOPES", None, SCOPES)

    opcodes = [
        re.search(r"opcode::handle_(\w+)$|(?:^|::)(run_simple|native_function_call|function_call|execute_one)", n)
        for n in names
    ]
    found: collections.Counter[str] = collections.Counter()
    for weight, stack in rows:
        if parts.whose([kind_of[f] for f in stack if kind_of[f]]) == "interpreter":
            match = next((opcodes[f] for f in stack if opcodes[f]), None)
            found[match[1] or match[2] if match else "other"] += weight
    print(f"\nInterpreter: {sum(found.values()) / total:.1%} of all samples")
    for name, weight in found.most_common(16):
        print(f"{weight / total:6.2%} {name}")

    print("\nWith all that they call, of all samples")
    for name, rule in WITH_CALLS:
        group = {i for i, text in enumerate(names) if re.search(rule, text)}
        print(f"{sum(weight for weight, stack in rows if not group.isdisjoint(stack)) / total:6.2%} {name}")


if __name__ == "__main__":
    main()
