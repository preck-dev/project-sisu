# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The licence pages: one for each program that is published, written by cargo-about.

A page lists the packages that one program is built from, with their licences. It is made
from `etc/about.hbs` and `about.toml` and from the packages and features of that program, so
a program that does not build Boa does not list Boa. The pages are checked in, because a
program holds its page (`include_str!`, or the resource protocol of servoshell), and so that
a build needs no cargo-about. This script is what keeps them true:

    python3 etc/ci/licence_pages.py check          # fails when a page is not what cargo-about writes now
    python3 etc/ci/licence_pages.py write          # writes the pages again, after Cargo.lock changed
    python3 etc/ci/licence_pages.py fill TAG       # puts the tag of a release into the pages; no cargo-about
    python3 etc/ci/licence_pages.py boa            # the browser window's page as its Boa build has it
    python3 etc/ci/licence_pages.py boa-compiler FILE [REF]  # the page of preck-wasm-compiler, into FILE; REF: a release's tag
    python3 etc/ci/licence_pages.py --self-test

`boa` writes that page over preck/shell/LICENCES.html, so that a Boa build of the window that is handed
to a person holds its own licences; it is for a build machine and is not committed. `check` also
generates, without keeping them, that page, the page of a build that has the `boa` feature and
tests what each says (VARIANTS below). The template marks the parts
that belong to one package (`<!-- if-package NAME -->`, see select()), so that the page of a program
that does not hold the engine, or SQLite, does not say that it does. Run it from anywhere in
a checkout, with `cargo about` on the path at the version named below (`./mach bootstrap`
installs it) and with Cargo's cache holding the crates (`cargo fetch --locked`, or a build).
See docs/checks.md, "Dependencies", and docs/building.md.
"""

import argparse
import difflib
import hashlib
import html
import json
import re
import subprocess
import sys
import tempfile
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from pathlib import Path

import licence_sources

# Keep in step with python/servo/platform/base.py and .github/workflows/dependencies.yml.
CARGO_ABOUT_VERSION = "0.9.3"

ROOT = Path(__file__).resolve().parents[2]
TEMPLATE = "etc/about.hbs"
CONFIG = "about.toml"
# What about.toml has in front of the path of a copy of a licence file that the repository holds.
REPOSITORY = "{repository}"

# What `etc/about.hbs` has where the tag or commit of the build belongs (issue #188), and what the
# pages that are checked in say there. A release build puts its tag in place of the second
# (`fill`), before it compiles, so that the page inside the program and the file beside it name
# the tag. The words in front of the value stay: step 2 of docs/releasing.md reads them.
PLACEHOLDER = "PLACEHOLDER: the tag or commit of this build"
CHECKED_IN_REF = "named in the release that holds this build"
LEAD = "at the tag or commit "

# The packages of Iced that are built into preck-shell. Each has an entry in about.toml.
ICED_PACKAGES = [
    "iced_core",
    "iced_debug",
    "iced_futures",
    "iced_graphics",
    "iced_program",
    "iced_renderer",
    "iced_runtime",
    "iced_tiny_skia",
    "iced_wgpu",
    "iced_widget",
    "iced_winit",
]

# The packages of our fork of Boa. Each has an entry in about.toml, with the commit that Cargo.toml pins.
BOA_PACKAGES = [
    "boa_ast",
    "boa_engine",
    "boa_gc",
    "boa_icu_provider",
    "boa_interner",
    "boa_macros",
    "boa_parser",
    "boa_string",
    "small_btree",
    "tag_ptr",
]


@dataclass
class Page:
    """One checked-in page: the program it belongs to, and what it is made from."""

    program: str
    manifest: str
    path: str
    features: str = ""
    # Packages that the page has to list, and packages that it must not list. A package is listed
    # when a part of the page links to it as `>name 1.2.3<` (has_package), which the fixed text of
    # the template never does. Do not use a bare word here: the template's own text holds "servo".
    packages: list = field(default_factory=list)
    no_packages: list = field(default_factory=list)
    # Other strings that the page has to hold, and strings that it must not hold.
    holds: list = field(default_factory=list)
    lacks: list = field(default_factory=list)
    # (package, notice): a part of the page that lists the package must also hold the notice.
    notices: list = field(default_factory=list)
    # False: built with `--no-default-features`.
    default_features: bool = True


@dataclass
class Variant:
    """A page that is made for the check only: the page of a build with or without a feature."""

    name: str
    manifest: str
    features: str = ""
    packages: list = field(default_factory=list)
    no_packages: list = field(default_factory=list)
    holds: list = field(default_factory=list)
    lacks: list = field(default_factory=list)
    # (package, notice): a part of the page that lists the package must also hold the notice.
    notices: list = field(default_factory=list)
    # False: built with `--no-default-features`.
    default_features: bool = True


# The part of the page that the legal check of the list of towns asks for (issue #374; `docs/licences.md`,
# "What a published build has to carry"): credit to GeoNames, the licence's name and address, that the list
# was changed, and GeoNames' notice that its data comes without warranty. It stays on the page of each
# program whose build holds the list (preck-shell) and on no other. Each line is a line of the words as
# the check wrote them, and has to be on the page as it stands there.
TOWNS_HEADING = '<h3 id="TOWNS">The list of towns</h3>'
TOWNS_LINES = [
    "The list of towns that a place can be chosen from in Settings is not part of",
    "the browser's program. It is data from GeoNames (https://www.geonames.org/),",
    "which GeoNames offers under the Creative Commons Attribution 4.0",
    "International licence. The licence: https://creativecommons.org/licenses/by/4.0/",
    "GeoNames gathers its data from many sources and names them at",
    "https://www.geonames.org/datasources/",
    "The list has been changed for this browser. Of each place only the name, the",
    "country, the region and the position are kept; some places are left out; and",
    "the file is in another form. The files that the list was made from are at",
    "https://download.geonames.org/export/dump/",
    'GeoNames says of its data: The Data is provided "as is" without warranty or',
    "any representation of accuracy, timeliness or completeness. GeoNames has",
    "nothing to do with this browser and has not approved it.",
    "You may copy the list and pass it on, changed or unchanged, as that licence",
    "allows. The licences of the browser's program do not apply to the list, and",
    "the licence of the list does not apply to the program.",
]

# The typeface of preck-shell's window (issue #544), which is in the program and is no package: its
# copyright notice and the name of its licence stay on that page, as the licence asks.
INTER_LINES = [
    '<h3 id="INTER">The Inter typeface</h3>',
    "Copyright (c) 2016 The Inter Project Authors (https://github.com/rsms/inter)",
    "SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007",
]

# The parts for what travels in the programs and is no package (issue #2733): the fonts inside crates,
# and three lists from other projects. The fonts are named as etc/ci/check_fonts.py looks for them.
FONT_LINES = [
    '<h3 id="CANTARELL">The Cantarell typeface</h3>',
    '<b class="font-family">Cantarell</b>',
    "Copyright (c) 2009-2011, Understanding Limited (dave@understandinglimited.com),",
    "Copyright (c) 2010-2011, Jakub Steiner (jimmac@gmail.com).",
    '<b class="font-family">Iced-Icons</b>',
    '<b class="font-family">Inter</b>',
]
LISTS_HEADING = '<h3 id="LISTS">Lists from other projects</h3>'
LIST_LINES = [
    LISTS_HEADING,
    "https://publicsuffix.org/list/public_suffix_list.dat",
    "https://chromium.googlesource.com/chromium/src/+/main/net/http/transport_security_state_static.json",
    "Copyright 2015 The Chromium Authors",
    "https://github.com/WebBluetoothCG/registries/blob/master/gatt_blocklist.txt",
]
RUST_HEADING = '<h3 id="RUST">The Rust standard library</h3>'

# The notices that cargo-about does not find without an entry in about.toml (issue #2733).
MISSING_NOTICES = [
    ("sha1_smol", "Copyright (c) 2018, the respective contributors, as shown by the AUTHORS file."),
    ("sha1_smol", "Armin Ronacher"),
    ("dpi", "Copyright (c) 2018 Jorge Aparicio"),
    ("libm", "Copyright (c) 2018 Jorge Aparicio"),
    ("taffy", "Copyright (c) 2018 Visly Inc."),
    ("wuff", "Copyright (c) 2025 by Nico Burns."),
    ("wuff-capi", "Copyright (c) 2025 by Nico Burns."),
    ("void", "Copyright (c) 2015 The rust-void Developers"),
    ("alloc-stdlib", "Copyright (c) 2016 Dropbox, Inc."),
    ("nom-language", "Copyright (c) 2014-2019 Geoffroy Couprie"),
]

# What a licence's standard wording has where the notice belongs. A page must not list a package under
# such a text: it is what cargo-about writes when it finds no notice. (The "[yyyy]" in the appendix
# of the Apache licence is part of that licence's text and is not one of these.)
UNFILLED = re.compile(r"<(?:year|owner|copyright holders?)>", re.IGNORECASE)

# Packages that may stand under such a text, each with the reason: package name -> reason.
APPLE_ONLY = "built on Apple's systems only, which no program is published for"
OHOS_ONLY = "built for OpenHarmony only, which no program is published for"
UNFILLED_REVIEWED: dict = {
    **dict.fromkeys(
        ["block", "block2", "dispatch", "malloc_buf", "objc-sys", "objc2", "objc2-app-kit", "objc2-encode"],
        APPLE_ONLY,
    ),
    **dict.fromkeys(["objc2-foundation", "objc2-ui-kit"], APPLE_ONLY),
    **dict.fromkeys(
        ["napi-build-ohos", "napi-derive-backend-ohos", "napi-derive-ohos", "napi-ohos", "napi-sys-ohos"], OHOS_ONLY
    ),
    "rsqlite-vfs": "built for WebAssembly only, so not in the programs",
    "gstreamer-play-sys": "built with GStreamer only, which no download is",
    "servo-script-bindings": "its BSD part is PLY (third_party), which writes code during the build and is not "
    "built into the programs; the package itself is ours and Servo's, under the MPL",
    "aws-lc-rs": "the notice is in the part of the page about AWS-LC",
    "aws-lc-sys": "the notice is in the part of the page about AWS-LC",
    "wayland-protocols-plasma": "its notices are those of blur.xml, in a part of the page of their own "
    "(licence_sources.py)",
}

# The programs that are published. A program that is added gets a row here. A page that is checked in is
# the page of the engine of a release (.github/workflows/release-build.yml, RELEASE_ENGINE), which is
# SpiderMonkey and not the default one (issue #2209): so the engine is named.
PAGES = [
    Page(
        "servoshell",
        "ports/servoshell/Cargo.toml",
        "resources/resource_protocol/license.html",
        features="default_engine,spidermonkey,js_jit,media-gstreamer",
        default_features=False,
        packages=["servo", "servoshell", "mozjs_sys"],
        holds=["Libraries that are not Rust crates", "It is built on the ", *LIST_LINES, RUST_HEADING],
        # FreeType left the build in issue #108, and libpng, which came with it, too. A page may
        # hold neither again until a crate that carries it is added to the build.
        # A page of a SpiderMonkey build lists nothing of Boa either.
        no_packages=["freetype-sys", "freetype", "boa_engine", "wasmtime"],
        lacks=["FreeType", "libpng", "The list of towns", "GeoNames", "The Inter typeface", "Unicode CLDR data"],
    ),
    Page(
        "preck-shell",
        "preck/shell/Cargo.toml",
        "preck/shell/LICENCES.html",
        features="window,spidermonkey",
        default_features=False,
        packages=["servo", "preck-shell", "iced"],
        holds=[
            "Libraries that are not Rust crates",
            "It is built on the ",
            TOWNS_HEADING,
            *TOWNS_LINES,
            *INTER_LINES,
            *FONT_LINES,
            *LIST_LINES,
            RUST_HEADING,
        ],
        notices=[
            *[(name, "Copyright 2019 Héctor Ramón, Iced contributors") for name in ICED_PACKAGES],
            *MISSING_NOTICES,
        ],
        no_packages=["freetype-sys", "freetype", "boa_engine", "wasmtime"],
        lacks=["FreeType", "libpng", "Unicode CLDR data"],
    ),
    # preck-headless starts servoshell and does not link the engine, so its page names none of the
    # engine's packages, and the parts of the template that belong to them are left out (select).
    Page(
        "preck-headless",
        "preck/headless/Cargo.toml",
        "preck/headless/LICENCES.html",
        packages=["preck-headless"],
        no_packages=["servo", "mozjs_sys", "freetype-sys", "aws-lc-sys", "mozangle", "libsqlite3-sys"],
        holds=["This program starts the ", RUST_HEADING],
        lacks=[
            "Libraries that are not Rust crates",
            "It is built on the ",
            "In every build",
            "FreeType",
            "The list of towns",
            "GeoNames",
            "The Inter typeface",
            LISTS_HEADING,
        ],
    ),
]

# The data of CLDR that our Boa holds (Unicode License v3). It is no package and no licence file of
# one, so the template writes it on the page of each program that lists boa_engine.
CLDR_LINES = [
    '<h3 id="CLDR">Unicode CLDR data in the JavaScript engine</h3>',
    "Copyright © 2015-2024 Unicode, Inc.",
]

# The browser window on Boa (docs/building.md, "Building with SpiderMonkey"): what its own page holds, and the
# engine's in place of SpiderMonkey.
BOA_WINDOW = Variant(
    "preck-shell on Boa",
    "preck/shell/Cargo.toml",
    features="window,boa",
    default_features=False,
    packages=["servo", "preck-shell", "iced", "boa_engine", "wasmtime"],
    no_packages=["mozjs_sys", "freetype-sys"],
    holds=[TOWNS_HEADING, *TOWNS_LINES, *INTER_LINES, *CLDR_LINES],
    notices=[
        *[(name, "Copyright 2019 Héctor Ramón, Iced contributors") for name in ICED_PACKAGES],
        *[(name, "Copyright (c) 2019 Jason Williams") for name in BOA_PACKAGES],
    ],
)

# The program that compiles WebAssembly beside a Boa build (issue #1990). It has Cranelift, which is in no
# other program, so it has a page of its own wherever it is handed on.
BOA_COMPILER = Variant(
    "preck-wasm-compiler",
    "preck/wasm-compiler/Cargo.toml",
    features="compile",
    packages=["wasmtime", "cranelift-codegen"],
    no_packages=["boa_engine", "mozjs_sys"],
    holds=["LLVM Exceptions to the Apache 2.0 License"],
)

# These pages show what a program that turns `boa` on lists. That one that does not lists none of it
# is checked on the checked-in pages of SpiderMonkey's build (PAGES): a page of `preck-js` alone cannot
# be made without `boa`, because Cargo resolves the other crates of the workspace with their default
# features, which turn it on.
VARIANTS = [
    BOA_WINDOW,
    BOA_COMPILER,
    Variant(
        "preck-js with the boa feature",
        "preck/js/Cargo.toml",
        features="boa",
        packages=["boa_engine", "wasmtime"],
        holds=["LLVM Exceptions to the Apache 2.0 License", *CLDR_LINES],
        notices=[(name, "Copyright (c) 2019 Jason Williams") for name in BOA_PACKAGES],
    ),
]


class Failure(Exception):
    pass


# What cargo-about 0.9.3 says when it cannot use an entry of about.toml (a licence file that is missing or
# does not have the checksum). It is only a warning, also with `--fail`: the exit code is 0 and the page
# shows the licence's standard wording, without the notice.
CLARIFY_FAILED = "failed to validate all files specified in clarification"


def run_clarified(command: list, run: Callable = subprocess.run) -> None:
    """Run `cargo about generate`, and fail if it says that it could not use an entry of about.toml."""
    done = run(command, cwd=ROOT, capture_output=True, text=True, encoding="utf-8")
    if done.returncode != 0:
        raise Failure(f"cargo about failed (exit {done.returncode}):\n{done.stdout[-2000:]}{done.stderr[-4000:]}")
    warnings = "\n".join(line for line in done.stderr.splitlines() if CLARIFY_FAILED in line)
    if warnings:
        raise Failure(f"cargo about could not use an entry of about.toml:\n{warnings}")


def check_copies(root: Path = ROOT) -> None:
    """Every copy of a licence file that about.toml names is there and has the checksum beside it."""
    import tomllib

    config = tomllib.loads((root / CONFIG).read_text(encoding="utf-8"))
    for name, entry in config.items():
        if not isinstance(entry, dict):
            continue
        for file in entry.get("clarify", {}).get("files", []):
            if not file["path"].startswith(REPOSITORY + "/"):
                continue
            path = file["path"].removeprefix(REPOSITORY + "/")
            copy = root / path
            found = hashlib.sha256(copy.read_bytes()).hexdigest() if copy.is_file() else "no file"
            if found != file["checksum"]:
                raise Failure(
                    f"{path}, the copy of a licence file for {name}, is missing or changed: about.toml has the "
                    f'checksum {file["checksum"]}, found: {found}. See docs/checks.md, "Licence pages".'
                )


def run_cargo_about(manifest: str, features: str, default_features: bool = True) -> str:
    """The page that cargo-about writes for one program, as text."""
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "page.html"
        config = Path(tmp) / CONFIG
        settings = (ROOT / CONFIG).read_text(encoding="utf-8")
        config.write_text(settings.replace(REPOSITORY, ROOT.as_posix()), encoding="utf-8")
        command = [
            "cargo",
            "about",
            "generate",
            "--locked",
            # No licence file is downloaded (issue #1950), and no crate: Cargo's cache holds them.
            "--offline",
            "--fail",
            "--manifest-path",
            manifest,
            "--config",
            str(config),
            "--output-file",
            str(out),
        ]
        if not default_features:
            command.append("--no-default-features")
        if features:
            command += ["--features", features]
        command.append(TEMPLATE)
        run_clarified(command)
        return out.read_text(encoding="utf-8")


def check_version() -> None:
    try:
        done = subprocess.run(["cargo", "about", "--version"], capture_output=True, text=True, encoding="utf-8")
    except FileNotFoundError:
        done = None
    if done is None or done.returncode != 0:
        raise Failure(
            f"cargo-about is not installed. Run `./mach bootstrap`, or `cargo binstall cargo-about@{CARGO_ABOUT_VERSION}`."
        )
    found = done.stdout.strip().split()[-1]
    if found != CARGO_ABOUT_VERSION:
        raise Failure(
            f"cargo-about {found} is installed and this tree is written for {CARGO_ABOUT_VERSION}, "
            f"because another version can write another page. Run `./mach bootstrap --force`."
        )


def with_ref(text: str, ref: str) -> str:
    """Put `ref` where the template has its placeholder. It must be there exactly once."""
    if text.count(PLACEHOLDER) != 1:
        raise Failure(
            f"the template has to hold the words '{PLACEHOLDER}' exactly once; the page holds them {text.count(PLACEHOLDER)} times"
        )
    return text.replace(PLACEHOLDER, ref)


def has_package(text: str, name: str) -> bool:
    """Whether the page lists the package `name` (any version): a link `>name 1.2.3<` of a licence.

    Only the packages that cargo-about lists have such a link. The words of the template do not
    (`servo.org`, `<code>mozjs_sys</code>`), so a page cannot pass for having a package because the
    template mentions it.
    """
    return re.search(r">" + re.escape(name) + r" [0-9][^<]*<", text) is not None


# `<!-- if-package a b -->`, `<!-- else -->` and `<!-- end-if -->`, each alone on its line in the
# template: what stands between them is on the page only when the program lists one of the packages
# named (a program that has none of them does not get a text that says it holds them). They nest.
MARKER = re.compile(r"^\s*<!-- (if-package(?: [^>]*?)?|else|end-if) -->\s*$")


def select(template_output: str) -> str:
    """The page for the packages that cargo-about listed: take out what belongs to packages that are not there."""
    lines = template_output.split("\n")
    # One entry for each open `if-package`: (whether the lines of the branch that is open are kept,
    # whether the `else` has been seen).
    stack: list = []
    kept = []
    for number, line in enumerate(lines, 1):
        marker = MARKER.match(line)
        if marker is None:
            if all(show for show, _ in stack):
                kept.append(line)
            continue
        what = marker.group(1)
        if what.startswith("if-package"):
            names = what.split()[1:]
            if not names:
                raise Failure(f"{TEMPLATE} line {number}: `if-package` names no package")
            stack.append((any(has_package(template_output, name) for name in names), False))
        elif what == "else":
            if not stack or stack[-1][1]:
                raise Failure(f"{TEMPLATE} line {number}: `else` without an `if-package`, or a second one")
            stack[-1] = (not stack[-1][0], True)
        else:
            if not stack:
                raise Failure(f"{TEMPLATE} line {number}: `end-if` without an `if-package`")
            stack.pop()
    if stack:
        raise Failure(f"{TEMPLATE}: an `if-package` is not closed with `end-if`")
    return "\n".join(kept)


def generate(manifest: str, features: str, ref: str = CHECKED_IN_REF, default_features: bool = True) -> str:
    return with_ref(select(run_cargo_about(manifest, features, default_features)), ref)


def mistakes_in(
    name: str,
    text: str,
    holds: Sequence = (),
    lacks: Sequence = (),
    notices: Sequence = (),
    packages: Sequence = (),
    no_packages: Sequence = (),
) -> list:
    problems = []
    for package in packages:
        if not has_package(text, package):
            problems.append(f"{name}: the page does not list the package {package}")
    for package in no_packages:
        if has_package(text, package):
            problems.append(f"{name}: the page lists the package {package}, and must not")
    for needle in holds:
        if needle not in text:
            problems.append(f"{name}: the page does not hold '{needle}'")
    for needle in lacks:
        if needle in text:
            problems.append(f"{name}: the page holds '{needle}', and must not")
    for package, notice in notices:
        if not has_notice(text, package, notice):
            problems.append(f"{name}: no part of the page lists {package} with the notice '{notice}'")
    return problems


def fork_packages(lock: str) -> dict:
    """The packages of Cargo.lock that come from a repository of github.com/Preckster, which holds
    our changed versions of other projects: package name -> repository address."""
    import tomllib

    found = {}
    for package in tomllib.loads(lock)["package"]:
        match = re.match(r"git\+(https://github\.com/Preckster/[^?#]+)", package.get("source", ""))
        if match:
            found[package["name"]] = match.group(1).removesuffix(".git")
    return found


def source_mistakes(name: str, text: str, forks: dict) -> list:
    """The changed projects that the page lists a package of and does not give the address of."""
    missing: dict = {}
    for package, address in forks.items():
        if has_package(text, package) and f">{address}</a>" not in text:
            missing.setdefault(address, []).append(package)
    return [
        f"{name}: the page lists {', '.join(sorted(packages))} and does not give the address {address}, where "
        f"the source of our changed version is (MPL 2.0, section 3.2(a)): add it to etc/about.hbs"
        for address, packages in sorted(missing.items())
    ]


def unfilled_mistakes(name: str, text: str) -> list:
    """The packages under a licence text that has no notice, only the place for one."""
    found = set()
    for part in text.split('<li class="license">')[1:]:
        used_by, _, rest = part.partition('<pre class="license-text">')
        if not UNFILLED.search(html.unescape(rest.partition("</pre>")[0])):
            continue
        for package in re.findall(r'<a href="[^"]*">([A-Za-z0-9_-]+) [0-9][^<]*</a>', used_by):
            if package not in UNFILLED_REVIEWED:
                found.add(package)
    return [
        f"{name}: {package} stands under a licence text without its copyright notice (<year>, <owner> or "
        f"<copyright holders>): name the file that holds it in about.toml (with a copy in etc/licences if "
        f"the package has none), or add the package to UNFILLED_REVIEWED with the reason"
        for package in sorted(found)
    ]


def text_mistakes(name: str, text: str) -> list:
    """What is checked on every page, whatever program it is of."""
    forks = fork_packages((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    return source_mistakes(name, text, forks) + unfilled_mistakes(name, text)


def source_file_problems(name: str, page: str, manifest: str, features: str, default_features: bool = True) -> list:
    """What the files inside the packages of a program ask for (licence_sources.py), for each of NOTICE_TARGETS.
    The Wayland code is in the Linux build only, so its notices are read from that one."""
    problems: list = []
    for target in NOTICE_TARGETS:
        packages = build_packages(manifest, features, target, default_features)
        found = licence_sources.gpl_mistakes(name, packages)
        if "linux" in target:
            found += licence_sources.wayland_mistakes(name, page, packages)
        problems += [problem for problem in found if problem not in problems]
    return problems


def expectations(page: Page | Variant) -> dict:
    """What a page has to hold and what it must not, as the arguments of mistakes_in."""
    return {
        "holds": page.holds,
        "lacks": page.lacks,
        "notices": page.notices,
        "packages": page.packages,
        "no_packages": page.no_packages,
    }


def has_notice(text: str, package: str, notice: str) -> bool:
    """Whether a licence of the page lists `package` (any version) and its text holds `notice`."""
    for part in text.split('<li class="license">')[1:]:
        used_by, _, licence_text = part.partition('<pre class="license-text">')
        if f">{package} " in used_by and notice in licence_text:
            return True
    return False


# The NOTICE files of Apache 2.0 packages (issue #179). Section 4(d) of the Apache licence makes whoever
# passes on a work that has a NOTICE file pass on a readable copy of its attribution notices, so a page
# that lists such a package has to hold its NOTICE. cargo-about writes the licence text of a package and
# not its NOTICE, so a package that has one has to have it added to the page (an entry in about.toml that
# names the file as one of the package's licence files), and `check` fails until it is, instead of the
# page quietly lacking a notice that the licence requires. Only a file at the top of the package counts:
# SpiderMonkey's source tree holds some in the Python tools under `third_party`, which are not in a build.
NOTICE_FILE = re.compile(r"^NOTICES?(?:[.-].*)?$", re.IGNORECASE)

# The targets whose packages are read for NOTICE files: what the programs are built for today.
NOTICE_TARGETS = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"]

# Packages that have a NOTICE file at the top and an Apache 2.0 licence, whose NOTICE someone has read and
# found not to belong on the page, with the reason: package name -> reason.
NOTICES_REVIEWED: dict = {
    # Read in mzstd 0.2.19. An entry is for every version: read the file again when the pin moves.
    "mzstd": "its NOTICE is about the encoder, a port of the C library's. We compile the decoder only "
    "(the feature `compression` is off), which the NOTICE says is written from the specification.",
}


def build_packages(manifest: str, features: str, target: str, default_features: bool = True) -> list:
    """The packages that a program is built from for `target` (`cargo metadata`), without our own and
    without those that only the tests use. Each is a dict of the metadata: name, version, license,
    manifest_path."""
    command = [
        "cargo",
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--manifest-path",
        manifest,
        "--filter-platform",
        target,
    ]
    if not default_features:
        command.append("--no-default-features")
    if features:
        command += ["--features", features]
    done = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, encoding="utf-8")
    if done.returncode != 0:
        raise Failure(f"cargo metadata failed for {manifest} (exit {done.returncode}):\n{done.stderr[-2000:]}")
    meta = json.loads(done.stdout)
    packages = {package["id"]: package for package in meta["packages"]}
    nodes = {node["id"]: node for node in meta["resolve"]["nodes"]}
    seen: set = set()
    stack = [meta["resolve"]["root"]]
    while stack:
        current = stack.pop()
        if current in seen:
            continue
        seen.add(current)
        for dependency in nodes[current]["deps"]:
            if {kind["kind"] for kind in dependency["dep_kinds"]} == {"dev"}:
                continue
            stack.append(dependency["pkg"])
    # A package of ours has no `source` (it is a path); the others come from a registry or Git.
    return [packages[identifier] for identifier in sorted(seen) if packages[identifier]["source"]]


def notice_files(package: dict) -> list:
    """The NOTICE files at the top of a package's directory."""
    directory = Path(package["manifest_path"]).parent
    if not directory.is_dir():
        return []
    return sorted(path for path in directory.iterdir() if path.is_file() and NOTICE_FILE.match(path.name))


def notice_lines(text: str) -> list:
    """The lines of a NOTICE that the page has to hold, as the page holds them: one for each line, trimmed."""
    return [line.strip() for line in text.splitlines() if line.strip()]


def notice_mistakes(name: str, page: str, packages: Sequence) -> list:
    """The packages of an Apache 2.0 licence that have a NOTICE file the page does not hold."""
    unescaped = html.unescape(page)
    problems = []
    for package in packages:
        if "apache" not in (package.get("license") or "").lower():
            continue
        for path in notice_files(package):
            label = f"{package['name']} {package['version']} ({path.name})"
            if package["name"] in NOTICES_REVIEWED:
                continue
            missing = [
                line
                for line in notice_lines(path.read_text(encoding="utf-8", errors="replace"))
                if line not in unescaped
            ]
            if missing:
                problems.append(
                    f"{name}: {label} has a NOTICE file that the page does not hold (it lacks, for example, "
                    f"'{missing[0][:80]}'). Apache 2.0, section 4(d), needs it passed on: add the file to the "
                    f"package's licence files in about.toml, or, if it was read and does not belong on the page, "
                    f"to NOTICES_REVIEWED in {Path(__file__).name} with the reason."
                )
    return problems


def notice_problems(name: str, page: str, manifest: str, features: str, default_features: bool = True) -> list:
    """`notice_mistakes` for the packages of a program, for each of NOTICE_TARGETS."""
    problems: list = []
    for target in NOTICE_TARGETS:
        for problem in notice_mistakes(name, page, build_packages(manifest, features, target, default_features)):
            if problem not in problems:
                problems.append(problem)
    return problems


def check_pins() -> list:
    """The commit of our Boa fork in about.toml has to be the one that Cargo.toml pins."""
    import tomllib

    config = tomllib.loads((ROOT / CONFIG).read_text(encoding="utf-8"))
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    rev = workspace["workspace"]["dependencies"]["boa_engine"]["rev"]
    problems = []
    for name in BOA_PACKAGES:
        pinned = config.get(name, {}).get("clarify", {}).get("override-git-commit")
        if pinned != rev:
            problems.append(
                f"about.toml: [{name}.clarify] override-git-commit is {pinned}, and Cargo.toml pins Boa at {rev}. "
                f"Change it, and check that the checksum of LICENSE-MIT at the new commit is still the one in about.toml."
            )
    return problems


def check() -> int:
    check_version()
    check_copies()
    problems = check_pins()
    for page in PAGES:
        print(f"{page.program}: generating the page for {page.manifest}")
        fresh = generate(page.manifest, page.features, default_features=page.default_features)
        problems += mistakes_in(page.program, fresh, **expectations(page))
        problems += text_mistakes(page.program, fresh)
        problems += notice_problems(page.program, fresh, page.manifest, page.features, page.default_features)
        problems += source_file_problems(page.program, fresh, page.manifest, page.features, page.default_features)
        path = ROOT / page.path
        have = path.read_text(encoding="utf-8") if path.exists() else ""
        if have != fresh:
            diff = list(
                difflib.unified_diff(
                    have.splitlines(),
                    fresh.splitlines(),
                    f"{page.path} (checked in)",
                    f"{page.path} (cargo-about now)",
                    lineterm="",
                    n=0,
                )
            )
            shown = "\n".join(diff[:24])
            problems.append(
                f"{page.program}: {page.path} is not what cargo-about writes for the current Cargo.lock, "
                f"manifests and about.toml ({len(diff)} lines differ). First lines:\n{shown}"
            )
        else:
            print(f"{page.program}: {page.path} is up to date")
    for variant in VARIANTS:
        print(f"{variant.name}: generating the page")
        fresh, found = variant_page(variant)
        problems += found
    if problems:
        print("\nlicence pages: FAILED", file=sys.stderr)
        for problem in problems:
            print(f"- {problem}", file=sys.stderr)
        print(
            "\nIf the pages are stale, write them again and commit them with the change:\n  python3 etc/ci/licence_pages.py write",
            file=sys.stderr,
        )
        return 1
    print("licence pages: ok")
    return 0


def write() -> int:
    check_version()
    check_copies()
    for page in PAGES:
        text = generate(page.manifest, page.features, default_features=page.default_features)
        problems = mistakes_in(page.program, text, **expectations(page))
        problems += text_mistakes(page.program, text)
        problems += notice_problems(page.program, text, page.manifest, page.features, page.default_features)
        if problems:
            print("\n".join(problems), file=sys.stderr)
            return 1
        (ROOT / page.path).write_text(text, encoding="utf-8", newline="")
        print(f"wrote {page.path} ({len(text)} bytes)")
    return 0


def variant_page(variant: Variant) -> tuple:
    """The page of a variant, and what is wrong with it."""
    text = generate(variant.manifest, variant.features, default_features=variant.default_features)
    problems = mistakes_in(variant.name, text, **expectations(variant))
    problems += text_mistakes(variant.name, text)
    problems += notice_problems(variant.name, text, variant.manifest, variant.features, variant.default_features)
    return text, problems


def write_boa() -> int:
    check_version()
    check_copies()
    text, problems = variant_page(BOA_WINDOW)
    problems = check_pins() + problems
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    path = "preck/shell/LICENCES.html"
    (ROOT / path).write_text(text, encoding="utf-8", newline="")
    print(f"wrote {path}, the page of the window on Boa ({len(text)} bytes)")
    return 0


def write_boa_compiler(out: str, ref: str) -> int:
    check_version()
    check_copies()
    text, problems = variant_page(BOA_COMPILER)
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    # The page is in no program, so a release puts its tag here and not with `fill`.
    text = text.replace(LEAD + CHECKED_IN_REF + ".", LEAD + ref + ".")
    Path(out).write_text(text, encoding="utf-8", newline="")
    print(f"wrote {out}, the page of the compiler of WebAssembly ({len(text)} bytes)")
    return 0


def is_ref(ref: str) -> bool:
    """Whether `ref` can be a tag or a commit."""
    return re.fullmatch(r"[0-9A-Za-z][0-9A-Za-z._-]{0,99}", ref) is not None


def fill(tag: str) -> int:
    """Put the tag of a release (or a commit) into the pages that are checked in. Needs no cargo-about."""
    if not is_ref(tag):
        print(f"'{tag}' is not a tag or a commit: letters, digits, '.', '_' and '-' only.", file=sys.stderr)
        return 1
    old = LEAD + CHECKED_IN_REF + "."
    for page in PAGES:
        path = ROOT / page.path
        text = path.read_text(encoding="utf-8")
        if text.count(old) != 1:
            print(
                f"{page.path} does not hold '{old}' exactly once: it is not a page that this script wrote.",
                file=sys.stderr,
            )
            return 1
        path.write_text(text.replace(old, LEAD + tag + "."), encoding="utf-8", newline="")
        print(f"{page.path}: names {tag}")
    return 0


def self_test() -> int:
    sample = f"<p>Source: {LEAD}{PLACEHOLDER}.</p>"
    done = with_ref(sample, CHECKED_IN_REF)
    assert PLACEHOLDER not in done and done.endswith(f"{LEAD}{CHECKED_IN_REF}.</p>"), done
    for bad in (sample + sample, "<p>nothing</p>"):
        try:
            with_ref(bad, "x")
        except Failure:
            continue
        raise AssertionError("with_ref accepted a template without exactly one placeholder")
    assert mistakes_in("p", "abc", ["a", "z"], ["b"]) == [
        "p: the page does not hold 'z'",
        "p: the page holds 'b', and must not",
    ]
    assert len({page.path for page in PAGES}) == len(PAGES)
    part = '<li class="license"><a href="x">pkg 1.0</a><pre class="license-text">Copyright (c) 2019 A</pre></li>'
    assert has_notice(part, "pkg", "Copyright (c) 2019 A") and not has_notice(part, "other", "Copyright")
    assert not has_notice(part, "pkg", "Copyright (c) <year>")
    # A package counts when a licence of the page links to it. The template's own words never do.
    words = '<p>See <a href="https://servo.org/">Servo</a>, the servo project, and <code>mozjs_sys</code> 1.0.</p>'
    link = '<li><a href="https://x/">servo 0.1.0</a></li>'
    assert not has_package(words, "servo") and not has_package(words, "mozjs_sys")
    assert has_package(words + link, "servo") and not has_package(words + link, "serv")
    assert not has_package(words + '<a href="y">servo-media 0.1.0</a>', "servo")
    assert mistakes_in("p", words, packages=["servo"]) == ["p: the page does not list the package servo"]
    assert mistakes_in("p", words + link, no_packages=["servo"]) == [
        "p: the page lists the package servo, and must not"
    ]
    assert mistakes_in("p", words + link, packages=["servo"], no_packages=["mozjs_sys"]) == []
    # Parts of the template that belong to a package are left out when the program lacks it.
    template = "\n".join(
        [
            "a",
            "  <!-- if-package servo -->",
            "engine",
            "  <!-- else -->",
            "separate",
            "  <!-- end-if -->",
            "  <!-- if-package mozjs_sys zstd-sys -->",
            "native",
            "  <!-- if-package zstd-sys -->",
            "zstd",
            "  <!-- end-if -->",
            "  <!-- end-if -->",
            "z",
        ]
    )
    zstd = '<a href="y">zstd-sys 1.0</a>'
    assert select(template + "\n" + link) == "a\nengine\nz\n" + link
    assert select(template) == "a\nseparate\nz"
    assert select(template + "\n" + zstd) == "a\nseparate\nnative\nzstd\nz\n" + zstd
    for bad in ("<!-- if-package a -->", "<!-- end-if -->", "<!-- else -->", "<!-- if-package -->"):
        try:
            select(bad)
        except Failure:
            continue
        raise AssertionError(f"select accepted {bad}")
    # The template itself: its markers are all closed, and none is left on any page.
    template_text = (ROOT / TEMPLATE).read_text(encoding="utf-8")
    assert template_text.count("<!-- if-package ") == template_text.count("<!-- end-if -->") > 0
    assert "<!-- if-package" not in select(template_text) and "<!-- end-if" not in select(template_text)
    # The part for the list of towns (issue #374): the template holds each line of it as the page must, it
    # stays on the page of a program that lists preck-shell, and it is left out of any other.
    assert TOWNS_HEADING in template_text and all(line in template_text for line in TOWNS_LINES)
    shell = '<a href="y">preck-shell 0.1.0</a>'
    kept = select(template_text + "\n" + shell)
    assert TOWNS_HEADING in kept and all(line in kept for line in TOWNS_LINES)
    assert "GeoNames" not in select(template_text) and "GeoNames" not in select(template_text + "\n" + link)
    # The CLDR data of our Boa: the template holds its lines, on the page of a program that lists boa_engine only.
    boa = '<a href="y">boa_engine 0.22.0</a>'
    assert all(line in select(template_text + "\n" + boa) for line in CLDR_LINES)
    assert CLDR_LINES[0] not in select(template_text)
    assert LEAD + CHECKED_IN_REF + "." not in sample
    assert check_pins() == [], check_pins()
    changed_sources_self_test(template_text)
    unfilled_self_test()
    notice_self_test()
    clarify_self_test()
    copies_self_test()
    licence_sources.self_test()
    print("licence_pages.py self-test: ok")
    return 0


def changed_sources_self_test(template_text: str) -> None:
    """The address of each changed project: on a made-up page, and in the template."""
    lock = (
        '[[package]]\nname = "a"\nsource = "git+https://github.com/Preckster/x?rev=1#1"\n'
        '[[package]]\nname = "b"\nsource = "git+https://github.com/Preckster/x?rev=1#1"\n'
        '[[package]]\nname = "c"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n'
    )
    forks = fork_packages(lock)
    assert forks == {"a": "https://github.com/Preckster/x", "b": "https://github.com/Preckster/x"}, forks
    listed = '<a href="y">a 1.0</a>'
    address = '<a href="https://github.com/Preckster/x">https://github.com/Preckster/x</a>'
    assert source_mistakes("p", listed + address, forks) == []
    # The address of another project that only begins the same does not count.
    for wrong in ("", address.replace("/x", "/x-y")):
        assert len(source_mistakes("p", listed + wrong, forks)) == 1
    assert source_mistakes("p", "no package", forks) == []
    # The template: a page that lists any one package of a changed project gets the project's address,
    # and a page that lists none does not.
    tree = fork_packages((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    for package, url in tree.items():
        page = select(template_text + f'\n<a href="y">{package} 1.0</a>')
        assert source_mistakes("p", page, {package: url}) == [], (package, url)
        if not url.endswith("/boa"):
            assert f">{url}</a>" not in select(template_text), url


def unfilled_self_test() -> None:
    def part(package: str, text: str) -> str:
        return (
            f'<li class="license"><h3>BSD 3-Clause</h3><a href="x">{package} 1.0</a>'
            f'<pre class="license-text">{text}</pre></li>'
        )

    for text in ("(c) &lt;year&gt; X", "&lt;copyright holders&gt;", "&lt;owner&gt;"):
        found = unfilled_mistakes("p", part("pkg", text))
        assert len(found) == 1 and "p: pkg stands" in found[0], found
    assert unfilled_mistakes("p", part("pkg", "Copyright [yyyy] [name of copyright owner]")) == []
    assert unfilled_mistakes("p", part("aws-lc-sys", "&lt;year&gt;")) == []


def clarify_self_test() -> None:
    """run_clarified, with a made-up cargo-about."""
    warning = f"2026-01-01T00:00:00Z [WARN] {CLARIFY_FAILED} for crate pkg 1.0.0: checksum mismatch"

    def failure(code: int, stderr: str) -> str | None:
        try:
            run_clarified([], lambda command, **_: subprocess.CompletedProcess(command, code, "", stderr))
        except Failure as raised:
            return str(raised)
        return None

    assert failure(0, "[WARN] something else") is None
    assert warning in (failure(0, warning) or "")
    assert "broken" in (failure(1, "broken") or "")


def copies_self_test() -> None:
    """The copies of licence files: the ones of this tree, then a changed and a missing one."""
    check_copies()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        checksum = hashlib.sha256(b"notice\n").hexdigest()
        (root / CONFIG).write_text(
            f'accepted = []\n[[pkg.clarify.files]]\npath = "{REPOSITORY}/LICENSE"\nchecksum = "{checksum}"\n',
            encoding="utf-8",
        )
        for content, good in ((b"notice\n", True), (b"another\n", False), (None, False)):
            (root / "LICENSE").unlink(missing_ok=True)
            if content is not None:
                (root / "LICENSE").write_bytes(content)
            try:
                check_copies(root)
            except Failure:
                assert not good
            else:
                assert good, f"check_copies passed {content}"


def notice_self_test() -> None:
    """The NOTICE check, on made-up packages in a made-up cache (issue #179)."""
    with tempfile.TemporaryDirectory() as tmp:

        def package(name: str, licence: str, files: dict) -> dict:
            directory = Path(tmp) / name
            directory.mkdir()
            for relative, text in files.items():
                target = directory / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(text, encoding="utf-8")
            return {
                "name": name,
                "version": "1.0.0",
                "license": licence,
                "manifest_path": str(directory / "Cargo.toml"),
            }

        notice = "Example\nCopyright 2020 A & B\n\n  Made by C <c@example.org>\n"
        # The page holds a text as the template writes it: with the characters of HTML escaped.
        held = "<pre>Example\nCopyright 2020 A &amp; B\nMade by C &lt;c@example.org&gt;</pre>"
        apache = package("apache", "Apache-2.0", {"NOTICE": notice})
        dual = package("dual", "MIT OR Apache-2.0", {"NOTICE.txt": notice})
        notices = package("plural", "Apache-2.0 WITH LLVM-exception", {"NOTICES.md": notice})
        mit = package("mit", "MIT", {"NOTICE": notice})
        quiet = package("quiet", "Apache-2.0", {"README.md": notice})
        deep = package("deep", "Apache-2.0", {"third_party/tool/NOTICE": notice})

        # A page that lacks the notice fails, for each package that has one and an Apache licence ...
        missing = notice_mistakes("p", "<pre>nothing</pre>", [apache, dual, notices])
        assert len(missing) == 3 and all("NOTICE file that the page does not hold" in text for text in missing), missing
        assert missing[0].startswith("p: apache 1.0.0 (NOTICE)"), missing[0]
        # ... and one that holds it passes, however the characters are escaped.
        assert notice_mistakes("p", held, [apache, dual, notices]) == []
        # What is not an Apache licence, has no NOTICE at the top, or has one only in a tool's directory.
        assert notice_mistakes("p", "<pre>nothing</pre>", [mit, quiet, deep]) == []
        # A package whose NOTICE someone has read and found not to belong is passed, with the reason.
        NOTICES_REVIEWED["apache"] = "made up for the self-test"
        try:
            assert notice_mistakes("p", "<pre>nothing</pre>", [apache]) == []
        finally:
            del NOTICES_REVIEWED["apache"]
        assert NOTICE_FILE.match("NOTICE") and NOTICE_FILE.match("notice.md") and NOTICE_FILE.match("NOTICES.md")
        assert not NOTICE_FILE.match("NOTICEABLE.rs") and not NOTICE_FILE.match("src")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument(
        "command", nargs="?", choices=["check", "write", "fill", "boa", "boa-compiler"], default="check"
    )
    parser.add_argument(
        "tag", nargs="?", help="for `fill`: the tag of the release, or a commit; for `boa-compiler`: the file to write"
    )
    parser.add_argument("ref", nargs="?", help="for `boa-compiler`: the tag of the release that the page names")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    try:
        if args.self_test:
            return self_test()
        if args.command == "fill":
            if not args.tag:
                parser.error("fill needs the tag")
            return fill(args.tag)
        if args.command == "boa-compiler":
            if not args.tag:
                parser.error("boa-compiler needs the file to write")
            if args.ref and not is_ref(args.ref):
                parser.error(f"'{args.ref}' is not a tag or a commit")
            return write_boa_compiler(args.tag, args.ref or CHECKED_IN_REF)
        if args.command == "boa":
            return write_boa()
        return write() if args.command == "write" else check()
    except Failure as failure:
        print(f"licence pages: {failure}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
