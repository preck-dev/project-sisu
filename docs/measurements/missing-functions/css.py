# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Takes a style sheet apart as it was written, with what an engine would drop (issue #2704).

It does not judge anything: whether a declaration, a selector or a media query is known is asked of
the two engines. `python3 css.py` runs its tests.
"""

import re

TOKEN = re.compile(r""""(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|url\(\s*[^"')\s][^)]*\)|[(){}\[\];]""", re.DOTALL)
COMMENT = re.compile(r"""("(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*')|/\*.*?(?:\*/|\Z)""", re.DOTALL)
# What these hold are descriptors or other things that are no properties.
NO_PROPERTIES = {"font-face", "property", "counter-style", "font-feature-values", "font-palette-values", "page",
                 "view-transition", "color-profile", "position-try"}  # fmt: skip


def sheet(text: str) -> dict:
    """`declarations` (property, value, selector or "", media queries around it), `selectors`, `media`,
    `supports`, `container` (the texts behind the names) and `at` (name of each at-rule, with one example).
    """
    text = COMMENT.sub(lambda m: m.group(1) or " ", text).replace("<!--", " ").replace("-->", " ")
    found: dict = {"declarations": set(), "selectors": set(), "media": set(), "supports": set(), "container": set()}
    at: dict[str, str] = {}
    stack: list[tuple[str, str]] = []  # (name of the at-rule or "", its text or the selector)
    start = depth = 0

    def declaration(piece: str) -> None:
        name, colon, value = piece.partition(":")
        name, value = name.strip().lower(), re.sub(r"\s+", " ", value).strip()
        if not colon or not value or not re.fullmatch(r"-?[a-z][a-z0-9-]*", name):
            return
        if not stack or any(kind in NO_PROPERTIES for kind, _ in stack):
            return
        value = re.sub(r"\s*!\s*important$", "", value, flags=re.IGNORECASE)
        selector = next((words for kind, words in reversed(stack) if not kind), "")
        if any(kind.endswith("keyframes") for kind, _ in stack):
            selector = ""
        found["declarations"].add((name, value, selector))

    for token in TOKEN.finditer(text):
        sign = token.group()
        if sign in "([":
            depth += 1
        elif sign in ")]":
            depth = max(0, depth - 1)
        elif sign == "{" and not depth:
            words = re.sub(r"\s+", " ", text[start : token.start()]).strip()
            start = token.end()
            if words.startswith("@"):
                name, _, rest = re.match(r"@([\w-]*)(\s*)(.*)", words, re.DOTALL).groups()
                name = name.lower()
                at.setdefault(name, rest[:200])
                if name in ("media", "supports", "container"):
                    found[name].add(rest)
                stack.append((name, rest))
            else:
                if not any(kind.endswith("keyframes") for kind, _ in stack):
                    found["selectors"].add(words)
                stack.append(("", words))
        elif sign in ";}" and (not depth or sign == "}"):
            piece = text[start : token.start()].strip()
            start = token.end()
            if piece.startswith("@"):
                name = re.match(r"@([\w-]*)", piece).group(1).lower()
                at.setdefault(name, piece[len(name) + 1 :].strip()[:200])
            elif piece:
                declaration(piece)
            if sign == "}":
                depth = 0
                if stack:
                    stack.pop()
    return {**found, "at": at}


def pseudos(selector: str) -> set[str]:
    """The pseudo-classes and pseudo-elements of a selector, each with what its brackets hold."""
    out = set()
    selector = re.sub(r"""\\.|"[^"]*"|'[^']*'|\[[^\]]*\]""", " ", selector)
    for match in re.finditer(r"::?[a-zA-Z-]+", selector):
        end = match.end()
        if selector[end : end + 1] == "(":
            depth = 0
            for i in range(end, len(selector)):
                depth += {"(": 1, ")": -1}.get(selector[i], 0)
                if not depth:
                    end = i + 1
                    break
        out.add(selector[match.start() : end])
    return out


def imports(text: str) -> list[str]:
    return re.findall(r"""@import\s+(?:url\(\s*)?["']?([^"')\s;]+)""", COMMENT.sub(lambda m: m.group(1) or " ", text))


IDENTIFIERS = {"animation", "animation-name", "font-family", "font", "grid-area", "grid-row", "grid-column",
               "grid-row-start", "grid-row-end", "grid-column-start", "grid-column-end", "grid-template-areas",
               "grid-template", "grid", "grid-template-columns", "grid-template-rows", "counter-reset",
               "counter-increment", "counter-set", "container", "container-name", "view-transition-name",
               "view-transition-class", "view-timeline", "view-timeline-name", "scroll-timeline",
               "scroll-timeline-name", "animation-timeline", "timeline-scope", "anchor-name", "position-anchor",
               "position-try", "position-try-fallbacks", "font-palette", "list-style", "list-style-type",
               "will-change", "transition", "transition-property", "page", "content", "quotes",
               "font-variant-alternates", "font-feature-settings", "font-variation-settings",
               "font-language-override", "voice-family", "string-set"}  # fmt: skip


def shape(name: str, value: str) -> str:
    """The value without what only its page knows: numbers, texts, addresses, colours and own names."""
    if name in IDENTIFIERS:
        return "..."
    value = re.sub(r"\"[^\"]*\"|'[^']*'", "<text>", value.lower())
    value = re.sub(r"url\([^)]*\)", "<url>", value)
    value = re.sub(r"--[\w-]+", "--x", value)
    value = re.sub(r"#[0-9a-f]{3,8}\b", "<colour>", value)
    value = re.sub(
        r"(?<![\w-])[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?(%|[a-z]+)?", lambda m: "N" + (m.group(1) or ""), value
    )
    return value[:90]


def test() -> None:
    got = sheet("""/* a{b:c} */ @charset "utf-8"; @import url("x.css") layer(a);
      a:hover, b::before { color: red; background: url(data:image/png;base64,AA==) no-repeat !important; *zoom: 1;
        --own: { x }; &:has(> img) { gap: 1px } width: calc(1px + (2px * 3)) }
      @media (min-width: 10px) { @supports (display: grid) { .x{display:grid} } }
      @font-face { font-family: "A;}"; src: url(a.woff) }
      @keyframes k { from { top: 0 } 50% { zoom: 2 } }
      .last { content: "}"; margin: 0 }""")
    declared = {(n, v) for n, v, _ in got["declarations"]}
    assert ("color", "red") in declared and ("gap", "1px") in declared, declared
    assert ("background", "url(data:image/png;base64,AA==) no-repeat") in declared, declared
    assert ("width", "calc(1px + (2px * 3))") in declared and ("zoom", "2") in declared, declared
    assert ("display", "grid", ".x") in got["declarations"] and ("top", "0", "") in got["declarations"]
    assert ("content", '"}"') in declared and ("margin", "0") in declared
    assert not any(n in ("src", "font-family") for n, _ in declared)
    assert got["media"] == {"(min-width: 10px)"} and got["supports"] == {"(display: grid)"}
    assert set(got["at"]) == {"charset", "import", "media", "supports", "font-face", "keyframes"}
    assert pseudos("a:not(.b:hover)::before [x=':y'] .\\:z") == {":not(.b:hover)", ":hover", "::before"}
    assert imports('@import "a.css"; @import url(b.css) screen;') == ["a.css", "b.css"]
    assert shape("width", "calc(100% - 12.5px)") == "calc(N% - Npx)", shape("width", "calc(100% - 12.5px)")
    assert shape("color", "var(--brand-red, #fff)") == "var(--x, <colour>)"
    print("css.py: the tests pass")


if __name__ == "__main__":
    test()
