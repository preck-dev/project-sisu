#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Counts the extension functions that published extensions name in their source.

It reads text and runs nothing of it. Clone the four repositories of `SOURCES` side by side into one
folder, at the commits given there, and run

    python3 count_calls.py <folder> > calls.tsv

A row is one function, event or setting, with the number of places that name it in each extension and the
number of extensions that do. What counts, and what the count cannot see, is in `../extensions.md`, section 3.
With `--loose` it lists the places where a whole namespace is handed on, which were read by hand for `ALIASES`.
"""

import argparse
import re
import sys
from collections import Counter
from pathlib import Path

SOURCES = {
    "bitwarden": (
        "https://github.com/bitwarden/clients",
        "625c544e50d43e92ac57b0a162b49cd07e67bed5",
        ["apps/browser/src", "libs"],
    ),
    "proton": (
        "https://github.com/ProtonMail/WebClients",
        "eda401b23cb2edbc4721c9bff401e7960bb36a5b",
        ["applications/pass-extension/src", "packages/pass"],
    ),
    "keepassxc": (
        "https://github.com/keepassxreboot/keepassxc-browser",
        "ded0cd943ce450986585929dae32c2312d95f2c8",
        ["keepassxc-browser"],
    ),
    # What `tools/make-firefox.sh` puts into the package for Firefox.
    "ublock": (
        "https://github.com/gorhill/uBlock",
        "826b4d2b3935431b55fea4b471a0a4cfb014a952",
        ["src/js", "platform/common", "platform/firefox"],
    ),
}

# Names that the sources give to a part of the interface, found with `--loose` and read by hand.
ALIASES = {
    "bitwarden": [
        (r"\b(?:this\.)?chromeStorageApi\b", "chrome.storage.local"),
        (r"\bthis\.idle\b", "chrome.idle"),
        (r"\bthis\.badgeAction\b", "chrome.action"),
        (r"\bthis\.sidebarAction\b", "browser.sidebarAction"),
        (r"\bthis\.(?=(?:webRequest|webNavigation)\.(?:on|get)[A-Z])", "chrome."),
    ],
    "proton": [],
    "keepassxc": [
        (r"\bbrowserActionWrapper\b", "browser.action"),
        (r"\bmanagedStorage\b(?=\.)", "browser.storage.managed"),
    ],
    "ublock": [
        (r"\bextensionStorage\b", "browser.storage.local"),
        (r"(?<![.\w])(?:vAPI\.)?sessionStorage\b(?=\.)", "browser.storage.session"),
        (r"\bvAPI\.commands\b", "browser.commands"),
        (r"\bvAPI\.net\.(?:add|remove)Listener\(\s*'(\w+)'", r"browser.webRequest.\1("),
        (r"\bdnsAPI\b", "browser.dns"),
        (r"\bbp\.(?=network|websites)", "browser.privacy."),
        (r"\bactionAPI\b", "browser.action"),
        (r"(?<![.\w])runtime\.(?=lastError|get)", "browser.runtime."),
        (r"(?<![.\w])i18n\.(?=getMessage)", "browser.i18n."),
        (r"(?<![.\w])publicSuffix\.(?=getDomain)", "browser.publicSuffix."),
    ],
}

# Called through a variable that holds one of several parts, so that no pattern finds them. By hand, with the place.
BY_HAND = {
    # apps/browser/src/platform/services/browser-memory-storage.service.ts:5, over the same class as `local`
    "bitwarden": ["storage.session.get", "storage.session.set", "storage.session.remove", "storage.session.onChanged"],
    # applications/pass-extension/src/lib/utils/privacy.ts:52, `services[key]`
    "proton": ["privacy.services.passwordSavingEnabled", "privacy.services.autofillAddressEnabled"],
    "keepassxc": [],
    "ublock": [],
}

# A name of uBlock Origin's own, for a browser without `storage.session`.
NOT_THEIRS = {"storage.session.unavailable"}

NAMESPACES = """action alarms browserAction browsingData clipboard commands contentScripts contextMenus cookies
declarativeNetRequest dns dom downloads extension history i18n identity idle management menus notifications offscreen
pageAction permissions privacy proxy publicSuffix runtime scripting sessions sidePanel sidebarAction storage tabs theme
topSites userScripts webNavigation webRequest windows""".split()

SAME = {"browserAction": "action", "menus": "contextMenus"}

SUFFIXES = {".js", ".mjs", ".ts", ".tsx"}
NOT_SHIPPED = re.compile(
    r"(\.(spec|test|stories|mock)\.|\.d\.ts$|/(spec|specs|tests?|__mocks__|mocks|safari|storybook)/|\.min\.js$|test\.setup)"
)
COMMENT = re.compile(r"/\*.*?\*/|(?:(?<=\s)|^)//[^\n]*", re.S | re.M)
NAME = re.compile(
    r"(?<![\w.$/-])(?:(?:globalThis|window|self)\??\.)?(?:chrome|browser|webext|vAPI\.webext)"
    r"((?:\s*\??\.\s*[A-Za-z_]\w*)+)"
)


def function_of(path: str) -> str | None:
    """`tabs.onUpdated.addListener` as `tabs.onUpdated`; None for a type, or for a namespace alone."""
    parts = re.split(r"\s*\??\.\s*", path.strip())[1:]
    if parts[0] not in NAMESPACES:
        return None
    parts[0] = SAME.get(parts[0], parts[0])
    if len(parts) < 2 or parts[1].lstrip("_")[:1].isupper():
        return None
    depth = 2
    if parts[0] == "storage" and parts[1] in {"local", "session", "sync", "managed"}:
        depth = 3
    if parts[0] == "privacy":
        depth = 3
    if len(parts) < depth or parts[depth - 1].isupper():
        return None
    function = ".".join(parts[:depth])
    return None if function in NOT_THEIRS else function


def shipped_files(root: Path, folders: list[str]) -> list[Path]:
    found = []
    for folder in folders:
        for path in sorted((root / folder).rglob("*")):
            relative = "/" + str(path.relative_to(root))
            if path.suffix in SUFFIXES and path.is_file() and not NOT_SHIPPED.search(relative):
                found.append(path)
    return found


def main() -> None:
    parser = argparse.ArgumentParser(description="Counts the extension functions that extensions name.")
    parser.add_argument("folder", type=Path)
    parser.add_argument("--loose", action="store_true", help="list the namespaces that are handed on whole")
    arguments = parser.parse_args()

    counts: dict[str, Counter] = {}
    for name, (_, _, folders) in SOURCES.items():
        counts[name] = Counter(BY_HAND[name])
        root = arguments.folder / name
        files = shipped_files(root, folders)
        if not files:
            sys.exit(f"{root}: no source found")
        for path in files:
            text = COMMENT.sub("", path.read_text(encoding="utf-8", errors="replace"))
            for pattern, replacement in ALIASES[name]:
                text = re.sub(pattern, replacement, text)
            for match in NAME.finditer(text):
                function = function_of(match.group(1))
                if function:
                    counts[name][function] += 1
                elif arguments.loose:
                    parts = re.split(r"\s*\??\.\s*", match.group(1).strip())[1:]
                    if parts[0] in NAMESPACES and not any(part[0].isupper() for part in parts):
                        line = text.count("\n", 0, match.start()) + 1
                        print(f"{path.relative_to(arguments.folder)}:{line}\t{match.group(0)}", file=sys.stderr)
        print(f"{name}: {len(files)} files, {len(counts[name])} functions", file=sys.stderr)

    names = list(SOURCES)
    print("\t".join(["function", "extensions", *names]))
    functions = set().union(*counts.values())
    rows = [(sum(function in counts[name] for name in names), function) for function in functions]
    for how_many, function in sorted(rows, key=lambda row: (-row[0], row[1])):
        print("\t".join([function, str(how_many), *(str(counts[name][function]) for name in names)]))


if __name__ == "__main__":
    main()
