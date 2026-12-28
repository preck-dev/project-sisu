# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Fails when a crate that can bring C, C++ or assembly into a program is not on the list.

Usage: python3 etc/ci/check_native_code.py [--self-test]

The browser is to be written in Rust, and what is left of other languages is swapped one by one
(docs/design/rust-swaps.md, issue #1244). This check keeps a new one from coming in unseen, with a
new dependency, a new feature or a merge of Servo.

It asks Cargo (`cargo tree --locked`) which crates each program of BUILDS is built from, on Windows
and on Linux, through ordinary dependencies: build dependencies and procedural macros run on the
build machine and are not in the program. Of these crates it takes every one that has a build script
and at least one of these signs:

* it names a crate that calls a compiler of C or C++ (COMPILERS) as a build dependency;
* it carries a file of C, C++ or assembly, or a compiled library, outside its tests and examples;
* it has a `links` key, with which a crate says that it links a native library;
* its build script can tell the compiler to link a library (LINKS_A_LIBRARY is in its source).

Every such crate has to have a line in `etc/ci/native_code.txt`, with its kind (KINDS) and the
builds that it is in. The check exits with 1 when a crate has no line, when a line's builds are not
the ones that Cargo gives, when a line's crate is gone, and when a crate of the kind `compiled` that
is in a build of today is not named in docs/licences-native.md, which says what notice it needs.

It also fails when the window is built with a crate of NOT_IN_THE_WINDOW: a part of the engine that the
window offers no use of and is built without (issue #1609), however a feature came to turn it on.

It needs the crates in Cargo's cache; in the `Dependencies` check `cargo deny` has just put them
there. It builds nothing, so it does not see whether a build script compiles what it carries: that
is what the kind on the list says, and a person has to read the build script for it.

`--self-test` checks the script's own reading and matching on made-up input, without Cargo.
"""

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LIST = "etc/ci/native_code.txt"
LICENCES = "docs/licences-native.md"

SYSTEMS = {"windows": "x86_64-pc-windows-msvc", "linux": "x86_64-unknown-linux-gnu"}

# The programs, as they are built for publishing (docs/licences-native.md), and the one on Boa, which
# is to follow them.
NEXT = "boa"
BUILDS = {
    "window": ["-p", "preck-shell", "--no-default-features", "--features", "window,spidermonkey"],
    "servoshell": ["-p", "servoshell", "--no-default-features", "--features", "default_engine,spidermonkey,js_jit"],
    NEXT: ["-p", "servoshell", "--no-default-features", "--features", "default_engine,boa"],
}

# What the window is built without: Bluetooth (issue #1609). Nothing in it offers it, and what is not
# built in needs no guarding.
NOT_IN_THE_WINDOW = {"servo-bluetooth", "servo-bluetooth-traits"}

KINDS = {
    "compiled": "C, C++ or assembly of the crate is compiled into the program",
    "system": "the crate links or loads a library that is not in the program",
    "rust": "nothing of another language gets into the program",
}

COMPILERS = {"autotools", "cc", "cmake", "cpp_build", "cxx-build", "gcc", "meson", "nasm-rs"}
NATIVE_FILES = {
    *(".c", ".cc", ".cpp", ".cxx", ".m", ".mm", ".s", ".asm"),
    *(".a", ".dll", ".dylib", ".lib", ".o", ".obj", ".so"),
}
# What a build script prints to have a library linked, `cargo:` or `cargo::` before it.
LINKS_A_LIBRARY = "rustc-link-lib"
# Directories at the top of a crate that are not built into what depends on it.
NOT_BUILT = {".git", "benches", "examples", "target", "test", "tests"}


class Failure(Exception):
    pass


def cargo(*arguments: str) -> str:
    done = subprocess.run(["cargo", *arguments], cwd=ROOT, capture_output=True, text=True)
    if done.returncode != 0:
        raise Failure(f"`cargo {' '.join(arguments)}` failed:\n{done.stderr[-2000:]}")
    return done.stdout


def crates_in(tree: str) -> set[tuple[str, str]]:
    """The crates (name, version) of the output of `cargo tree --prefix none --format {p}`."""
    crates = set()
    for line in tree.splitlines():
        if line.strip():
            name, version = line.split()[:2]
            crates.add((name, version.removeprefix("v")))
    return crates


def build_script(package: dict) -> str | None:
    """The source of the build script of a package, or None if it has none."""
    for target in package["targets"]:
        if "custom-build" in target["kind"]:
            script = Path(target["src_path"])
            # A script in a directory of its own (`build/main.rs`) can have its modules beside it.
            alone = script.parent == Path(package["manifest_path"]).parent
            files = [script] if alone else sorted(script.parent.rglob("*.rs"))
            return "\n".join(file.read_text(encoding="utf-8", errors="replace") for file in files)
    return None


def signs_of(package: dict) -> list[str]:
    """Why a package of `cargo metadata` can bring code of another language with it."""
    script = build_script(package)
    if script is None:
        return []
    signs = []
    if package["links"]:
        signs.append(f"links {package['links']}")
    build = {dependency["name"] for dependency in package["dependencies"] if dependency["kind"] == "build"}
    signs += [f"builds with {name}" for name in sorted(build & COMPILERS)]
    if LINKS_A_LIBRARY in script:
        signs.append("its build script links a library")
    directory = os.path.dirname(package["manifest_path"])
    found: dict[str, int] = {}
    for current, directories, names in os.walk(directory):
        if current == directory:
            directories[:] = [name for name in directories if name not in NOT_BUILT]
        for name in names:
            ending = os.path.splitext(name)[1].lower()
            if ending in NATIVE_FILES:
                found[ending] = found.get(ending, 0) + 1
    if found:
        signs.append("carries " + ", ".join(f"{count} {ending}" for ending, count in sorted(found.items())))
    return signs


def builds_text(places: set[tuple[str, str]]) -> str:
    """The builds of a crate as the list writes them: `window`, or `window/linux` for one system only."""
    words = []
    for build in BUILDS:
        systems = [system for system in SYSTEMS if (build, system) in places]
        if len(systems) == len(SYSTEMS):
            words.append(build)
        else:
            words += [f"{build}/{system}" for system in systems]
    return " ".join(words)


def judge_window(build: str, system: str, crates: set[tuple[str, str]]) -> list[str]:
    """What is wrong with the crates of one build: the window has none of NOT_IN_THE_WINDOW."""
    if build != "window":
        return []
    return [
        f"the window on {system} is built with {name}: a dependency's feature `bluetooth` is on "
        f"(`cargo tree -p preck-shell -e features -i {name}` says whose)."
        for name in sorted({name for name, _version in crates} & NOT_IN_THE_WINDOW)
    ]


def read_list(text: str) -> dict[str, tuple[str, str]]:
    """The lines of the list: crate -> (kind, builds)."""
    entries: dict[str, tuple[str, str]] = {}
    for number, line in enumerate(text.split("\n"), start=1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        parts = [part.strip() for part in line.split("|")]
        if len(parts) != 4 or not all(parts):
            raise Failure(f"{LIST}:{number}: not `crate | kind | builds | what it is`: {line}")
        crate, kind, builds, _what = parts
        if kind not in KINDS:
            raise Failure(f"{LIST}:{number}: the kind `{kind}` is none of {', '.join(KINDS)}")
        if crate in entries:
            raise Failure(f"{LIST}:{number}: a second line for `{crate}`")
        entries[crate] = (kind, builds)
    return entries


def judge(found: dict[str, tuple[str, list[str]]], entries: dict[str, tuple[str, str]], licences: str) -> list[str]:
    """What is wrong. `found`: crate -> (its builds, its signs)."""
    problems = []
    for crate, (builds, signs) in sorted(found.items()):
        if crate not in entries:
            problems.append(f"{crate} is not on the list. It is in: {builds}. Its signs: {'; '.join(signs)}.")
            continue
        kind, listed = entries[crate]
        if listed != builds:
            problems.append(f"{crate} is in the builds `{builds}`, and its line says `{listed}`.")
        in_a_build_of_today = any(word.split("/")[0] != NEXT for word in builds.split())
        if kind == "compiled" and in_a_build_of_today and f"`{crate}`" not in licences:
            problems.append(f"{crate} is compiled into a program, and {LICENCES} does not name it.")
    for crate in sorted(entries.keys() - found.keys()):
        problems.append(f"{crate} has a line and is in no build any more (or has no sign left). Delete the line.")
    return problems


def find() -> tuple[dict[str, tuple[str, list[str]]], list[str]]:
    # With all features, so that the packages of every build are among them. The builds themselves come from
    # `cargo tree`: `cargo metadata` puts the features of all programs of the workspace together.
    metadata = json.loads(cargo("metadata", "--locked", "--all-features", "--format-version", "1"))
    packages = {(package["name"], package["version"]): package for package in metadata["packages"]}
    options = ["--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}"]
    places: dict[tuple[str, str], set[tuple[str, str]]] = {}
    unwanted: list[str] = []
    for build, arguments in BUILDS.items():
        for system, target in SYSTEMS.items():
            crates = crates_in(cargo("tree", "--locked", *arguments, "--target", target, *options))
            print(f"{build} on {system}: {len(crates)} crates")
            unwanted += judge_window(build, system, crates)
            for crate in crates:
                places.setdefault(crate, set()).add((build, system))
    # Two versions of a crate share one line: their builds and their signs are put together.
    joined: dict[str, tuple[set[tuple[str, str]], list[str]]] = {}
    for crate, where in sorted(places.items()):
        signs = signs_of(packages[crate])
        if signs:
            all_places, all_signs = joined.setdefault(crate[0], (set(), []))
            all_places |= where
            all_signs += [sign for sign in signs if sign not in all_signs]
    return {name: (builds_text(where), signs) for name, (where, signs) in joined.items()}, unwanted


def self_test() -> int:
    tree = "preck-shell v0.1.0 (/checkout/preck/shell)\nzstd-sys v2.2.0+zstd.1.6.0\n\nzstd-sys v2.2.0+zstd.1.6.0 (*)\n"
    assert crates_in(tree) == {("preck-shell", "0.1.0"), ("zstd-sys", "2.2.0+zstd.1.6.0")}

    with tempfile.TemporaryDirectory() as tmp:

        def package(
            name: str, files: list[str], build: list[str], links: str | None = None, script: str | None = "build.rs"
        ) -> dict:
            for file in ["Cargo.toml", *files, *([script] if script else [])]:
                path = Path(tmp) / name / file
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
            targets = [{"kind": ["lib"], "src_path": str(Path(tmp) / name / "src/lib.rs")}]
            if script:
                targets.append({"kind": ["custom-build"], "src_path": str(Path(tmp) / name / script)})
            return {
                "links": links,
                "targets": targets,
                "dependencies": [{"name": crate, "kind": "build"} for crate in build] + [{"name": "cc", "kind": None}],
                "manifest_path": str(Path(tmp) / name / "Cargo.toml"),
            }

        assert signs_of(package("a", ["src/a.C", "src/b.S", "src/deep/tests/c.c"], ["cc", "glob"])) == [
            "builds with cc",
            "carries 2 .c, 1 .s",
        ]
        assert signs_of(package("b", ["tests/a.c", "examples/b.cpp", "src/lib.rs"], ["bindgen"])) == []
        assert signs_of(package("c", ["src/lib.rs"], [], links="z")) == ["links z"]
        assert signs_of(package("d", ["lib/d.lib"], [])) == ["carries 1 .lib"]
        # Without a build script nothing is compiled, whatever the crate carries.
        assert signs_of(package("e", ["src/a.c"], ["cc"], script=None)) == []
        # A build script that links a library, and nothing else to know the crate by.
        links = 'println!("cargo:rustc-link-lib=static=f");'
        crate = package("f", ["src/lib.rs"], ["tempfile"])
        (Path(tmp) / "f/build.rs").write_text(links, encoding="utf-8")
        assert signs_of(crate) == ["its build script links a library"]
        # The same in a module of the build script, and in a file that does not belong to it.
        crate = package("g", ["build/link.rs"], [], script="build/main.rs")
        (Path(tmp) / "g/build/link.rs").write_text(links, encoding="utf-8")
        assert signs_of(crate) == ["its build script links a library"]
        crate = package("h", ["src/lib.rs"], [])
        (Path(tmp) / "h/src/lib.rs").write_text(links, encoding="utf-8")
        assert signs_of(crate) == []

    with_bluetooth = {("servo-bluetooth", "0.9.0"), ("servo", "0.9.0")}
    problems = judge_window("window", "linux", with_bluetooth)
    assert len(problems) == 1 and problems[0].startswith("the window on linux is built with servo-bluetooth:")
    assert judge_window("servoshell", "linux", with_bluetooth) == []
    assert judge_window("window", "linux", {("servo", "0.9.0")}) == []

    both = {(build, system) for build in BUILDS for system in SYSTEMS}
    assert builds_text(both) == "window servoshell boa", builds_text(both)
    assert builds_text(both - {("window", "linux")}) == "window/windows servoshell boa"

    entries = read_list(
        "# a comment\n\nused | compiled | window | a library\nglue | rust | window boa | nothing\n"
        "next | compiled | boa | a library of the next engine\ngone | system | window | no longer there\n"
    )
    found = {
        "used": ("window", ["builds with cc"]),
        "glue": ("window boa", ["links glue"]),
        "next": ("boa", ["builds with cc"]),
    }
    problems = judge(found, entries, "The library `used` is under the MIT licence.")
    assert len(problems) == 1 and problems[0].startswith("gone has a line"), problems
    del entries["gone"]
    assert judge(found, entries, "`used`") == []
    # A new crate, a crate in one more build, and a compiled one that the page of licences does not name.
    problems = judge(found | {"new": ("window", ["builds with cc"])}, entries, "`used`")
    assert len(problems) == 1 and problems[0].startswith("new is not on the list"), problems
    problems = judge(found | {"glue": ("window servoshell boa", ["links glue"])}, entries, "`used`")
    assert len(problems) == 1 and problems[0].startswith("glue is in the builds"), problems
    problems = judge(found, entries, "used")
    assert len(problems) == 1 and problems[0].startswith("used is compiled"), problems

    for bad in (
        "a | compiled | window",
        "a | c | window | x",
        "a | rust | boa | x\na | rust | boa | x",
        "a | rust | | x",
    ):
        try:
            read_list(bad)
        except Failure:
            continue
        raise AssertionError(f"accepted: {bad}")
    print("check_native_code.py: the self-test passed.")
    return 0


def main() -> int:
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    try:
        entries = read_list((ROOT / LIST).read_text(encoding="utf-8"))
        found, unwanted = find()
    except Failure as failure:
        print(f"check_native_code.py: {failure}", file=sys.stderr)
        return 2
    problems = judge(found, entries, (ROOT / LICENCES).read_text(encoding="utf-8"))
    for problem in unwanted:
        print(f"check_native_code.py: {problem}", file=sys.stderr)
    for kind, meaning in KINDS.items():
        crates = sorted(crate for crate, entry in entries.items() if entry[0] == kind)
        print(f"{kind} ({meaning}): {', '.join(crates)}")
    if problems:
        print(f"\nCode of other languages: {LIST} and the builds do not agree.", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        print(
            "A new crate with C or C++ needs a reason in the pull request and a row in docs/design/rust-swaps.md.\n"
            'What a line of the list says is at the top of the list, and in docs/checks.md, "Dependencies".',
            file=sys.stderr,
        )
        return 1
    print("Every crate that can bring C, C++ or assembly is on the list.")
    return 1 if unwanted else 0


if __name__ == "__main__":
    sys.exit(main())
