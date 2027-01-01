# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What the licence of a package does not say about the files inside it (issue #2734).

The Wayland crates make code from protocol files (XML) when they are built. Each file has copyright
notices and a licence of its own, and `cargo about` reads the licence of the crate only. One of them,
KDE's `blur.xml`, is under the LGPL (docs/decisions/0007-blur-xml-under-the-lgpl.md).

`licence_pages.py check` calls two functions here: every file of a program's packages that names a
licence of the GPL family has to be on the list GPL_REVIEWED with its reason, and every copyright
line of a protocol file in use has to be on the page. The Linux release build runs

    python3 etc/ci/licence_sources.py STAGE

which puts `blur.xml` and the text of the LGPL 2.1 into STAGE/licences, and fails without them, or
when STAGE/preck-shell.bin holds an interface of a protocol file that WAYLAND_FILES does not name.
`python3 etc/ci/licence_sources.py --self-test` tests it.
"""

import html
import re
import shutil
import sys
import tempfile
import xml.etree.ElementTree as ET
from collections.abc import Sequence
from fnmatch import fnmatchcase
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LGPL_TEXT = "etc/licences/LGPL-2.1.txt"

PROTOCOLS = "protocols"
BLUR = ("wayland-protocols-plasma", "plasma-wayland-protocols/src/protocols/blur.xml")
BLUR_ADDRESS = "https://github.com/KDE/plasma-wayland-protocols"

# The protocol files that code of the Linux program is made from: (package, path in the package).
# Each has its copyright lines on the page, under a heading with its file name (etc/about.hbs).
# The release build compares this list with the program (program_mistakes).
WAYLAND_FILES = [
    ("wayland-client", "wayland.xml"),
    *[
        ("wayland-protocols", f"{PROTOCOLS}/{path}.xml")
        for path in [
            "stable/tablet/tablet-v2",
            "stable/viewporter/viewporter",
            "stable/xdg-shell/xdg-shell",
            "staging/cursor-shape/cursor-shape-v1",
            "staging/ext-data-control/ext-data-control-v1",
            "staging/fractional-scale/fractional-scale-v1",
            "staging/xdg-activation/xdg-activation-v1",
            "unstable/pointer-constraints/pointer-constraints-unstable-v1",
            "unstable/primary-selection/primary-selection-unstable-v1",
            "unstable/relative-pointer/relative-pointer-unstable-v1",
            "unstable/text-input/text-input-unstable-v3",
            "unstable/xdg-decoration/xdg-decoration-unstable-v1",
            "unstable/xdg-foreign/xdg-foreign-unstable-v2",
            "unstable/xdg-output/xdg-output-unstable-v1",
        ]
    ],
    ("wayland-protocols-wlr", "wlr-protocols/unstable/wlr-data-control-unstable-v1.xml"),
    BLUR,
]

# A file names a licence of the GPL family: the name in words, also across the lines of a comment,
# or the short name.
GPL_NAMED = re.compile(
    rb"GNU[\s*#/;!-]+(?:(?:Affero|Lesser|Library)[\s*#/;!-]+)?General[\s*#/;!-]+Public|\b[AL]?GPL(?![A-Za-uw-z])"
)


def sentence(text: str) -> re.Pattern:
    """A pattern of the words of `text`, however their lines are broken and commented."""
    return re.compile(rb"[\s*#/;!]+".join(re.escape(word.encode()) for word in text.split()))


# Two sentences of licence texts that name the family and put nothing under it: the MPL's definition of the
# licences that its code may also be passed on under, and the LLVM exception's offer to who combines with GPLv2
# code. Both texts travel with many packages, so they are taken out before a file is searched.
STANDARD_SENTENCES = [
    sentence(
        "either the GNU General Public License, Version 2.0, the GNU Lesser General Public License, "
        "Version 2.1, the GNU Affero General Public License, Version 3.0"
    ),
    sentence('software that is licensed under the GPLv2 ("Combined Software")'),
    sentence("conflicts with the conditions of the GPLv2"),
]


def names_gpl(data: bytes) -> bool:
    for standard in STANDARD_SENTENCES:
        data = standard.sub(b" ", data)
    return GPL_NAMED.search(data) is not None


BINDINGS = (
    "says that the libraries of the system that these bindings call may be under the LGPL; none is in the package"
)
AUTOCONF = "a script of the build, under the GPL with the exception for what autoconf makes; not in a program"
EITHER = "offered under another licence as well, which is the one taken"
BISON = "written by Bison, with its exception for the parser that it puts out"
WORDS = "only mentions the licence; the file itself is not under it"
NOT_USED = "no code is made from it for the program: the program holds no interface of it"
BUILD_TOOL = "a tool or file of SpiderMonkey's build or tests; not built into a program"

# The files of the programs' packages that name a licence of the GPL family and were read:
# package -> {pattern of paths in the package: reason}. `*` also crosses `/`. An entry is for every
# version: read the files again when a check names a new one. A new file of this family that cannot
# go here needs a decision record first (docs/checks/dependencies.md).
GPL_REVIEWED: dict = {
    **{name: {"COPYRIGHT": BINDINGS} for name in ["glib", "glib-macros"]},
    **{
        f"gstreamer{name}": {"COPYRIGHT": BINDINGS}
        for name in [
            "",
            "-app",
            "-app-sys",
            "-audio",
            "-audio-sys",
            "-base",
            "-base-sys",
            "-gl",
            "-gl-egl",
            "-gl-egl-sys",
            "-gl-sys",
            "-sdp",
            "-sdp-sys",
            "-sys",
            "-video",
            "-video-sys",
            "-webrtc",
            "-webrtc-sys",
        ]
    },
    "aws-lc-sys": {
        "LICENSE": EITHER,
        "aws-lc/LICENSE": EITHER,
        "aws-lc/third_party/jitterentropy/*": EITHER,
        "*/bsaes-armv7.*": EITHER,
    },
    "crypto-primes": {"CHANGELOG.md": WORDS},
    "muldiv": {"CHANGELOG.md": WORDS},
    "mzstd": {"NOTICE": EITHER},
    "ttf-parser": {"README.md": WORDS},
    "vcpkg": {"test-data/*": "test data of the package: lists of file names"},
    "x11rb": {"examples/*": "an example of the package; not built into a program"},
    "glslopt": {"glsl-optimizer/src/compiler/glsl/*": BISON},
    "mozangle": {"gfx/angle/checkout/src/compiler/*_autogen.*": BISON},
    "mozjs_sys": {
        "mozjs/build/*": BUILD_TOOL,
        "mozjs/python/*": BUILD_TOOL,
        "mozjs/third_party/python/*": BUILD_TOOL,
        "mozjs/intl/icu/source/Makefile.in": BUILD_TOOL,
        "mozjs/intl/icu/source/aclocal.m4": AUTOCONF,
        "mozjs/intl/icu/source/config.*": AUTOCONF,
        "mozjs/js/src/devtools/*": BUILD_TOOL,
        "mozjs/js/src/util/make_unicode.py": BUILD_TOOL,
        "mozjs/config/external/lgpllibs/moz.build": "the build file of a library of Firefox; not part of SpiderMonkey",
        "mozjs/js/src/vtune/*": EITHER,
        "mozjs/mozglue/baseprofiler/core/vtune/ittnotify.h": EITHER,
        "mozjs/nsprpub/build/autoconf/config.*": AUTOCONF,
        "mozjs/nsprpub/pkg/linux/sun-nspr.spec": BUILD_TOOL,
    },
    "nix": {"test/*": "a test of the package; not built into a program"},
    "num-bigint": {"README.md": WORDS},
    "openxr-sys": {"OpenXR-SDK/COPYING.adoc": WORDS, "OpenXR-SDK/src/external/jsoncpp/LICENSE": WORDS},
    "self_cell": {name: EITHER for name in ["Cargo.toml", "Cargo.toml.orig", "LICENSE-GPLv2", "README.md"]},
    "slotmap": {"README.md": WORDS},
    "tikv-jemalloc-sys": {"jemalloc/build-aux/config.*": AUTOCONF},
    "tree_magic_mini": {
        name: "about its GPL data, which is a package of its own and not built in"
        for name in ["CHANGELOG.md", "README.md", "src/lib.rs"]
    },
    "wayland-protocols-plasma": {
        # The one file under this family that code of a program is made from.
        BLUR[1]: "the Linux program holds code made from it: notice, text and source (decision record 0007)",
        "plasma-wayland-protocols/COPYING.LIB": "the text of the licence of protocol files",
        "plasma-wayland-protocols/LICENSES/LGPL-2.1-or-later.txt": "the text of the licence of protocol files",
        **{
            f"plasma-wayland-protocols/src/protocols/{name}.xml": NOT_USED
            for name in [
                "appmenu",
                "contrast",
                "dpms",
                "fake-input",
                "idle",
                "kde-lockscreen-overlay-v1",
                "keystate",
                "org-kde-plasma-virtual-desktop",
                "plasma-shell",
                "plasma-window-management",
                "remote-access",
                "server-decoration",
                "server-decoration-palette",
                "shadow",
                "slide",
                "text-input",
                "zkde-screencast-unstable-v1",
            ]
        },
    },
}

_named: dict = {}


def gpl_files(directory: Path) -> list:
    """The text files under `directory` that name a licence of the GPL family."""
    if directory not in _named:
        found = []
        for path in sorted(directory.rglob("*")):
            if not path.is_file():
                continue
            data = path.read_bytes()
            # A file with a zero byte at its start is not text.
            if b"\0" not in data[:8192] and names_gpl(data):
                found.append(path.relative_to(directory).as_posix())
        _named[directory] = found
    return _named[directory]


def gpl_mistakes(name: str, packages: Sequence, reviewed: dict = GPL_REVIEWED) -> list:
    """The files of `packages` (as `cargo metadata` gives them) that name a licence of the GPL family
    and are not on the list."""
    problems = []
    for package in packages:
        patterns = reviewed.get(package["name"], {})
        new = [
            path
            for path in gpl_files(Path(package["manifest_path"]).parent)
            if not any(fnmatchcase(path, pattern) for pattern in patterns)
        ]
        if new:
            problems.append(
                f"{name}: {package['name']} {package['version']} holds {len(new)} file(s) that name a licence of "
                f"the GPL family and are not on the list: {', '.join(new[:5])}. Read them: add them to GPL_REVIEWED "
                f"in etc/ci/licence_sources.py with the reason, or, if code of the program is under such a licence, "
                f"write a decision record first (docs/checks/dependencies.md)."
            )
    return problems


def words(text: str) -> str:
    return " ".join(text.split())


def copyright_lines(xml: Path) -> list:
    """The copyright lines of a protocol file, without the SPDX tag in front."""
    text = ET.parse(xml).getroot().findtext("copyright") or ""
    lines = [words(line) for line in text.splitlines()]
    tag = "SPDX-FileCopyrightText:"
    return [line.removeprefix(tag).strip() for line in lines if line.startswith(("Copyright ", tag))]


def notices_under(page: str, heading: str) -> str:
    """The first licence text after the heading `<h4>heading</h4>` of the page, or nothing."""
    _, found, after = page.partition(f"<h4>{heading}</h4>")
    _, opened, text = after.partition('<pre class="license-text">')
    return words(html.unescape(text.partition("</pre>")[0])) if found and opened else ""


def wayland_mistakes(name: str, page: str, packages: Sequence, root: Path = ROOT) -> list:
    """What the page lacks of the protocol files of WAYLAND_FILES that belong to one of `packages`."""
    directories = {package["name"]: Path(package["manifest_path"]).parent for package in packages}
    problems = []
    for package, path in WAYLAND_FILES:
        if package not in directories:
            continue
        xml = directories[package] / path
        lines = copyright_lines(xml) if xml.is_file() else []
        if not lines:
            problems.append(f"{name}: {package} has no file {path} with a copyright line: read WAYLAND_FILES again")
            continue
        shown = notices_under(page, xml.name)
        problems += [
            f"{name}: the page does not hold '{line}' under {xml.name} (etc/about.hbs, Wayland protocols)"
            for line in lines
            if line not in shown
        ]
    if BLUR[0] in directories:
        text = words(html.unescape(page))
        if words((root / LGPL_TEXT).read_text(encoding="utf-8")) not in text:
            problems.append(f"{name}: the page does not hold the text of the LGPL 2.1 ({LGPL_TEXT})")
        if BLUR_ADDRESS not in page:
            problems.append(f"{name}: the page does not give the address of blur.xml, {BLUR_ADDRESS}")
    return problems


def program_mistakes(program: bytes, packages: Sequence) -> list:
    """The protocol files of the Wayland packages that the program holds an interface of and that
    WAYLAND_FILES does not name."""
    problems = []
    for package in packages:
        if not package["name"].startswith("wayland-"):
            continue
        directory = Path(package["manifest_path"]).parent
        for xml in sorted(directory.rglob("*.xml")):
            path = xml.relative_to(directory).as_posix()
            # A package's own tests are not built into the program (wayland-scanner's has wl_display).
            if path.startswith("tests/") or (package["name"], path) in WAYLAND_FILES:
                continue
            names = [interface.get("name") for interface in ET.parse(xml).getroot().findall("interface")]
            held = [interface for interface in names if interface.encode() in program]
            if held:
                problems.append(
                    f"the program holds {held[0]}, made from {path} of {package['name']}, which WAYLAND_FILES "
                    f"does not name: read its licence and add its notices to etc/about.hbs"
                )
    return problems


def copy_sources(licences: Path, packages: Sequence, root: Path = ROOT) -> None:
    """Put blur.xml, as the package has it, and the text of the LGPL 2.1 into `licences`."""
    for package in packages:
        if package["name"] == BLUR[0]:
            (licences / "wayland").mkdir(parents=True, exist_ok=True)
            shutil.copyfile(Path(package["manifest_path"]).parent / BLUR[1], licences / "wayland" / "blur.xml")
            shutil.copyfile(root / LGPL_TEXT, licences / "LGPL-2.1.txt")


def release(stage: Path) -> int:
    # Imported here: licence_pages imports this file.
    import licence_pages

    page = next(page for page in licence_pages.PAGES if page.program == "preck-shell")
    packages = licence_pages.build_packages(
        page.manifest, page.features, "x86_64-unknown-linux-gnu", page.default_features
    )
    problems = program_mistakes((stage / "preck-shell.bin").read_bytes(), packages)
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    copy_sources(stage / "licences", packages)
    print("licence_sources.py: the protocol files of the program are all named")
    return 0


def self_test() -> None:
    assert len(set(WAYLAND_FILES)) == len(WAYLAND_FILES)
    # The standard sentences do not count, also broken across lines; anything else in the same file does.
    standard = b'licensed under the GPLv2\n   ("Combined Software")'
    assert not names_gpl(b"software that is " + standard)
    assert names_gpl(b"software that is " + standard + b" This file is GPL-3.0.")
    assert not names_gpl(
        b"either the GNU General Public License, Version 2.0, the GNU\n    Lesser General Public License, Version 2.1, "
        b"the GNU Affero General\n    Public License, Version 3.0"
    )
    for named in (b"under the GNU Lesser General\n * Public License", b"LGPL-2.1-or-later", b"GPLv2", b"an AGPL."):
        assert GPL_NAMED.search(named), named
    for other in (b"the Mozilla Public License", b"GPLATES", b"nGPL"):
        assert not GPL_NAMED.search(other), other
    with tempfile.TemporaryDirectory() as tmp:
        crate = Path(tmp) / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "src" / "a.xml").write_text(
            "<protocol><copyright>\n    Copyright © 2001   A\n    SPDX-FileCopyrightText: 2002 B\n"
            '    SPDX-License-Identifier: LGPL-2.1-or-later\n</copyright><interface name="x_thing"/></protocol>',
            encoding="utf-8",
        )
        (crate / "binary").write_bytes(b"\0GPL")
        package = {"name": "wayland-x", "version": "1.0.0", "manifest_path": str(crate / "Cargo.toml")}
        # On the list, off the list, and a pattern that does not fit.
        assert gpl_mistakes("p", [package], {"wayland-x": {"src/*": "why"}}) == []
        for reviewed in ({}, {"wayland-x": {"a.xml": "why"}}):
            found = gpl_mistakes("p", [package], reviewed)
            assert len(found) == 1 and "src/a.xml" in found[0] and "binary" not in found[0], found
        assert copyright_lines(crate / "src" / "a.xml") == ["Copyright © 2001 A", "2002 B"]
        page = '<h4>a.xml</h4><pre class="license-text">Copyright © 2001 A\n2002 B</pre>'
        assert "2002 B" in notices_under(page, "a.xml") and notices_under(page, "b.xml") == ""
        assert len(program_mistakes(b"..x_thing..", [package])) == 1
        assert program_mistakes(b"nothing", [package]) == []
        # blur.xml and the text travel together, and a package without its file stops the build.
        out = Path(tmp) / "licences"
        plasma = {**package, "name": BLUR[0]}
        copy_sources(out, [package])
        assert not out.exists()
        try:
            copy_sources(out, [plasma])
        except FileNotFoundError:
            pass
        else:
            raise AssertionError("copy_sources went on without blur.xml")
        (crate / BLUR[1]).parent.mkdir(parents=True)
        (crate / BLUR[1]).write_bytes(b"<protocol/>\n")
        copy_sources(out, [plasma])
        assert (out / "wayland" / "blur.xml").read_bytes() == b"<protocol/>\n"
        assert (out / "LGPL-2.1.txt").read_bytes() == (ROOT / LGPL_TEXT).read_bytes()


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: licence_sources.py STAGE | --self-test")
    if sys.argv[1] == "--self-test":
        self_test()
        print("licence_sources.py self-test: ok")
    else:
        sys.exit(release(Path(sys.argv[1])))
