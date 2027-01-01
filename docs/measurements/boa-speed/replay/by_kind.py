#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The script time of one replayed visit by kind of work, for Boa and for V8 without compilers.

Usage: by_kind.py boa OUT.json SYMBOLS PROGRAM ENGINE_SRC [--names N]
       by_kind.py v8 OUT.json SYMBOLS MAPS [--names N]

OUT.json and OUT.json.prof.gz are those of counted_visit.py (PROFILE=time). SYMBOLS is `nm -n --defined-only
PROGRAM | c++filt`; for Chromium the program is its file of debugging symbols, and MAPS the folder of
--perf-basic-prof-path. ENGINE_SRC is core/engine/src of the fork's commit in PROGRAM: the opcodes of the
interpreter's loop are told apart by its jump table.

Only the thread with the most samples counts. Prints each kind with its seconds, share, and billions of
instructions (its share of the time on the thread's instructions: an estimate).
"""

import bisect
import collections
import gzip
import json
import re
import struct
import subprocess
import sys
from pathlib import Path

PLAIN, OUTER, CALLS, PROPERTIES, MADE, TEXTS, BUILTINS, MEMORY, COLLECTOR, PARSING, BROWSER = KINDS = [
    "numbers, tests, jumps, moves", "variables of outer functions", "calls and returns", "properties and elements",
    "arrays, objects, functions made", "texts", "built-ins", "memory: taking and giving back", "collector",
    "parsing and compiling", "the browser: DOM, style, layout",
]  # fmt: skip

# The names of opcodes, Boa's and V8's.
OPCODES = [
    (TEXTS, r"Concat|ToString|TemplateLookup"),
    (PROPERTIES, r"Property|Element|GetLength|Keyed|Named|SuperGet|SetHomeObject|Private|InArrayLiteral|DefineOwn|DefineKeyed|^In$|InstanceOf|TestIn|ForIn|Prototype|ToPropertyKey|Descriptor"),
    (OUTER, r"Name|Lexical|Context|Scope|Environment|Binding|Global|LookupSlot|TdzHole|ThisHole|Locator|DefVar|DefInitVar|DeleteName"),
    (MADE, r"Create|StoreEmptyArray|StoreNewArray|StoreArray|PushValueToArray|PushElision|PushIterator|StoreEmptyObject|StoreObject|GetFunction|GetArrow|GetAsync|GetGenerator|Class|Literal|StoreRegexp|CloneObject|Template"),
    (CALLS, r"Call|Return|New$|^New|Construct|Argument|Accumulator|PushFrom|PushTemporary|PopInto|Rest|Generator|Await|Yield|Async|Super|^This|CheckReturn|Throw|Handler|Exception|Finally|Iterator"),
    (PLAIN, r""),
]  # fmt: skip
OPCODES = [(k, re.compile(p)) for k, p in OPCODES]


def of_opcode(name: str) -> str:
    return next(k for k, p in OPCODES if p.search(name))


class Symbols:
    def __init__(self, path: str) -> None:
        self.at, self.names = [], []
        with open(path, encoding="utf-8", errors="replace") as handle:
            for line in handle:
                address, kind, name = line.rstrip("\n").split(" ", 2)
                if kind in "tTwWiu":
                    self.at.append(int(address, 16))
                    self.names.append(re.sub(r"\[[0-9a-f]{12,16}\]", "", name))

    def name(self, address: int) -> str:
        return self.names[bisect.bisect_right(self.at, address) - 1]


def main_thread(samples: list) -> int:
    return collections.Counter(s[1] for s in samples).most_common(1)[0][0]


class Loop:
    """Boa's loop: which opcode an address in it belongs to."""

    def __init__(self, symbols: Symbols, program: str, source: str) -> None:
        i = next(i for i, n in enumerate(symbols.names) if re.fullmatch(r"<boa_engine::context::Context>::run", n))
        self.start = symbols.at[i]
        self.end = next(a for a in symbols.at[i:] if a > self.start)
        listing = subprocess.run(
            ["objdump", "-d", "--no-show-raw-insn", f"--start-address={self.start:#x}", f"--stop-address={self.end:#x}", program],
            capture_output=True, text=True, check=True,
        ).stdout.splitlines()  # fmt: skip
        text = Path(source, "vm/opcode/mod.rs").read_text()
        names = re.findall(r"^    ([A-Z][A-Za-z0-9]*)\b", text[text.index("\ngenerate_opcodes! {") :], re.M)
        self.names = names
        self.starts, self.of, self.dispatch = [], [], (0, 0)
        for n, line in enumerate(listing):
            found = re.search(r"cmp +\$0x([0-9a-f]+),%e", line.replace("\t", " "))
            if not found or int(found[1], 16) < 0x90:
                continue
            near = listing[n : n + 9]
            table = next((re.search(r"# ([0-9a-f]+)", x) for x in near if "lea" in x and "rip" in x), None)
            jump = next((k for k, x in enumerate(near) if re.search(r"jmp +\*", x)), None)
            if table and jump is not None:
                self.read(program, int(table[1], 16), int(found[1], 16) + 1, names)
                self.dispatch = (int(listing[n - 3].split(":")[0], 16), int(listing[n + jump + 1].split(":")[0], 16))
                break
        if not self.starts:  # when every opcode has a way in the loop, the compiler leaves the comparison out
            for n, line in enumerate(listing):
                near = listing[n : n + 6]
                table = next((re.search(r"# ([0-9a-f]+)", x) for x in near if "lea" in x and "rip" in x), None)
                jump = next((k for k, x in enumerate(near) if re.search(r"jmp +\*", x)), None)
                if "movzbl" in line and table and jump is not None:
                    self.read(program, int(table[1], 16), len(names), ["", *names])
                    self.dispatch = (int(line.split(":")[0], 16), int(listing[n + jump + 1].split(":")[0], 16))
                    break
        assert self.starts, "no jump table"
        self.follow(listing)

    def read(self, program: str, table: int, count: int, names: list[str]) -> None:
        with open(program, "rb") as handle:
            handle.seek(table)  # .rodata: the place in the file is the address
            offsets = struct.unpack(f"<{count}i", handle.read(4 * count))
        found = collections.defaultdict(list)
        for i, offset in enumerate(offsets):
            found[table + offset].append(names[i + 1] if i + 1 < len(names) else "?")
        self.starts = sorted(found)
        # The place where every opcode without a short way goes: back to the handler.
        self.of = [names_[0] if len(names_) < 20 else "to a handler" for names_ in (found[s] for s in self.starts)]

    def follow(self, listing: list[str]) -> None:
        """Which opcodes reach each instruction: the compiler puts the rarer half of a way far from its start."""
        code = []
        for line in listing:
            if found := re.match(r" *([0-9a-f]+):\t(\S+) *(\*?)(?:0x)?([0-9a-f]+)?(?= |$|\t)", line):
                code.append((int(found[1], 16), found[2], found[3], found[4]))
        places = {a: i for i, (a, *_) in enumerate(code)}
        jumps = collections.Counter()
        after: list[list[int]] = []
        for i, (_, word, star, target) in enumerate(code):
            goes = []
            if word.startswith("j") and not star and target and int(target, 16) in places:
                goes.append(places[int(target, 16)])
                jumps[goes[0]] += 1
            if not word.startswith(("jmp", "ret", "ud2")) and i + 1 < len(code):
                goes.append(i + 1)
            after.append(goes)
        # Every opcode goes back to the head of the loop: nothing is followed beyond it.
        head = jumps.most_common(1)[0][0]
        self.head = code[head][0]
        first = places[self.dispatch[0]]
        reached = collections.defaultdict(set)
        for start, name in zip(self.starts, self.of):
            queue, seen = [places[start]], set()
            while queue:
                i = queue.pop()
                if i in seen or i == head or i == first:
                    continue
                seen.add(i)
                reached[i].add(name)
                queue += after[i]
        self.places = [a for a, *_ in code]
        self.reached = [reached[i] for i in range(len(code))]

    def opcode(self, address: int) -> str:
        """The opcode; `the next opcode` for the head of the loop, `to a handler` for what more than three share."""
        if self.dispatch[0] <= address < self.dispatch[1] or self.head <= address < self.dispatch[0]:
            return "the next opcode"
        names = self.reached[bisect.bisect_right(self.places, address) - 1]
        real = sorted(names - {"to a handler"})
        return real[0] if 0 < len(real) <= 3 else "to a handler"


BOA_COLLECTOR = re.compile(
    r"<boa_gc::Collector>|trace_non_roots|boa_gc::collect|as boa_gc::trace::Trace>|run_finalizer|BoaGc>::(?!alloc)"
)
BOA_PARSING = re.compile(
    r"boa_parser|boa_ast|boa_interner|bytecompiler|ByteCompiler|scope_analyzer|<boa_engine::script::Script>::(parse|codeblock)"
)
BOA_MEMORY = re.compile(
    r"_rjem|malloc|sdallocx|rallocx|^__rust_|^<alloc::|drop_in_place|drop_glue|dalloc|tcache|arena_|alloc_gc|BoaGc>::alloc|external_memory"
)
BOA_RUN = re.compile(r"^<boa_engine::context::Context>::run('\d+)?$")
BOA_HANDLER = re.compile(
    r"boa_engine::vm::opcode::.*?([A-Z][A-Za-z0-9]+)(?:<[^>]*>)?>?(?:::operation|::handle|::)|opcode::(handle_\w+)"
)
NOT_BOA = re.compile(r"script::|preck_js|layout::|style::|script_bindings|servo_|html5ever|webrender|stylo|selectors")


def boa(note: dict, taken: dict, symbols: Symbols, program: str, source: str) -> tuple:
    loop = Loop(symbols, program, source)
    kinds, names = collections.Counter(), collections.Counter()
    tid = main_thread(taken["samples"])
    for _, of, _, _, frames in taken["samples"]:
        if of != tid:
            continue
        inner = [
            symbols.name(a - (1 if i else 0)) if "servoshell" in m else "lib " + m.rsplit("/", 1)[-1]
            for i, (m, a) in enumerate(frames)
        ]
        at = next((i for i, n in enumerate(inner) if BOA_RUN.search(n)), None)
        below = inner if at is None else inner[:at]
        leaf = next((n for n in inner if not n.startswith("lib ")), "lib")
        if any(BOA_COLLECTOR.search(n) for n in below):
            kind, name = COLLECTOR, leaf
        elif any(BOA_PARSING.search(n) for n in below):
            kind, name = PARSING, leaf
        elif at == 0:
            name = loop.opcode(frames[0][1])
            kind, name = of_opcode(name) if name[0].isupper() else PLAIN, "loop: " + name
        elif any(NOT_BOA.search(n) for n in below) or at is None:
            kind, name = BROWSER, leaf
        elif BOA_MEMORY.search(leaf) or inner[0].startswith("lib libc"):
            kind, name = MEMORY, leaf
        elif "boa_string" in leaf or any("builtins::string" in n for n in below) or "JsString" in leaf:
            kind, name = TEXTS, leaf
        elif any(
            "boa_engine::builtins" in n and not re.search("builtins::function|number::conversions|ObjectTemplate", n)
            for n in below
        ):
            kind, name = BUILTINS, leaf
        else:
            handler = next((m for n in reversed(below) if (m := BOA_HANDLER.search(n))), None)
            if handler:
                word = handler[1] or handler[2].removeprefix("handle_").title().replace("_", "")
            else:
                word = "Call" if re.search(r"function_call|push_frame|native_function", " ".join(below)) else below[-1]
            kind = of_opcode(word) if handler or word == "Call" else CALLS if "function" in word else PLAIN
            if "ObjectTemplate" in leaf:
                kind = MADE
            if re.search(r"_dense_property|property_map::|inline_cache", leaf) and kind == PLAIN:
                kind = PROPERTIES
            if re.search(r"environments|unchanged_binding|find_runtime_binding", leaf):
                kind = OUTER
            name = f"{word[:60]}: {leaf}"
        kinds[kind] += 1
        names[kind, name[:170]] += 1
    return tid, kinds, names


V8_BUILTINS = [
    (PROPERTIES, r"LoadIC|StoreIC|KeyedLoad|KeyedStore|StoreFastElement|StoreInArrayLiteral|DefineKeyed|DefineNamed|HasProperty|ElementsTransition|GrowFastElements|GetProperty|SetProperty|InstanceOf|ToName|LoadGlobalIC|OrdinaryHasInstance|KeyedHas|ForIn|WeakMapLookup|FindOrdered|EnumerableOwn"),
    (TEXTS, r"String(?!ify)|CharCode|SubString|RegExp|NumberToString|ToString"),
    (MADE, r"CreateShallow|CreateArray|CreateObject|CreateEmpty|FastNewClosure|FastNewObject|FastNewFunctionContext|CloneFast|CreateRegExp|Allocate|NewArgs"),
    (CALLS, r"InterpreterEntry|InterpreterPush|Call_|CallFunction|Construct|JSConstruct|FunctionPrototype(Call|Apply)|CallOrConstruct|InterpreterEnter|JSEntry|CallVarargs|CallBound|CEntry|Reflect(Apply|Construct)|ArgumentsAdaptor|HandleApiCall|CallApi|InterruptCheck|StackCheck|CompileLazy"),
    (PLAIN, r"^(Add|Subtract|Multiply|Divide|Modulus|Bitwise|Shift|Equal|StrictEqual|LessThan|GreaterThan|Negate|Increment|Decrement|ToNumber|ToNumeric|NonNumber|Typeof|ToBoolean|Exponentiate|DoubleToI)"),
    (COLLECTOR, r"RecordWrite|EphemeronKeyBarrier|IndirectPointerBarrier"),
    (BUILTINS, r""),
]  # fmt: skip
V8_BUILTINS = [(k, re.compile(p)) for k, p in V8_BUILTINS]
V8_COLLECTOR = re.compile(
    r"MarkCompact|Marking|Scaveng|Sweep|v8::internal::Heap::|GarbageCollect|Evacuat|cppgc|Compactor|YoungGen|Remembered|PageMetadata|MemoryChunk|EphemeronHashTable|GlobalHandles"
)
V8_PARSING = re.compile(
    r"Parser|Scanner|BytecodeGenerator|interpreter::|Compiler|AstValue|AstRaw|ast_|DeclarationScope|v8::internal::Scope|Zone|FeedbackMetadata|CompilationCache|Preparse|SharedFunctionInfo|SourcePositionTable"
)
V8_BROWSER = re.compile(r"blink::|WTF::|cc::|Sk[A-Z]|base::|mojo|content::|gfx::|viz::")
V8_TEXTS = re.compile(r"String|Utf8|Utf16")


def v8(note: dict, taken: dict, symbols: Symbols, maps: str) -> tuple:
    kinds, names = collections.Counter(), collections.Counter()
    tid = main_thread(taken["samples"])
    pid = next(s[0] for s in taken["samples"] if s[1] == tid)
    low, high, base = taken["code"][str(pid)]
    made = []
    with open(Path(maps, f"perf-{pid}.map"), encoding="utf-8", errors="replace") as handle:
        for line in handle:
            address, size, name = line.rstrip("\n").split(" ", 2)
            made.append((int(address, 16), int(size, 16), name))
    made.sort()
    starts = [m[0] for m in made]

    def of(address: int) -> tuple[bool, str]:
        i = bisect.bisect_right(starts, address) - 1
        if i >= 0 and address < made[i][0] + made[i][1]:
            return True, made[i][2]
        return False, symbols.name(address - base) if low <= address < high else "[library]"

    def generated(name: str) -> str | None:
        kind, _, rest = name.partition(":")
        if kind == "BytecodeHandler":
            return of_opcode(rest.split(".")[0])
        return next(k for k, p in V8_BUILTINS if p.search(rest)) if kind == "Builtin" else None

    for _, t, _, addresses in taken["samples"]:
        if t != tid:
            continue
        ours, name = of(addresses[0])
        if ours:
            kind = generated(name) or CALLS
        else:
            stack = [of(a) for a in addresses[1:]]
            near = [name, *[n for _, n in stack[:6]]]
            caller = next((n for g, n in stack if g), "")
            if any(V8_COLLECTOR.search(n) for n in near):
                kind = COLLECTOR
            elif any(V8_PARSING.search(n) for n in near):
                kind = PARSING
            elif V8_BROWSER.search(name) or (not caller) or any(V8_BROWSER.search(n) for n in near[:4]):
                kind = BROWSER
            elif V8_TEXTS.search(name) and "StringTable" not in name:
                kind = TEXTS
            else:
                kind = generated(caller) or BUILTINS
            name = f"C++ {name[:90]} < {caller}"
        kinds[kind] += 1
        names[kind, name[:170]] += 1
    return tid, kinds, names


def main() -> None:
    args = sys.argv[1:]
    show = int(args[args.index("--names") + 1]) if "--names" in args else 0
    engine, out, symbols, *rest = args[: args.index("--names")] if show else args
    note = json.loads(Path(out).read_text())
    taken = json.load(gzip.open(out + ".prof.gz", "rt"))
    tid, kinds, names = {"boa": boa, "v8": v8}[engine](note, taken, Symbols(symbols), *rest)
    thread = next(t for t in note["threads"] if t["tid"] == tid)
    total = sum(kinds.values())
    print(
        f"{engine} {Path(out).name}: {thread['ms'] / 1000:.2f} s, {thread['instructions'] / 1e9:.1f} G instructions, {total} samples, {taken['lost']} lost"
    )
    for kind in KINDS:
        share = kinds[kind] / total
        print(f"{kind:34} {share * thread['ms'] / 1000:6.2f} s {100 * share:5.1f} %")
        for (of, name), n in names.most_common():
            if of == kind and show and n >= total * 0.002:
                print(f"      {100 * n / total:5.1f}  {name}")


if __name__ == "__main__":
    main()
