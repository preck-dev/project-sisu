#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Divides the samples of gather.py by the kind of work, for V8 and for Boa in the same words.

Usage: parts.py STACKS.json[.gz] TIMES.tsv[.gz] CONFIG [--rest N] [--part NAME N]

A sample goes to the innermost function that says whose work it is; the allocator, copies of memory and the like go to
the one that called them. The shares of a site are put on its measured time (`thread_us` of TIMES.tsv, the same runs).
--rest lists what no rule names, --part the functions of one part by their own time.
"""

import collections
import csv
import gzip
import json
import re
import statistics
import sys

SHOWN = ["014", "022", "036", "078", "095", "100"]

V8 = [
    (
        "collections",
        r"internal::(Heap::(Collect|Perform|Scavenge|MarkCompact)|Scaveng|MarkCompact|Marking|Sweeper|YoungGen|MinorMark|IncrementalMarking|GCTracer|ConcurrentMark|LocalHeap::Coll|NewSpace::Grow|SemiSpace)",
    ),
    (
        "text of the script",
        r"Shell::(ReadFile|ReadChars|Source::ConvertToString)|String::NewFromUtf8|Utf8Decoder|Factory::NewStringFromUtf8|String::Flatten|CompilationCache|StringHasher::HashSequentialString.*unsigned short|CalculateLineEnds",
    ),
    (
        "SCAN",
        r"internal::(Scanner|PerfectKeywordHash|LiteralBuffer|\S*CharacterStream|AstValueFactory::Get|AstRawString::Equal|BufferedUtf16)|AstRawStringMapMatcher",
    ),
    (
        "compile",
        r"interpreter::(?!Interpreter::)|InterpreterCompilationJob|FinalizeSingleUnoptimized|FinalizeUnoptimized|BytecodeGenerator|SourcePositionTableBuilder|BoilerplateBuilder|ObjectLiteral::|ArrayLiteral::|AstValueFactory::Internalize|AstRawString::Internalize|AllocateScopeInfos|ScopeInfo::Create|FeedbackMetadata|IterativelyExecuteAndFinalize|SharedFunctionInfo::(Init|Set)|Factory.*NewSharedFunctionInfo",
    ),
    (
        "SCOPES",
        r"DeclarationScope::(Analyze\(|AllocateVariables)|Scope::(ResolveVariablesRecursively|AllocateVariables)|Rewriter",
    ),
    (
        "CHECK",
        r"ParserBase<v8::internal::PreParser>|internal::PreParser|Parser::SkipFunction|PreparseData|ParserTypes<v8::internal::PreParser>",
    ),
    (
        "PARSE",
        r"ParserBase<v8::internal::Parser>|internal::Parser::|internal::parsing::|ParserTypes<v8::internal::Parser>|DeclarationScope::|internal::ParseInfo",
    ),
    (
        "compile",
        r"internal::Compiler::|CompileToplevel|Runtime_CompileLazy|Builtins_CompileLazy|ScriptCompiler::|CompileScriptOnMainThread",
    ),
    (
        "caches missed",
        r"Runtime_(Load|Store|KeyedLoad|KeyedStore|Define|Keyed|Clone)\w*IC\w*_|internal::(LoadIC|StoreIC|KeyedLoadIC|KeyedStoreIC|IC)::|Runtime_(Get|Set|Define|DeclareGlobals|StoreGlobal)\w*|Runtime_NewClosure|Runtime_DefineClass",
    ),
    (
        "literals and closures",
        r"Runtime_Create(Object|Array|RegExp)Literal|Builtins_(CreateObject|CreateArray|CreateEmpty|CreateClosure|CreateRegExp|FastNewClosure|CreateShallow|CreateBlock|CreateFunction|FastNewFunctionContext|FastNewObject|GetTemplateObject|CloneObject)\w*",
    ),
    (
        "interpreter",
        r"Builtins_(\w+Handler$|InterpreterEntryTrampoline|InterpreterPushArgs\w*|InterpreterEnter\w*|(Load|Store|KeyedLoad|KeyedStore|KeyedHas|Define\w*)(Global)?IC\w*|LookupGlobalIC\w*|Call(Function)?_\w+|Call_\w+|Construct\w*|JSConstruct\w*|ArgumentsAdaptor\w*|CallWith\w+|ToBoolean\w*|(Add|Subtract|Multiply|Divide|Modulus|Bitwise\w+|Shift\w+|Equal|StrictEqual|LessThan\w*|GreaterThan\w*|Increment|Decrement|Negate)(_\w+)?$|CEntry\w*|JSEntry\w*|RecordWrite\w*|Typeof\w*|InstanceOf\w*|CallProxy|StackCheck\w*)",
    ),
    (
        "built-ins",
        r"Builtins_|internal::Builtin_|internal::Runtime_|internal::RegExp|internal::Json|internal::\w*Dictionary",
    ),
    ("interpreter", r"internal::Execution::|internal::\(anonymous namespace\)::Invoke"),
    ("outside", r"v8::Shell|v8::platform|^main"),
]

# Blocks of memory asked for and given back: jemalloc and Boa itself, partition_alloc and the zones of V8.
MEMORY = r"_rjem|^(i?malloc|i?free|calloc|realloc)|_fastpath|cache_bin|je_|^tcache|arena_|partition_alloc|internal::Zone::|AccountingAllocator|__rust_(alloc|dealloc|realloc)"


READING = {"SCAN", "CHECK", "PARSE", "SCOPES", "compile"}


def whose(found: list[str]) -> str:
    """The work of a sample, from the kinds of its functions, the innermost first."""
    if not found:
        return "no rule"
    kind = found[0]
    around = next((k for k in found if k != kind), kind)
    if kind not in READING and around in READING:
        return around  # a helper of the interpreter in the compiler or the parser, which never run a script
    if kind == "caches missed" and around in ("built-ins", "literals and closures"):
        return around  # a built-in or a literal that reads or adds a property
    return kind


def opened(path: str) -> object:
    return gzip.open(path, "rt", encoding="utf-8") if path.endswith(".gz") else open(path, encoding="utf-8")


def main() -> None:
    config = sys.argv[3]
    with opened(sys.argv[1]) as handle:
        data = json.load(handle)[config]
    is_boa = config.startswith("boa")
    if is_boa:
        import boa_rules  # the longer list for Boa

        rules = [(part, re.compile(rule)) for part, rule in boa_rules.RULES]
        first_call, whole = boa_rules.FIRST_CALL, boa_rules.WHOLE
    else:
        rules = [(part, re.compile(rule)) for part, rule in V8]
        first_call, whole = (
            r"Runtime_CompileLazy|Compiler::Compile\(v8::internal::Isolate\*, v8::internal::(DirectHandle<v8::internal::JSFunction>|Handle<v8::internal::Shared)",
            r"CompileScriptOnMainThread|GetSharedFunctionInfoForScript",
        )
    names = data["names"]
    kind_of: list[str | None] = [next((part for part, rule in rules if rule.search(name)), None) for name in names]
    late = {i for i, name in enumerate(names) if re.search(first_call, name)}
    top = {i for i, name in enumerate(names) if re.search(whole, name)}
    memory = [bool(re.search(MEMORY, name)) for name in names]
    blocks: dict[str, collections.Counter[str]] = collections.defaultdict(collections.Counter)
    scan_in = {"CHECK", "PARSE", "SCOPES"}

    def part_of(stack: list[int]) -> tuple[str, str]:
        kind = whose([kind_of[f] for f in stack if kind_of[f]])
        if not kind.isupper() and kind != "compile":
            return kind, ""
        when = next(
            ("first call" if f in late else "whole script" for f in stack if f in late or f in top), "whole script"
        )
        if kind == "SCAN":
            inside = next((kind_of[f] for f in stack if kind_of[f] in scan_in), "PARSE")
            return f"{when}: {inside.lower()}", "scan"
        return f"{when}: {kind.lower()}", ""

    with opened(sys.argv[2]) as handle:
        every = [r for r in csv.DictReader(handle, delimiter="\t", quoting=csv.QUOTE_NONE) if r["step"] != "after"]
    ended = {(r["position"], r["step"], r["config"], r["round"]) for r in every if r["outcome"] == "ok"}
    runs = {(r["config"], r["round"]) for r in every}
    good = {(p, s) for p, s, *_ in ended if all((p, s, *run) in ended for run in runs)}
    times = [r for r in every if r["config"] == config]
    rounds = {r["round"] for r in times}
    total: dict[tuple[str, str], float] = collections.defaultdict(float)
    for r in times:
        if (r["position"], r["step"]) in good:
            total[r["position"], r["round"]] += float(r["thread_us"]) / 1000
    positions = sorted({p for p, _ in good})
    middle = {p: statistics.median(total[p, n] for n in rounds) for p in positions}
    counts: dict[str, collections.Counter[str]] = collections.defaultdict(collections.Counter)
    scans: dict[str, collections.Counter[str]] = collections.defaultdict(collections.Counter)
    rest: collections.Counter[str] = collections.Counter()
    own: dict[str, collections.Counter[str]] = collections.defaultdict(collections.Counter)
    for position, _, step, weight, stack in data["rows"]:
        if (position, step) not in good:
            continue
        part, scan = part_of(stack)
        counts[part][position] += weight
        if scan:
            scans[part][position] += weight
        if part == "no rule":
            rest[" < ".join(names[f][:70] for f in stack[:4])] += weight
        own[part][names[stack[0]]] += weight
        if any(memory[f] for f in stack[:12]):
            blocks[part][position] += weight
    of_site = {p: sum(c[p] for c in counts.values()) for p in positions}

    def row(name: str, counter: collections.Counter[str]) -> None:
        each = {p: counter[p] / of_site[p] * middle[p] if of_site[p] else 0.0 for p in positions}
        print(f"| {name} | {sum(each.values()):.0f} | " + " | ".join(f"{each.get(p, 0):.0f}" for p in SHOWN) + " |")

    print(f"| {config}, ms | {len(positions)} sites | " + " | ".join(SHOWN) + " |")
    for part in sorted(counts, key=lambda p: (p.split(":")[0] not in ("whole script", "first call"), p)):
        row(part, counts[part])
        if part in scans:
            row("- of it scanning", scans[part])
        if part in blocks:
            row("- of it blocks of memory", blocks[part])
    print(f"| all | {sum(middle.values()):.0f} | " + " | ".join(f"{middle.get(p, 0):.0f}" for p in SHOWN) + " |")
    print("samples:", sum(of_site.values()))
    if "--rest" in sys.argv:
        for text, weight in rest.most_common(int(sys.argv[sys.argv.index("--rest") + 1])):
            print(weight, text)
    if "--part" in sys.argv:
        at = sys.argv.index("--part")
        for text, weight in own[sys.argv[at + 1]].most_common(int(sys.argv[at + 2])):
            print(f"{weight / sum(own[sys.argv[at + 1]].values()):6.1%} {text[:170]}")


if __name__ == "__main__":
    main()
