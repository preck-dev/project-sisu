#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Adds up what pages.py wrote.

Usage: report.py SYMBOLS FILE.json.gz... [--own N] [--all N] [--phase load|use] [--under TEXT] [--callers TEXT]
                 [--callees TEXT] [--not TEXT]

SYMBOLS is `nm -n --defined-only PROGRAM | c++filt`. Prints the milliseconds of each site by kind of work
(each sample counts for the innermost frame that is of a kind), then the functions by their own time and
with everything they call.
"""

import bisect
import gzip
import json
import re
import sys
from collections import Counter

HASH = re.compile(r"\[[0-9a-f]{12,16}\]")
KINDS = [
    ("collector", r"boa_gc::|::Collector|BoaGc|trace_roots|::trace_non_roots|as boa_gc::trace::Trace>"),
    ("parse", r"boa_parser::|<boa_parser|boa_interner|boa_engine::script::Script>::parse|module::source::SourceTextModule>::parse"),
    ("scopes", r"scope_analyzer|boa_ast::scope|boa_ast::"),
    ("compile", r"bytecompiler|ByteCompiler"),
    ("regexp", r"regress::|builtins::regexp"),
    ("style", r"style::|selectors::|<style|stylo|cssparser"),
    ("layout", r"layout::|<layout|taffy|parley|fonts::|harfbuzz|hb_|icu_segmenter|webrender_api|paint_api|FT_|OT::|rayon"),
    ("html parser", r"html5ever|xml5ever|markup5ever|tendril|servo_tokenizer|dom::servoparser"),
    ("Boa's built-ins", r"boa_engine::builtins"),
    ("interpreter", r"boa_engine::vm|boa_engine::context|boa_engine::object|boa_engine::property|boa_engine::value|boa_engine::environments|boa_engine::|boa_string|<boa_"),
    ("bindings", r"script_bindings|preck_js|js::|mozjs|codegen::|DomTypeHolder|js_stand_in"),
    ("DOM", r"script::|<script|servo_script|xpath|encoding_rs|url::"),
    ("messages", r"ipc_channel|bincode|postcard|crossbeam|serde|servo_base::generic_channel"),
]  # fmt: skip
KINDS = [(name, re.compile(pattern)) for name, pattern in KINDS]


class Symbols:
    def __init__(self, path: str) -> None:
        self.at, self.names = [], []
        with open(path, encoding="utf-8", errors="replace") as handle:
            for line in handle:
                address, kind, name = line.rstrip("\n").split(" ", 2)
                if kind in "tTwWiu":
                    self.at.append(int(address, 16))
                    self.names.append(HASH.sub("", name))
        self.kinds: dict[str, str | None] = {}

    def name(self, address: int) -> str:
        return self.names[bisect.bisect_right(self.at, address) - 1]

    def kind(self, name: str) -> str | None:
        if name not in self.kinds:
            self.kinds[name] = next((kind for kind, pattern in KINDS if pattern.search(name)), None)
        return self.kinds[name]


def main() -> None:
    args = sys.argv[1:]
    options = {"--own": "25", "--all": "0", "--phase": "", "--under": "", "--callers": "", "--callees": "", "--not": ""}
    for flag in options:
        if flag in args:
            index = args.index(flag)
            options[flag] = args[index + 1]
            del args[index : index + 2]
    symbols = Symbols(args[0])
    table: dict[str, Counter] = {}
    own: dict[str, Counter] = {}
    everything: dict[str, Counter] = {}
    callers: Counter = Counter()
    callees: Counter = Counter()
    for path in args[1:]:
        with gzip.open(path, "rt") as handle:
            data = json.load(handle)
        site = str(data["position"])
        weight = 1000 / data["hz"]
        steps = data["steps"]
        tools = [(a, b) for name, a, b in steps if name == "tool"]
        load = next(((a, b) for name, a, b in steps if name == "load"), None)
        main_module = next(i for i, name in enumerate(data["modules"]) if "servoshell" in name or "pjm" in name)
        kinds = table.setdefault(site, Counter())
        mine = own.setdefault(site, Counter())
        whole = everything.setdefault(site, Counter())
        for stamp, _tid, kernel, frames in data["samples"]:
            if any(a <= stamp <= b for a, b in tools):
                kinds["(the driver's own)"] += weight
                continue
            phase = "load" if load and load[0] <= stamp <= load[1] else "before" if load and stamp < load[0] else "use"
            if phase == "before":
                continue
            kinds["= " + phase] += weight
            if options["--phase"] and phase != options["--phase"]:
                continue
            names = []
            for module, address in frames:
                if module == main_module:
                    names.append(symbols.name(address - (1 if names else 0)))
                else:
                    names.append(data["modules"][module].rsplit("/", 1)[-1])
            if options["--under"] and not any(re.search(options["--under"], name) for name in names):
                continue
            if options["--not"] and any(re.search(options["--not"], name) for name in names):
                continue
            kind = next((kind for name in names if (kind := symbols.kind(name))), "other")
            kinds[kind] += weight
            if len(names) < 3 or not any("thread" in n or "main" in n or "start" in n for n in names[-6:]):
                kinds["~ cut stack"] += weight
            mine[("[kernel] " if kernel else "") + (names[0] if names else "?")] += weight
            for name in set(names):
                whole[name] += weight
            if options["--callers"]:
                for at, name in enumerate(names):
                    if re.search(options["--callers"], name):
                        callers[" < ".join(n[:110] for n in names[at + 1 : at + 4])] += weight
                        break
            if options["--callees"]:
                for at in range(len(names) - 1, -1, -1):
                    if re.search(options["--callees"], names[at]):
                        callees[names[at - 1] if at else "(itself)"] += weight
                        break
    sites = list(table)
    rows = sorted({kind for counts in table.values() for kind in counts},
                  key=lambda kind: (kind[0] in "=~(", -sum(c[kind] for c in table.values())))  # fmt: skip
    print("ms".ljust(22) + "".join(site.rjust(8) for site in sites) + "     all  mean%")
    totals = {site: sum(v for k, v in table[site].items() if k[0] not in "=~(") for site in sites}
    for kind in rows:
        values = [table[site][kind] for site in sites]
        mean = sum(v / totals[s] if totals[s] else 0 for v, s in zip(values, sites)) / len(sites) * 100
        print(kind.ljust(22) + "".join(f"{value:8.0f}" for value in values) + f"{sum(values):8.0f} {mean:5.1f}")
    print("total".ljust(22) + "".join(f"{totals[site]:8.0f}" for site in sites) + f"{sum(totals.values()):8.0f}")
    grand = sum(totals.values()) or 1

    def show(title: str, counts: dict[str, Counter], limit: int) -> None:
        added: Counter = Counter()
        share: Counter = Counter()
        for site, counter in counts.items():
            for name, value in counter.items():
                added[name] += value
                share[name] += value / (totals[site] or 1) / len(sites) * 100
        print(f"\n{title}: ms, % of all, mean % of the sites")
        for name, value in added.most_common(limit):
            print(f"{value:8.0f} {value / grand * 100:5.1f} {share[name]:5.1f}  {name[:190]}")

    if int(options["--own"]):
        show("own time", own, int(options["--own"]))
    if int(options["--all"]):
        show("with what it calls", everything, int(options["--all"]))
    for title, counter in (("callers", callers), ("callees", callees)):
        if counter:
            print(f"\n{title}")
            for name, value in counter.most_common(25):
                print(f"{value:8.0f} {value / grand * 100:5.1f}  {name[:330]}")


if __name__ == "__main__":
    main()
