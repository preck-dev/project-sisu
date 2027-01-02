#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Counts what `visit.py` wrote down, over the sites (issue #2704).

Usage: count.py OUT_DIR [--verdicts FILE] [--least N] [--since NAME:POSITION,...]

Prints tables in Markdown that name sites by their position only. Nothing of a page gets into them: of
a name only what Firefox's own list has, of a message only the words of the two engines, of a CSS value
only its shape. "Makers" counts the sites of one maker in several countries once. "Held up" are the
sites with a verdict of `not loaded`, `nothing`, `unusable` or `part`. `--verdicts` reads lines
`position<TAB>verdict` that were written after looking at the pictures (`verdicts.tsv`); without one
the verdict is the one that `judge` takes from the figures. `--least` leaves out what fewer sites have (2).
`--since NAME:POSITION,...` counts a name only from a position on, where the visits before say nothing about it.

`python3 count.py --self-test` tries the parts that keep names of pages out.
"""

import collections
import csv
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import css  # noqa: E402

REFUSES = re.compile(
    r"captcha|are you (a )?(human|robot)|(not|you'?re|you are) a (ro)?bot|verify(ing)? (that )?you|unusual traffic|access denied"
    r"|access to this page|request (is |was |has been )?blocked|you have been blocked|pardon our interruption|checking your browser"
    r"|just a moment|security (check|verification)|403 forbidden|attention required|press (and|&) hold|request could not be satisfied"
    r"|automated (access|requests)|robot check|human verification|access is temporarily restricted|unsupported client",
    re.IGNORECASE,
)
HUMAN_CHECK = re.compile(r"captcha|/challenge|turnstile|arkoselabs|perimeterx|datadome", re.IGNORECASE)
# The words of both engines' own messages. Every other word of a message is left out.
WORDS = set(
    """a accepted access accessed already an and any argument arguments array as assignment at bad be because been before
    bigint binding boolean by call callable called can cannot cant class const constructor convert converted could
    create cross cyclic data date declaration declared deep defined deleted denied depth descriptor does enough error
    exceeded expected expression extensible failed fetch for format formatted from function get getter global has have
    identifier implement import in initialization initialized initializer instance instanceof integer interface into
    invalid invoked is it iterable iterator json key length lexical limit load match maximum may method missing
    module more must name native new no non not null number object of on only operation operator options or origin
    out parse permission permitted primitive private promise properties property prototype provided proxy range read
    readonly recursion recursive redeclaration redefine reference regexp regular rejected rejection required reached
    requires resolve result return script security set setter size specifier stack static strict string super
    supported symbol syntax target that the this throw time to token too type unable uncaught undefined unexpected
    unhandled unterminated unknown use used valid value values variable was when with without writable wrong
    typeerror referenceerror rangeerror syntaxerror evalerror urierror aggregateerror domexception securityerror
    notsupportederror invalidstateerror notfounderror aborterror networkerror dataerror quotaexceedederror
    notallowederror datacloneerror hierarchyrequesterror invalidaccesserror minified see visit full react
    right-hand left-hand side should got stamps negative much character relative base loop completed undelivered
    notifications compatible domain loaded""".split()
)
STYLE = {"CSSStyleProperties": "CSSStyleDeclaration", "CSS2Properties": "CSSStyleDeclaration"}
# The kinds of canvas; a word that is none of them may be a page's own.
CONTEXTS = r"2d|bitmaprenderer|webgpu|(experimental-|moz-|webkit-)?(webgl2?|3d)"
PARTS = ("front", "back")
SITES_CSV = Path(__file__).resolve().parent.parent / "compatibility-target-sites.csv"


class Names:
    """Which missing name a question was about."""

    def __init__(self, surface: dict) -> None:
        self.missing = surface["missing"]
        other = surface["other"]
        self.parent = {
            STYLE.get(k, k): STYLE.get(v, v) for k, v in other["parent"].items() if STYLE.get(k, k) != STYLE.get(v, v)
        }
        self.globals = set(self.missing["globals"])
        self.owners: dict[str, list[str]] = {}
        for owner, names in self.missing["proto"].items():
            for name in names:
                self.owners.setdefault(name, []).append(owner)
        known = [*other["globals"], *surface["ours"]["globals"], *other["proto"], *other["stat"]]
        for group in (other["proto"], other["stat"], surface["ours"]["proto"]):
            known += [name for names in group.values() for name in names]
        self.known = {word for name in known for word in name.split(".")}
        self.properties = {
            n for n in other["proto"].get("CSSStyleProperties", other["proto"].get("CSS2Properties", []))
        }

    def asked(self, kind: str, what: str, name: str) -> str | None:
        if kind == "has":
            return name if name in self.globals else self.owner(name)
        if what.startswith("static "):
            place = what[7:]
            while place:
                if name in self.missing["stat"].get(place, ()):
                    return f"{place}.{name} (static)"
                place = self.parent.get(place)
            return None
        if what in ("Window", "EventTarget", "global") and name in self.globals:
            return name
        place = STYLE.get(what, what)
        if place not in self.parent and place not in self.missing["proto"]:
            return None if what in ("Object", "Function") else self.owner(name)
        while place:
            if name in self.missing["proto"].get(place, ()):
                return f"{place}.{name}"
            place = self.parent.get(place)
        return None

    def owner(self, name: str) -> str | None:
        owners = self.owners.get(name)
        return f"{'/'.join(sorted(owners)[:2])}.{name}" if owners else None


def message(text: str, known: set[str]) -> str:
    """An error's text with the words of the engines and of the web platform only."""
    text = re.sub(r"(https?|blob|data|wss?|file):\S+", "<url>", text[:300])
    text = re.sub(
        r"\"[^\"]*\"|'[^']*'|`[^`]*`|“[^”]*”", lambda m: m.group() if m.group()[1:-1] in known else "<text>", text
    )
    text = re.sub(r"[^\x20-\x7e]+", "?", text)

    def word(match: re.Match) -> str:
        found = match.group()
        return found if found.lower() in WORDS or found in known or found in ("text", "url") else "~"

    text = re.sub(r"[A-Za-z_$][\w$]*(-[\w$]+)*", word, text)
    text = re.sub(r"\b\d+\b", "N", text)
    return re.sub(r"~(\W{0,2}~)+", "~", text)[:140].strip()


def errors(log: str, which: str) -> list[str]:
    if which == "other":
        return re.findall(r"^JavaScript error: .*?, line \d+: (.*)$", log, re.MULTILINE)
    return re.findall(r"^Error at .*?:\d+:\d+ (.*)$", log, re.MULTILINE)


def sort_of(said: str) -> str:
    """One word for an error that the two engines tell in different words, and else the message."""
    for sort, pattern in (
        (
            "nothing there",
            r"can't access property|cannot convert '?null|cannot convert <text> or 'undefined'| is (null|undefined)$",
        ),
        ("no function", r"is not a (function|constructor)|not a callable function|not a constructor"),
        ("declared twice", r"redeclaration of"),
        ("not defined", r"is not defined$"),
    ):
        if re.search(pattern, said):
            return sort
    return re.sub(r"^(uncaught exception: )?(\w*Error: )?", "", said)


def segment(data: bytes, notes: dict, part: str) -> str:
    here = notes.get(part)
    if not here:
        return ""
    end = (notes.get("back") or {}).get("log") if part == "front" else None
    return data[here["log"] : end].decode("utf-8", errors="replace")


def refuses(view: dict | None) -> bool:
    if not view:
        return False
    if view["text"] < 2500 and REFUSES.search(view["title"] + " " + view["start"]):
        return True
    return view["text"] < 400 and any(HUMAN_CHECK.search(address) for address in view["frameAddresses"])


def judge(other: dict | None, ours: dict | None) -> tuple[str, float | None]:
    """What a person sees of a page in ours, against Firefox, and the share of Firefox's words that is there."""
    if refuses(ours) or refuses(other):
        who = "both" if refuses(ours) and refuses(other) else "ours" if refuses(ours) else "Firefox"
        return f"refused ({who})", None
    if not other or len(other["words"]) < 5:
        return "no comparison", None
    if not ours:
        return "nothing", 0.0
    if ours["start"].startswith("Could not load the requested page"):
        return "not loaded", 0.0
    words = set(other["words"])
    share = len(words & set(ours["words"])) / len(words)
    pictures = not other["images"]["loaded"] or ours["images"]["loaded"] >= other["images"]["loaded"] / 2
    return ("nothing" if share < 0.15 else "part" if share < 0.6 or not pictures else "same"), share


def read(out: Path, names: Names) -> dict[int, dict]:
    sites = {}
    for folder in sorted((out / "sites").iterdir()):
        if not (folder / "done").exists():
            continue
        site: dict = {
            "asked": {},
            "css": {},
            "errors": {},
            "before": collections.Counter(),
            "verdict": {},
            "failed": {},
        }
        views: dict = {}
        for which in ("other", "ours", "probed"):
            notes = json.loads((folder / f"{which}.json").read_text(encoding="utf-8"))
            log = folder / f"{which}.log"
            data = log.read_bytes() if log.exists() else b""
            site["failed"][which] = [name for name, said in notes["steps"].items() if said != "ok"]
            for part in PARTS:
                views[which, part] = (notes.get(part) or {}).get("view")
                # What Firefox shows then is its own page on the fault.
                if which == "other" and f"{part} load" in site["failed"][which]:
                    views[which, part] = None
                text = segment(data, notes, part)
                site["errors"][which, part] = collections.Counter(message(e, names.known) for e in errors(text, which))
                if which != "probed":
                    continue
                site["css"][part] = (notes.get(part) or {}).get("css") or {}
                last = None
                for line in text.splitlines():
                    if line.startswith("PROBE2704\t"):
                        _, where, kind, what, name = (line.split("\t", 4) + [""] * 5)[:5]
                        key = f"call {what}\t{name}" if kind == "call" else names.asked(kind, what, name)
                        if key:
                            site["asked"].setdefault(key, set()).add(where)
                            last = key if kind != "call" else last
                    elif line.startswith("Error at ") and last:
                        said = errors(line, "ours")
                        if said:
                            site["before"][message(said[0], names.known), last] += 1
        for part in PARTS:
            site["verdict"][part] = judge(views["other", part], views["ours", part])
        site["views"] = views
        sites[int(folder.name)] = site
    return sites


ORDER = ("not loaded", "nothing", "part", "same", "no comparison")


def worst(site: dict) -> str:
    """The verdict on a site: the front page's, or the worse one of the page behind it."""
    front, back = (site["verdict"][part][0] for part in PARTS)
    if front.startswith("refused") or back.startswith("refused") and front == "no comparison":
        return front if front.startswith("refused") else back
    known = [v for v in (front, back) if v in ORDER]
    return min(known, key=ORDER.index)


def maker(address: str) -> str:
    """Whose site it is, by the name without its country: many countries' sites of one maker are one page."""
    labels = address.split(".")[:-1]
    return labels[-2] if len(labels) > 1 and labels[-1] in ("co", "com") else labels[-1]


def makers() -> dict[int, str]:
    with open(SITES_CSV, newline="", encoding="utf-8") as handle:
        return {int(row["position"]): maker(row["site"]) for row in csv.DictReader(handle)}


def table(title: str, rows: dict[str, set[int]], held: set[int], least: int, extra: dict | None = None) -> None:
    whose = makers()
    print(f"\n## {title}\n")
    print("| What | Sites | Makers | Held up | Positions |" + (" " + extra["title"] + " |" if extra else ""))
    print("| --- | ---: | ---: | ---: | --- |" + (" ---: |" if extra else ""))
    shown = 0
    for name, where in sorted(rows.items(), key=lambda item: (-len(item[1]), item[0])):
        if len(where) < least:
            continue
        shown += 1
        cell = name.replace("|", "\\|")
        different = len({whose[position] for position in where})
        line = f"| `{cell}` | {len(where)} | {different} | {len(where & held)} | {', '.join(map(str, sorted(where)))} |"
        print(line + (f" {len(extra['rows'].get(name, ()))} |" if extra else ""))
    print(f"\n{len(rows) - shown} more on fewer than {least} sites." if len(rows) > shown else "")


def call(key: str, names: Names) -> str | None:
    """A question with a value, such as `CSS.supports`, without what only its page knows."""
    what, _, said = key.partition("\t")
    try:
        args = json.loads(said)
    except ValueError:
        return None
    if what == "call CSS.supports" and len(args) == 2:
        known = args[0].strip().lower()
        return f"CSS.supports({known}: {css.shape(known, args[1])})" if known in names.properties else None
    text = args[0] if args else ""
    if what in ("call CSS.supports", "call matchMedia"):
        marks = (
            sorted({re.sub(r"\(.*", "()", p, flags=re.DOTALL) for p in css.pseudos(text)})
            if "selector(" in text
            else []
        )
        return f"{what[5:]}({' '.join(marks)})" if marks else condition(text, what[5:])
    kind = r"[\w/;=\"., *+-]*" if what == "call canPlayType" else CONTEXTS
    return f"{what[5:]}({text[:80]})" if re.fullmatch(kind, text) else None


def condition(text: str, name: str) -> str:
    """The names of the features of a media query or a condition, without their values."""
    return f"{name}({' '.join(sorted(set(re.findall(r'\(\s*([a-z-]+)', text.lower())))) or '...'})"


def report(out: Path, verdicts: dict[int, str], least: int, since: dict[str, int]) -> None:
    surface = json.loads((out / "surface.json").read_text(encoding="utf-8"))
    names = Names(surface)
    sites = read(out, names)
    only = json.loads((out / "css.json").read_text(encoding="utf-8"))
    seen = {position: verdicts.get(position) or worst(site) for position, site in sites.items()}
    held = {position for position, verdict in seen.items() if verdict in ("not loaded", "nothing", "unusable", "part")}
    refused = {position for position, verdict in seen.items() if verdict.startswith("refused")}
    print(
        f"{len(sites)} sites. "
        + ", ".join(f"{verdict}: {n}" for verdict, n in collections.Counter(seen.values()).most_common())
    )
    print(f"\nRefused sites are not counted below: {', '.join(map(str, sorted(refused)))}.")

    def gather(pick) -> dict[str, set[int]]:  # noqa: ANN001
        rows: dict[str, set[int]] = {}
        for position, site in sites.items():
            if position not in refused:
                for name in pick(site):
                    if name:
                        rows.setdefault(name, set()).add(position)
        return rows

    def asked(site: dict, where: set[str]) -> set[str]:
        return {name for name, places in site["asked"].items() if not name.startswith("call ") and places & where}

    tops = gather(lambda site: asked(site, {"top"}))
    for name, first in since.items():
        tops[name] = {position for position in tops.get(name, ()) if position >= first}
    table("Names that scripts of the page itself ask for", tops, held, least)
    frames = gather(lambda site: asked(site, {"frame"}) - asked(site, {"top"}))
    table("Names that only scripts in frames ask for", frames, held, least)
    table(
        "Questions answered with no",
        gather(lambda site: {call(k, names) for k in site["asked"] if k.startswith("call ")}),
        held,
        least,
    )

    taken = {tuple(pair) for pair in only["refused"]}
    whole = {name for name, value in taken if value in ("inherit", "initial", "unset", "revert")}

    def declared(site: dict, matched: int) -> set[str]:
        rows = set()
        for part in site["css"].values():
            for name, value, match, _ in part.get("refused", ()):
                if (name, value) in taken and match >= matched:
                    rows |= {name, f"{name}: {css.shape(name, value)}"}
        return rows

    first = {"title": "On the first screen", "rows": gather(lambda site: declared(site, 2))}
    print(f"\nProperties refused with a value that every property takes: {', '.join(sorted(whole)) or 'none'}.")
    everything = gather(lambda site: declared(site, 0))
    table(
        "CSS declarations that only Firefox takes, by property",
        {k: v for k, v in everything.items() if ": " not in k},
        held,
        least,
        first,
    )
    table("The same, by value", {k: v for k, v in everything.items() if ": " in k}, held, least + 1, first)
    for key, title in (
        ("pseudos", "Pseudo-classes and pseudo-elements"),
        ("media", "Media queries"),
        ("supports", "@supports"),
    ):
        lacks = set(only[key])

        def parts(site: dict, key: str = key, lacks: set[str] = lacks) -> set[str]:
            items = {item for part in site["css"].values() for item in part.get(key, ()) if item in lacks}
            if key == "pseudos":
                return {re.sub(r"\(.*", "()", item, flags=re.DOTALL) for item in items}
            return {condition(item, key) for item in items}

        table(f"{title} that only Firefox takes", gather(parts), held, least)
    rules = {tuple(rule)[0] for rule in only["at"]}
    table(
        "At-rules that only Firefox takes",
        gather(lambda s: {n for p in s["css"].values() for n, _ in p.get("at", ()) if n in rules}),
        held,
        1,
    )
    table(
        "At-rules in use",
        gather(lambda s: {n for p in s["css"].values() for n in p.get("uses", {}).get("at", ())}),
        held,
        least,
    )

    def lone(site: dict) -> set[str]:
        theirs = {sort_of(m) for part in PARTS for m in site["errors"]["other", part]}
        return {m for part in PARTS for m in site["errors"]["ours", part] if sort_of(m) not in theirs}

    table("Errors that only ours has", gather(lone), held, 1)
    table("The last missing name before an error (in the visit with the probe)",
          gather(lambda s: {f"{name} -> {said}" for (said, name) in s["before"]}), held, least)  # fmt: skip

    print("\n## The sites\n")
    print(
        "| Site | Verdict | Front | Words | Behind | Words | Text, Firefox and ours | Errors, Firefox and ours | Steps that failed in ours |"
    )
    print("| ---: | --- | --- | ---: | --- | ---: | --- | --- | --- |")
    for position, site in sites.items():
        cells = [str(position), seen[position]]
        for part in PARTS:
            verdict, share = site["verdict"][part]
            cells += [verdict, "" if share is None else f"{share:.0%}"]
        texts = [(site["views"][which, part] or {}).get("text", "-") for part in PARTS for which in ("other", "ours")]
        cells.append("{} / {}, {} / {}".format(*texts))
        counts = [sum(sum(site["errors"][which, part].values()) for part in PARTS) for which in ("other", "ours")]
        cells += ["{} / {}".format(*counts), ", ".join(site["failed"]["ours"])]
        print("| " + " | ".join(cells) + " |")


def self_test() -> None:
    known = {"indexedDB", "closest"}
    assert message("TypeError: acmeShop.cart is not a function", known) == "TypeError: ~ is not a function"
    assert message("ReferenceError: indexedDB is not defined", known) == "ReferenceError: indexedDB is not defined"
    assert "acme" not in message("Uncaught Error: 'acme' at https://acme.example/x.js failed for acme", known)
    assert message("cannot read 'closest' of Müller", known) == "cannot read 'closest' of ~"
    assert message("acme-page-error is not defined", known) == "~ is not defined"
    surface = {
        "ours": {"globals": ["Node"], "proto": {"Node": []}},
        "other": {"globals": ["Node", "indexedDB"], "stat": {}, "proto": {"Node": ["foo"], "HTMLElement": []},
                  "parent": {"HTMLDivElement": "HTMLElement", "HTMLElement": "Node", "Node": "EventTarget"}},
        "missing": {"globals": ["indexedDB"], "proto": {"Node": ["foo"]}, "stat": {"URL": ["parse"]}},
    }  # fmt: skip
    names = Names(surface)
    assert (
        names.asked("get", "HTMLDivElement", "foo") == "Node.foo"
        and names.asked("get", "Window", "indexedDB") == "indexedDB"
    )
    assert (
        names.asked("get", "HTMLDivElement", "indexedDB") is None
        and names.asked("has", "EventTarget", "foo") == "Node.foo"
    )
    assert names.asked("get", "static URL", "parse") == "URL.parse (static)"
    assert condition("(min-width: 100px) and (acme-x)", "media") == "media(acme-x min-width)"
    asks = [call(f'call getContext\t["{kind}"]', names) for kind in ("webgl2", "acme")]
    assert asks == ["getContext(webgl2)", None]
    view = {
        "title": "",
        "start": "Just a moment...",
        "text": 50,
        "frameAddresses": [],
        "words": ["just"],
        "images": {"loaded": 0},
    }
    assert judge(view, view)[0] == "refused (both)"
    page = {**view, "start": "News", "words": [f"w{i}" for i in range(10)]}
    assert (
        judge(page, page) == ("same", 1.0)
        and judge(page, None)[0] == "nothing"
        and judge(page, view)[0] == "refused (ours)"
    )
    assert judge(page, {**view, "start": "Could not load the requested page: x"}) == ("not loaded", 0.0)
    assert judge(None, page)[0] == "no comparison"
    same = [("TypeError: can't access property <text>, e is null", "cannot convert <text> or 'undefined' to object"),
            ("SyntaxError: redeclaration of let ~", "redeclaration of ~"), ("TypeError: ~ is not a function", "not a callable function"),
            ("ReferenceError: caches is not defined", "caches is not defined")]  # fmt: skip
    assert all(sort_of(theirs) == sort_of(ours) for theirs, ours in same)
    assert (
        sort_of("uncaught exception: SecurityError: This window")
        == "This window"
        != sort_of("TypeError: ~ is not a function")
    )
    assert [maker(a) for a in ("acme.com", "acme.co.uk", "acme.com.br", "news.acme.de")] == ["acme"] * 4
    print("count.py: the tests pass")


def main() -> None:
    args = sys.argv[1:]
    if args == ["--self-test"]:
        self_test()
        return
    options = {"--verdicts": "", "--least": "2", "--since": ""}
    for flag in options:
        if flag in args:
            index = args.index(flag)
            options[flag] = args[index + 1]
            del args[index : index + 2]
    if len(args) != 1:
        sys.exit(__doc__)
    verdicts = {}
    if options["--verdicts"]:
        for line in Path(options["--verdicts"]).read_text(encoding="utf-8").splitlines():
            position, _, verdict = line.partition("\t")
            verdicts[int(position)] = verdict.strip()
    since = {
        name: int(first) for name, _, first in (pair.partition(":") for pair in options["--since"].split(",") if pair)
    }
    report(Path(args[0]), verdicts, int(options["--least"]), since)


if __name__ == "__main__":
    main()
