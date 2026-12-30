#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Why a page can be used later: the seconds of the page's script thread by cause, from what until_usable.py wrote.

Usage: causes.py SYMBOLS_SM SYMBOLS_BOA VISITS_DIR [--tsv FILE] [--steps yes] [--positions LIST] [--old FILE]
       causes.py SYMBOLS_SM SYMBOLS_BOA VISITS_DIR --under CAUSE [--engine ENGINE] [--positions LIST] [--old FILE]

A SYMBOLS file is `nm -n --defined-only PROGRAM | c++filt`. The page's thread is the script thread that ran the
most until the page could be used. Its time from the start to that moment is split up: each sample goes to one
cause, by the innermost frame that says whose work it is, and the rest is waiting. Waiting is split by whether
the thread was ready and had no processor, another thread of the browser was busy, or nothing was.

Prints, for each site, the mean of its visits for each cause and engine; then the causes by the seconds that
Boa takes more, over all sites. --steps divides some causes further, on Boa. --under prints the functions that a
cause consists of, by the engine's entry (the opcode or the built-in) and by own time. SpiderMonkey's built-ins are
mostly scripts or machine code themselves, so all but the named ones are in "running scripts" there. An engine that
is not `boa` is read as SpiderMonkey; with --old, the symbols of an earlier Boa, `old` is read as Boa too. The
figures name no site but by its position; what --under prints may.
"""

import bisect
import collections
import gzip
import json
import re
import statistics
import sys
from pathlib import Path

HASH = re.compile(r"\[[0-9a-f]{12,16}\]")
RUST_JS = re.compile(r"\bjs\[[0-9a-f]{12,16}\]")  # the Rust crate `js`, not SpiderMonkey's namespace
CAUSES = [
    "reading scripts", "running scripts", "collections", "regular expressions", "text functions", "JSON", "sorting",
    "other built-ins", "machine code made", "DOM and bindings", "style and layout", "HTML parser",
    "the driver's questions", "other", "ready, no processor", "waiting, another thread busy", "waiting, nothing busy",
]  # fmt: skip

DRIVER = re.compile(r"handle_webdriver_msg|webdriver_handlers")
STYLE = re.compile(
    r"\bstyle::|selectors::|stylo|cssparser|\blayout::|taffy|parley|\bfonts::|harfbuzz|\bhb_|icu_segmenter|webrender_api|paint_api|\bOT::"
)
HTML = re.compile(r"html5ever|xml5ever|markup5ever|tendril|servoparser")
DOM = re.compile(
    r"\bscript::|script_bindings|preck_js|rustjs::|js_stand_in|mozjs|codegen::|encoding_rs|\burl::|ipc_channel|postcard|bincode"
)

BOA_COLLECTOR = re.compile(
    r"<boa_gc::Collector>|trace_non_roots|boa_gc::collect|as boa_gc::trace::Trace>|run_finalizer|BoaGc>::(?!alloc)"
)
BOA_READING = re.compile(
    r"boa_parser|boa_ast|boa_interner|bytecompiler|ByteCompiler|scope_analyzer|<boa_engine::script::Script>::(parse|codeblock)|SourceTextModule>::parse"
)
BOA_BUILTINS = [
    ("regular expressions", re.compile(r"\bregress::|builtins::regexp")),
    ("text functions", re.compile(r"^<?boa_engine::builtins::string::(?!string_iterator)")),
    ("JSON", re.compile(r"^<?boa_engine::builtins::json")),
    ("sorting", re.compile(r"merge_sort|sort_indexed|compare_array_elements|::sort\b")),
]
# A script's call of a native function: what lies below it and is none of the browser's is a built-in.
BOA_NATIVE = re.compile(r"native_function::native_function_(call|construct)")
BOA_RUN = re.compile(r"^<boa_engine::context::Context>::run\b")
BOA_ENGINE = re.compile(r"\bboa_|thin_vec")

SM_COLLECTOR = re.compile(
    r"\bjs::gc::(?!.*(alloc|Alloc|refillFree))|GCMarker|js::Nursery::(?!alloc)|TenuringTracer|js::GCRuntime|MarkingTracer|SweepingTracer"
)
SM_READING = re.compile(r"js::frontend::|NameResolver|FoldVisitor|js::DelazifyCanonical|ParserAtom")
SM_CODE = re.compile(
    r"js::jit::(.*(Compil|Codegen|CodeGenerator|MacroAssembler|Linker|Ion|MIR|LIR|WarpBuilder|WarpOracle|Lowering|BacktrackingAllocator|Assembler|CacheIR|AttachBaseline))"
)
SM_BUILTINS = [
    ("regular expressions", re.compile(r"irregexp|v8::internal|[Rr]eg[Ee]xp")),
    ("JSON", re.compile(r"JSON|js::Stringify")),
    ("sorting", re.compile(r"MergeSort|array_sort|ArraySort")),
    (
        "text functions",
        re.compile(r"\bjs::(str_|Str|String(Replace|Split|IndexOf|ToLower|ToUpper))|\bstr_\w+\(JSContext"),
    ),
]
# Where a script runs: beyond such a frame lies who called the script. Machine code has no table to unwind it,
# so a stack mostly ends there.
SM_RUN = re.compile(
    r"^js::(Interpret|RunScript|InternalCallOrConstruct|jit::(EnterJit|MaybeEnterJit|InvokeFromInterpreterStub|InterpretResume|Do\w+Fallback))\("
)
SM_ENGINE = re.compile(r"(^|[^\w])(js|JS|mozilla)::|JSContext|JSObject|JSScript|JSFunction|JSString")


class Symbols:
    def __init__(self, path: str) -> None:
        self.at, self.names = [], []
        with open(path, encoding="utf-8", errors="replace") as handle:
            for line in handle:
                address, kind, name = line.rstrip("\n").split(" ", 2)
                if kind in "tTwWiu":
                    self.at.append(int(address, 16))
                    self.names.append(HASH.sub("", RUST_JS.sub("rustjs", name)))

    def name(self, address: int) -> str:
        return self.names[bisect.bisect_right(self.at, address) - 1]


def of_boa(names: list[str]) -> tuple[str, str]:
    """The cause of a sample on Boa, and the frame that says so. `names` begins with the innermost."""
    engine = None
    for i, name in enumerate(names):
        if i and BOA_NATIVE.search(name) and "builtins::function::" not in names[i - 1]:
            return "other built-ins", names[i - 1]
        if BOA_RUN.search(name):
            # The collector and the parser may have been called from the loop: they were looked for on the way.
            return "running scripts", names[i - 1] if i else "(the loop)"
        if BOA_COLLECTOR.search(name):
            return "collections", name
        if BOA_READING.search(name):
            return "reading scripts", name
        if STYLE.search(name) and "boa_" not in name:
            return "style and layout", name
        if HTML.search(name):
            return "HTML parser", name
        for cause, pattern in BOA_BUILTINS:
            if pattern.search(name) and not DOM.search(name):
                return cause, name
        if DOM.search(name):
            return "DOM and bindings", name
        if engine is None and BOA_ENGINE.search(name):
            engine = name
    return ("running scripts", engine) if engine else ("other", names[0] if names else "?")


BOA_LEXER = re.compile(r"BufferedLexer<.*>::(fill|next|look)|boa_parser::lexer::Lexer<")
BOA_STEPS = [  # what the engine does for a running script: the first that fits
    ("a property is added", re.compile(r"add_at_once|insert_property_transition|is_new_and_allowed")),
    ("a read by name that no cache answers", re.compile(r"GetPropertyByName>::not_cached|property::get_by_name::")),
    ("a write by name, the rest", re.compile(r"set::property::set_by_name")),
    ("a read or write by key, the long way", re.compile(r"SetPropertyByValue>::slow|get_by_value_slow")),
    ("instanceof", re.compile(r"handle_instance_of")),
    ("calls and returns", re.compile(r"opcode::handle_(call|new|return)|function::function_(call|construct)")),
]


def step_of_boa(cause: str, names: list[str]) -> str:
    """A finer division of some causes on Boa, for --steps."""
    below = names[: next((i for i, name in enumerate(names) if BOA_RUN.search(name)), len(names))]
    if cause == "collections":
        full = any(name == "<boa_gc::Collector>::collect" for name in names)
        return "collections: " + ("full" if full else "young")
    if cause == "reading scripts":
        if any("boa_parser::check" in name for name in below):
            return "reading: the check"
        if any("scope_analyzer" in name for name in below):
            return "reading: the scopes"
        if any("boa_parser::" in name for name in below):
            tokens = any(BOA_LEXER.search(name) for name in below)
            return "reading: the parser, " + ("its tokens" if tokens else "the tree")
        return "reading: compiling and the rest"
    if cause in ("running scripts", "other built-ins"):
        for step, pattern in BOA_STEPS:
            if cause == "other built-ins" and step == "calls and returns":
                return "running: the other built-ins themselves"
            if any(pattern.search(name) for name in below):
                return "running: " + step
        return "running: " + ("the other opcodes" if below else "the loop itself")
    return cause


def of_sm(names: list[str]) -> tuple[str, str]:
    if not names:
        return "running scripts", "(machine code)"
    engine = None
    for name in names:
        rust = "<" in name[:1] or DOM.search(name) or STYLE.search(name)
        if not rust or SM_ENGINE.search(name):
            if SM_COLLECTOR.search(name):
                return "collections", name
            if SM_READING.search(name):
                return "reading scripts", name
            for cause, pattern in SM_BUILTINS:
                if pattern.search(name) and "script::" not in name:
                    return cause, name
            if SM_RUN.search(name):
                return "running scripts", engine or name
            if SM_CODE.search(name):
                return "machine code made", name
        if STYLE.search(name):
            return "style and layout", name
        if HTML.search(name):
            return "HTML parser", name
        if DOM.search(name):
            return "DOM and bindings", name
        if engine is None and SM_ENGINE.search(name):
            engine = name
    return ("running scripts", engine) if engine else ("other", names[0])


class Visit:
    def __init__(self, path: Path, symbols: Symbols, boa: bool) -> None:
        with gzip.open(path, "rt") as handle:
            data = json.load(handle)
        self.position, self.engine, self.usable = data["position"], data["engine"], data["times"]["usable"]
        if self.usable is None:
            return
        main = {i for i, name in enumerate(data["modules"]) if "servoshell" in name}
        before = [s for s in data["samples"] if 0 <= s[0] <= self.usable]
        ran = collections.Counter(s[1] for s in before)
        self.thread = ran.most_common(1)[0][0]
        self.others = (len(before) - ran[self.thread]) / data["hz"]  # script threads of other pages: frames, workers
        self.causes, self.steps = collections.Counter(), collections.Counter()
        self.names = collections.defaultdict(collections.Counter)
        stamps = []
        cause_of = of_boa if boa else of_sm
        for stamp, tid, _kernel, frames in before:
            if tid != self.thread:
                continue
            stamps.append(stamp)
            names = [
                symbols.name(a - (1 if i else 0)) if m in main else "lib " + data["modules"][m].rsplit("/", 1)[-1]
                for i, (m, a) in enumerate(frames)
            ]
            if any(DRIVER.search(name) for name in names):
                cause, entry = "the driver's questions", names[0]
            else:
                cause, entry = cause_of(names)
            self.causes[cause] += 1 / data["hz"]
            if boa:
                self.steps[step_of_boa(cause, names)] += 1 / data["hz"]
            self.names[cause][entry, names[0] if names else "?"] += 1 / data["hz"]
        self.waiting(data, stamps)

    def waiting(self, data: dict, stamps: list[float]) -> None:
        """Splits what is not computing, step by step of the series (a quarter of a second)."""
        rest = max(0.0, self.usable - sum(self.causes.values()))
        ready = busy = idle = 0.0
        last = None
        for at, threads in data["series"]:
            if last and 0 < at and last[0] < self.usable:
                share = (min(at, self.usable) - max(last[0], 0)) / (at - last[0])
                own = other = waited = 0.0
                for key, (_name, ran, late) in threads.items():
                    _, ran_before, late_before = last[1].get(key, (None, 0, 0))
                    if key.endswith(f"/{self.thread}"):
                        own, waited = (ran - ran_before) / 1000, (late - late_before) / 1000
                    else:
                        other = max(other, (ran - ran_before) / 1000)
                gap = max(0.0, at - last[0] - own - waited)
                ready += share * waited
                worked = min(gap, other) if other > 0.2 * (at - last[0]) else 0.0
                busy += share * worked
                idle += share * (gap - worked)
            last = (at, threads)
        total = ready + busy + idle or 1.0
        for cause, value in zip(CAUSES[-3:], (ready, busy, idle)):
            self.causes[cause] = rest * value / total


def main() -> None:
    args = sys.argv[1:]
    options = {"--tsv": "", "--steps": "", "--under": "", "--positions": "", "--engine": "boa", "--old": ""}
    for flag in options:
        if flag in args:
            index = args.index(flag)
            options[flag] = args[index + 1]
            del args[index : index + 2]
    symbols = {"sm": Symbols(args[0]), "boa": Symbols(args[1])}
    if options["--old"]:
        symbols["old"] = Symbols(options["--old"])
    wanted = {int(p) for p in options["--positions"].split(",") if p}
    visits: dict = collections.defaultdict(list)
    for path in sorted(Path(args[2]).glob("*.json.gz")):
        position, engine = path.name.split("-")[:2]
        if wanted and int(position) not in wanted:
            continue
        boa = engine != "sm" and engine in symbols
        visits[int(position), engine].append(Visit(path, symbols[engine if boa else "sm"], boa))
    if options["--under"]:
        entries, own = collections.Counter(), collections.Counter()
        for (_, engine), found in visits.items():
            if engine != options["--engine"]:
                continue
            for visit in found:
                if visit.usable is not None:
                    for (entry, leaf), value in visit.names[options["--under"]].items():
                        entries[entry] += value / len(found)
                        own[leaf] += value / len(found)
        for title, counts in (("entry", entries), ("own time", own)):
            print(f"{title}: seconds over all sites, mean of the visits")
            for name, value in counts.most_common(45):
                print(f"{value:7.2f}  {name[:200]}")
        return
    by: dict = {}
    for (position, engine), found in sorted(visits.items()):
        good = [v for v in found if v.usable is not None]
        if not good:
            print(position, engine, "never usable")
            continue
        # Means, not medians: only they add up, over the causes as well as over the sites.
        by[position, engine] = {c: statistics.mean(v.causes[c] for v in good) for c in CAUSES}
        by[position, engine]["usable"] = statistics.mean(v.usable for v in good)
        by[position, engine]["other script threads"] = statistics.mean(v.others for v in good)
    positions = sorted({position for position, _ in by})
    others = sorted({engine for _, engine in by} - {"boa"}, key=lambda engine: (engine != "sm", engine))
    for engine in [*others, "boa"]:
        print(f"\n{engine}: seconds until usable, mean of the visits")
        print("".ljust(30) + "".join(f"{p:>6}" for p in positions) + "     all")
        for cause in ["usable", *CAUSES, "other script threads"]:
            values = [by[p, engine][cause] if (p, engine) in by else 0.0 for p in positions]
            print(cause.ljust(30) + "".join(f"{v:6.1f}" for v in values) + f"{sum(values):8.1f}")
    for engine in others:
        print(
            f"\nBoa takes more than {engine}, over all sites: seconds, share of the difference, sites with over 0.5 s"
        )
        both = [p for p in positions if (p, engine) in by and (p, "boa") in by]
        whole = sum(by[p, "boa"]["usable"] - by[p, engine]["usable"] for p in both)
        more = {c: [by[p, "boa"][c] - by[p, engine][c] for p in both] for c in CAUSES}
        whole = whole or float("nan")  # visits of one length (window.py) have no difference to share out
        for cause, values in sorted(more.items(), key=lambda item: -sum(item[1])):
            print(f"{cause:30} {sum(values):7.1f} {100 * sum(values) / whole:6.1f} %  {sum(v > 0.5 for v in values)}")
        print(f"{'all':30} {whole:7.1f}")
    for boa in ("boa", "old") if options["--steps"] else ():
        steps = collections.defaultdict(dict)
        for (position, engine), found in visits.items():
            good = [v for v in found if v.usable is not None]
            for step in {step for v in good if engine == boa for step in v.steps}:
                steps[step][position] = statistics.mean(v.steps[step] for v in good)
        if not steps:
            continue
        print(f"\nThe steps on Boa ({boa}): seconds over all sites, and the sites with the most")
        for step, sites in sorted(steps.items(), key=lambda item: -sum(item[1].values())):
            most = sorted(sites.items(), key=lambda item: -item[1])[:5]
            print(f"{step:52} {sum(sites.values()):6.1f}  " + ", ".join(f"{p}: {v:.1f}" for p, v in most))
    if options["--tsv"]:
        with open(options["--tsv"], "w", encoding="utf-8") as handle:
            handle.write("position\tengine\tround\tusable\tother_script_threads\t" + "\t".join(CAUSES) + "\n")
            for (position, engine), found in sorted(visits.items()):
                for number, v in enumerate(found, 1):
                    values = [] if v.usable is None else [f"{v.others:.2f}", *(f"{v.causes[c]:.2f}" for c in CAUSES)]
                    handle.write("\t".join([str(position), engine, str(number), str(v.usable or "-"), *values]) + "\n")


if __name__ == "__main__":
    main()
