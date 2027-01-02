#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Visits the target sites and writes down what their pages ask for and do not get (issue #2704).

Usage: visit.py OUT_DIR POSITIONS [--jobs N] [--pictures]
       visit.py OUT_DIR --self-test

POSITIONS are positions of `compatibility-target-sites.csv`, as in `1,2,7-12`. PRECK_HEADLESS and
SERVOSHELL name our programs, GECKODRIVER and FIREFOX the other browser (`site-looks/look.py`, which
this uses). Needs nothing but Python's own library.

First both browsers list every name that a page can reach (`surface.js`). What only Firefox has is
the list of missing names. Then each site is opened three times, its front page and one page behind
a link of it, the same one each time:

    other    Firefox
    ours     our browser as it is
    probed   our browser with `probe.js`, which says which missing names the scripts ask for. In this
             visit the page's style sheets are read as they were sent, and our engine is asked which
             of their declarations, selectors, media queries and at-rules it refuses

At the end Firefox is asked about everything that ours refused; only what Firefox takes is missing.

Writes below OUT_DIR, which is never committed (it holds other people's pages and addresses):

    surface.json                  the names of both browsers
    sites/<position>/<visit>.json and .log, with --pictures also <visit>-<front|back>.png
    css.json                      what ours refused, with Firefox's answer

Nobody signs in, nothing is pressed and nothing is sent. A page that asks whether a person is there
gets no answer. A site that was finished in OUT_DIR is not visited again. `count.py` counts.
"""

import concurrent.futures
import csv
import functools
import gzip
import http.server
import json
import os
import re
import shlex
import shutil
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request
import zlib
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "site-looks")]
import css  # noqa: E402
import look  # noqa: E402

SITES_CSV = HERE.parent / "compatibility-target-sites.csv"
VISITS = ("other", "ours", "probed")
SETTLE = 10.0  # seconds after the load event
# What the window switches on and `preck-headless` does not (`preck/shell/src/engine.rs`).
WINDOW = ("dom_permissions_enabled", "dom_notification_enabled", "dom_geolocation_enabled",
          "dom_async_clipboard_enabled", "dom_wakelock_enabled")  # fmt: skip
# Sites with photographs and films that nobody should have to look at: hidden in the pictures.
HIDDEN = {9, 11, 19, 30, 48}
MAX_SHEET = 4 * 1024 * 1024

# What a person could see and read now, in numbers, and the words of the first screen.
VIEW = (
    look.COMMON
    + r"""
const every = all(document, []);
const words = new Set(), unknown = new Set(), images = { seen: 0, loaded: 0 };
let controls = 0, frames = 0;
for (const e of every) {
  if (e instanceof HTMLUnknownElement) unknown.add(e.localName);
  if (!seen(e)) continue;
  if (e.matches('a[href], button, input, textarea, select, [role=button]')) controls++;
  if (e.localName === 'iframe') frames++;
  if (e.localName === 'img') { images.seen++; if (e.naturalWidth) images.loaded++; }
  if (words.size < 1500 && !/^(script|style|noscript)$/.test(e.localName))
    for (const n of e.childNodes)
      if (n.nodeType === 3) for (const w of n.data.toLowerCase().match(/[\p{L}\p{N}]{2,}/gu) || []) words.add(w);
}
return { url: location.href, title: document.title, ready: document.readyState, elements: every.length,
  text: document.body ? document.body.innerText.trim().length : 0, start: document.body ? document.body.innerText.trim().slice(0, 1500) : '',
  height: document.documentElement.scrollHeight, controls: controls, frames: frames, images: images, words: [...words], unknown: [...unknown],
  frameAddresses: every.filter(e => e.localName === 'iframe').map(e => e.src).slice(0, 30) };
"""
)

# The page's style sheets: addresses, and the texts that are in the page itself.
SHEETS = (
    look.COMMON
    + """
const every = all(document, []);
const store = window[Symbol.for('probe2704')];
return { links: every.filter(e => e.localName === 'link' && /stylesheet/i.test(e.rel) && e.href).map(e => e.href),
  texts: every.filter(e => e.localName === 'style').map(e => e.textContent), rules: store ? store.rules : null,
  attributes: every.filter(e => e.hasAttribute('style')).map(e => e.getAttribute('style')).slice(0, 4000) };
"""
)

REFUSED = """
return arguments[0].map(([name, value], i) => { try { return CSS.supports(name, value) ? -1 : i; } catch { return i; } }).filter(i => i >= 0);
"""
REFUSED_CONDITIONS = """
return arguments[0].map((text, i) => { try { return CSS.supports(text) ? -1 : i; } catch { return i; } }).filter(i => i >= 0);
"""
REFUSED_MEDIA = """
return arguments[0].map((text, i) => /not all/.test(matchMedia(text).media) && !/not all/.test(text) ? i : -1).filter(i => i >= 0);
"""
REFUSED_AT = """
return arguments[0].map(([name, text], i) => {
  const style = document.createElement('style');
  style.textContent = `@${name} ${text}` + (/^(import|charset|namespace|layer)$/.test(name) ? ';' : ' {}');
  document.head.append(style);
  const taken = style.sheet && style.sheet.cssRules.length;
  style.remove();
  return taken ? -1 : i;
}).filter(i => i >= 0);
"""
# 2: the selector matches something that can be seen on the first screen, 1: something, 0: nothing.
MATCHES = (
    look.COMMON
    + """
return arguments[0].map(s => { try {
  const found = [...document.querySelectorAll(s)];
  return found.some(seen) ? 2 : found.length ? 1 : 0; } catch { return 0; } });
"""
)


# As a script of the page: what WebDriver runs in Firefox has an `Object` of its own.
IN_THE_PAGE = """
const script = document.createElement('script');
script.textContent = 'document.documentElement.title = JSON.stringify((() => {' + arguments[0] + '})());';
document.head.append(script);
return JSON.parse(document.documentElement.title);
"""


class Browser(look.Browser):
    """A browser that is not asked any more once it has stopped answering."""

    silent = 0

    def script(self, script: str, *args: Any) -> Any:
        if self.silent >= 2:
            raise TimeoutError("the page does not answer")
        try:
            value = super().script(script, *args)
        except (TimeoutError, OSError):
            self.silent += 1
            raise
        self.silent = 0
        return value


def program(out: Path, probe: bool) -> str:
    """servoshell with the window's settings, and with the probe where it is asked for."""
    path = out / "bin" / ("probed" if probe else "ours")
    path.parent.mkdir(parents=True, exist_ok=True)
    words = [str(Path(os.environ["SERVOSHELL_REAL"]).resolve())]
    for name in WINDOW:
        words += ["--pref", name]
    if probe:
        words.append(f"--userscripts={out / 'probe'}")
    path.write_text("#!/bin/sh\nexec " + shlex.join(words) + ' "$@"\n', encoding="utf-8")
    path.chmod(0o755)
    return str(path)


def start(out: Path, which: str, scratch: str) -> Browser:
    if which != "other":
        os.environ["SERVOSHELL"] = str(out / "bin" / which)
    return Browser("other" if which == "other" else "ours", scratch)


def fetch(url: str, referrer: str, agent: str, kept: dict[str, str]) -> str:
    """One style sheet as the server sends it."""
    if url not in kept:
        kept[url] = ""
        request = urllib.request.Request(
            url,
            headers={
                "User-Agent": agent,
                "Referer": referrer,
                "Accept": "text/css,*/*;q=0.1",
                "Accept-Encoding": "gzip",
            },
        )
        try:
            with urllib.request.urlopen(request, timeout=20) as answer:
                data = answer.read(MAX_SHEET)
                coding = answer.headers.get("Content-Encoding", "")
            if coding == "gzip":
                data = gzip.decompress(data)
            elif coding == "deflate":
                data = zlib.decompress(data)
            kept[url] = data.decode("utf-8", errors="replace")
        except Exception:  # noqa: BLE001 - a sheet that does not come is not counted
            kept[url] = ""
    return kept[url]


def in_pieces(browser: Browser, script: str, items: list, size: int) -> list[int]:
    return [
        first + int(i)
        for first in range(0, len(items), size)
        for i in browser.script(script, items[first : first + size])
    ]


def plain(selector: str) -> str:
    """The selector without states and pseudo-elements, so that it finds what it is written for."""
    return re.sub(r"(?<!\\)::?(hover|active|focus[a-z-]*|visited|link|[a-z-]*(before|after|placeholder|selection|marker|backdrop)|-[a-z-]+)(\([^)]*\))?", "", selector) or "*"  # fmt: skip


def refused(browser: Browser, gathered: dict, agent: str, kept: dict[str, str]) -> dict:
    """What of the page's CSS our engine does not take, asked on the page itself."""
    # Our own questions are not the page's: the probe is told to be quiet.
    page = browser.script("const s = window[Symbol.for('probe2704')]; if (s) s.quiet = true; return location.href;")
    texts = [*gathered["texts"], *(gathered["rules"] or []), *(f"[style]{{{text}}}" for text in gathered["attributes"])]
    sizes = [0, 0]
    for link in dict.fromkeys(gathered["links"]):
        text = fetch(link, page, agent, kept)
        sizes[0 if text else 1] += 1
        texts.append(text)
        for more in css.imports(text)[:10]:
            texts.append(fetch(urllib.parse.urljoin(link, more), link, agent, kept))
    whole: dict = {"declarations": set(), "selectors": set(), "media": set(), "supports": set(), "container": set()}
    at: dict[str, str] = {}
    for text in set(texts):
        part = css.sheet(text)
        for key, values in whole.items():
            values |= part[key]
        at = {**part["at"], **at}
    where: dict[tuple[str, str], set[str]] = {}
    for name, value, selector in whole["declarations"]:
        where.setdefault((name, value), set()).add(selector)
    pairs = sorted(where)
    result: dict = {"sheets": sizes, "declarations": len(pairs), "refused": []}
    said_no = [pairs[i] for i in in_pieces(browser, REFUSED, pairs, 1500)]
    selectors = {pair: sorted(s for s in where[pair] if s)[:12] for pair in said_no}
    every = sorted({s for found in selectors.values() for s in found})
    matches: dict[str, int] = {}
    for first in range(0, len(every), 200):
        piece = every[first : first + 200]
        matches |= zip(piece, map(int, browser.script(MATCHES, [plain(s) for s in piece])))
    for pair, found in selectors.items():
        result["refused"].append([*pair, max((matches[s] for s in found), default=0), found[:3]])
    marks = sorted({p for s in whole["selectors"] for p in css.pseudos(s)})
    result["pseudos"] = [
        marks[i] for i in in_pieces(browser, REFUSED_CONDITIONS, [f"selector({p})" for p in marks], 500)
    ]
    for key, script in (("media", REFUSED_MEDIA), ("supports", REFUSED_CONDITIONS)):
        items = sorted(whole[key])
        result[key] = [items[i] for i in in_pieces(browser, script, items, 500)]
    rules = sorted(at.items())
    result["at"] = [rules[i] for i in in_pieces(browser, REFUSED_AT, rules, 100)]
    result["uses"] = {"at": sorted(at), "container": sorted(whole["container"])[:40]}
    return result


def visit(out: Path, which: str, position: int, url: str, behind: str | None, pictures: bool) -> dict:
    """The front page and the page behind it in one browser. Every step that fails is written down."""
    notes: dict = {"asked": url, "behind": behind, "steps": {}}
    folder = out / "sites" / f"{position:03}"
    scratch = tempfile.mkdtemp(prefix="visit-")
    browser = None
    kept: dict[str, str] = {}

    def step(name: str, action: Any) -> Any:
        try:
            value = action()
            notes["steps"][name] = "ok"
            return value
        except Exception as error:  # noqa: BLE001 - the failure is the result
            notes["steps"][name] = f"FAILED {type(error).__name__}: {error}"[:300]
            return None

    def log_size() -> int:
        return sum(path.stat().st_size for path in logs())

    def logs() -> list[Path]:
        return [*Path(scratch).glob("ours-log/*/servoshell.log"), *Path(scratch).glob("other.log")]

    def page(name: str, address: str) -> None:
        notes[name] = {"log": log_size()}
        began = time.time()
        step(f"{name} load", lambda: browser.go(address))
        notes[name]["seconds"] = round(time.time() - began, 1)
        time.sleep(SETTLE)
        notes[name]["view"] = step(f"{name} view", lambda: browser.script(VIEW))
        if pictures:
            if position in HIDDEN:
                step(f"{name} hide", lambda: browser.script(look.HIDE))
            step(f"{name} picture", lambda: browser.picture(str(folder / f"{which}-{name}.png")))
        if which == "probed":
            gathered = step(f"{name} sheets", lambda: browser.script(SHEETS))
            agent = step("agent", lambda: browser.script("return navigator.userAgent;")) or ""
            if gathered:
                notes[name]["css"] = step(f"{name} css", lambda: refused(browser, gathered, agent, kept))

    try:
        browser = start(out, which, scratch)
        page("front", url)
        if notes["behind"] is None:
            found = step("link", lambda: browser.script(look.LINK))
            if found:
                notes["behind"] = step("link address", lambda: browser.script("return arguments[0].href;", found[0]))
        if notes["behind"]:
            page("back", notes["behind"])
    except Exception as error:  # noqa: BLE001 - recorded as the site's result
        notes["steps"]["browser"] = f"FAILED {type(error).__name__}: {error}"[:300]
    finally:
        if browser:
            notes["alive"] = browser.process.poll() is None
            notes["end"] = log_size()
            for log in logs():
                shutil.copy(log, folder / f"{which}.log")
            browser.stop()
        shutil.rmtree(scratch, ignore_errors=True)
    (folder / f"{which}.json").write_text(json.dumps(notes, indent=1, ensure_ascii=False), encoding="utf-8")
    return notes


def site(out: Path, position: int, url: str, pictures: bool) -> str:
    folder = out / "sites" / f"{position:03}"
    if (folder / "done").exists():
        return f"{position}: done before"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    behind, said = None, []
    for which in VISITS:
        notes = visit(out, which, position, url, behind, pictures)
        behind = behind or notes["behind"]
        failed = [name for name, result in notes["steps"].items() if result != "ok"]
        views = [((notes.get(name) or {}).get("view") or {}).get("text") for name in ("front", "back")]
        said.append(f"{which} text {views}" + (f" failed {failed}" if failed else ""))
    (folder / "done").touch()
    return f"{position}: " + "; ".join(said)


def serve() -> str:
    """An address of this folder on this machine, which both browsers take as a secure one."""
    handler = functools.partial(look.QuietHandler, directory=str(HERE))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}/"


def ask(out: Path, which: str, action: Any) -> Any:
    """Starts a browser on our own empty page, for questions that no site has a part in."""
    scratch = tempfile.mkdtemp(prefix="visit-")
    try:
        browser = start(out, which, scratch)
        try:
            browser.go(serve() + "empty.html")
            return action(browser)
        finally:
            browser.stop()
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def missing(ours: dict, other: dict) -> dict:
    """What only `other` has. The style object has another name in Firefox."""
    alias = {"CSSStyleProperties": "CSSStyleDeclaration", "CSS2Properties": "CSSStyleDeclaration"}
    have = set(ours["globals"])
    result: dict = {"globals": sorted(set(other["globals"]) - have), "proto": {}, "stat": {}}

    def reach(name: str | None) -> set[str]:
        names: set[str] = set()
        while name:
            names |= set(ours["proto"].get(name, ()))
            name = ours["parent"].get(name)
        return names

    for theirs, names in other["proto"].items():
        name = alias.get(theirs, theirs)
        if name in ours["proto"]:
            lack = set(names) - reach(name)
            if lack:
                result["proto"][name] = sorted(lack | set(result["proto"].get(name, ())))
    for name, names in other["stat"].items():
        if name in ours["stat"] and set(names) - set(ours["stat"][name]):
            result["stat"][name] = sorted(set(names) - set(ours["stat"][name]))
    return result


def prepare(out: Path) -> dict:
    """The list of missing names, and the probe with it."""
    os.environ.setdefault("SERVOSHELL_REAL", os.environ.get("SERVOSHELL", "target/release/servoshell"))
    program(out, False)
    path = out / "surface.json"
    if not path.exists():
        script = (HERE / "surface.js").read_text(encoding="utf-8")
        both = {
            which: ask(out, which, lambda browser: browser.script(IN_THE_PAGE, script)) for which in ("ours", "other")
        }
        path.write_text(json.dumps({**both, "missing": missing(both["ours"], both["other"])}), encoding="utf-8")
    lacks = json.loads(path.read_text(encoding="utf-8"))["missing"]
    names = {*lacks["globals"], *(n for group in ("proto", "stat") for names in lacks[group].values() for n in names)}
    words = json.dumps({"names": sorted(names), "proto": sorted(lacks["proto"]), "stat": sorted(lacks["stat"])})
    (out / "probe").mkdir(exist_ok=True)
    source = (HERE / "probe.js").read_text(encoding="utf-8")
    (out / "probe" / "probe.js").write_text(source.replace('"MISSING_NAMES"', words), encoding="utf-8")
    program(out, True)
    return lacks


def ask_other(out: Path) -> None:
    """Firefox's answer to everything that ours refused on any site, and ours again on an empty page."""
    asked: dict[str, set] = {"refused": set(), "pseudos": set(), "media": set(), "supports": set(), "at": set()}
    for path in (out / "sites").glob("*/probed.json"):
        notes = json.loads(path.read_text(encoding="utf-8"))
        for name in ("front", "back"):
            found = (notes.get(name) or {}).get("css") or {}
            asked["refused"] |= {(n, v) for n, v, *_ in found.get("refused", ())}
            asked["at"] |= {tuple(rule) for rule in found.get("at", ())}
            for key in ("pseudos", "media", "supports"):
                asked[key] |= set(found.get(key, ()))
    items = {key: sorted(values) for key, values in asked.items()}

    def answers(browser: Browser) -> dict:
        return {
            "refused": in_pieces(browser, REFUSED, items["refused"], 1500),
            "pseudos": in_pieces(browser, REFUSED_CONDITIONS, [f"selector({p})" for p in items["pseudos"]], 500),
            "media": in_pieces(browser, REFUSED_MEDIA, items["media"], 500),
            "supports": in_pieces(browser, REFUSED_CONDITIONS, items["supports"], 500),
            "at": in_pieces(browser, REFUSED_AT, items["at"], 100),
        }

    other, ours = ask(out, "other", answers), ask(out, "ours", answers)
    lacks = {key: set(ours[key]) - set(other[key]) for key in items}
    only = {key: [v for i, v in enumerate(values) if i in lacks[key]] for key, values in items.items()}
    (out / "css.json").write_text(json.dumps(only, ensure_ascii=False), encoding="utf-8")


def self_test(out: Path) -> None:
    """The probe on our own page: it sees what is asked for, and the page does not see the probe."""
    lacks = prepare(out)
    surface = json.loads((out / "surface.json").read_text(encoding="utf-8"))
    for which in ("ours", "other"):
        assert {"CSS", "Intl", "Math", "Promise"} <= surface[which]["stat"].keys(), f"{which}: a namespace is not read"
    print(f"missing: {len(lacks['globals'])} globals, {sum(map(len, lacks['proto'].values()))} members,",
          f"{sum(map(len, lacks['stat'].values()))} static ones")  # fmt: skip
    folder = out / "sites" / "000"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    asked = [name for name in lacks["globals"] if re.fullmatch(r"[a-zA-Z]+", name)][:5]
    address = serve() + "self-test.html?" + ",".join(asked)
    for which in VISITS:
        notes = visit(out, which, 0, address, address + ",behind", False)
        assert all(value == "ok" for value in notes["steps"].values()), (which, notes["steps"])
        assert notes["front"]["view"]["start"] == "all 9 checks pass", (which, notes["front"]["view"]["start"])
    log = (folder / "probed.log").read_text(encoding="utf-8", errors="replace")
    said = {line.split("\t", 1)[1] for line in log.splitlines() if line.startswith("PROBE2704\t")}
    print("\n".join(sorted(said)))
    assert any(line.startswith("top\t") for line in said), "the probe did not run"
    assert not any(line.endswith("\tMediaSource") for line in said), "the probe's own question was counted"
    # The page asks for these in its first script; the probe must have been there before it.
    for name in asked:
        times = sum(line.startswith("top\thas\t") and line.endswith("\t" + name) for line in said)
        assert times == 1, f"{name} was seen {times} times, so a chain has more than one proxy"
        assert f"top\thas\tEventTarget\t{name}" in said, f"{name} was not seen"
        assert f"top\tget\tWindow\t{name}" in said, f"{name} was not seen as a property"
    found = notes["front"]["css"]
    assert ["zoo-m", "1"] in [item[:2] for item in found["refused"]], found
    assert ":zoo" in found["pseudos"] and any(name == "zoo" for name, _ in found["at"]), found
    assert "Error at " in (folder / "ours.log").read_text(encoding="utf-8", errors="replace"), "no error in our log"
    if "JavaScript error: " not in (folder / "other.log").read_text(encoding="utf-8", errors="replace"):
        print("WARNING: Firefox does not write down the errors of scripts")
    shutil.rmtree(folder)
    print("the self-test passes")


def main() -> None:
    args = sys.argv[1:]
    jobs = 1
    if "--jobs" in args:
        index = args.index("--jobs")
        jobs = int(args[index + 1])
        del args[index : index + 2]
    pictures = "--pictures" in args
    args = [arg for arg in args if arg != "--pictures"]
    if len(args) != 2:
        sys.exit(__doc__)
    out = Path(args[0]).resolve()
    out.mkdir(parents=True, exist_ok=True)
    if args[1] == "--self-test":
        self_test(out)
        return
    prepare(out)
    wanted = look.positions(args[1])
    with open(SITES_CSV, newline="", encoding="utf-8") as handle:
        sites = [(int(row["position"]), f"https://{row['site']}/") for row in csv.DictReader(handle)]
    # Processes, not threads: each visit names its servoshell in the environment.
    with concurrent.futures.ProcessPoolExecutor(max_workers=jobs) as pool:
        running = [pool.submit(site, out, position, url, pictures) for position, url in sites if position in wanted]
        for done in concurrent.futures.as_completed(running):
            print(done.result(), flush=True)
    ask_other(out)


if __name__ == "__main__":
    main()
