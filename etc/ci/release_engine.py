#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The engine of a release (issues #2162 and #2209, docs/checks.md, "Releases").

The release workflow names the engine (`RELEASE_ENGINE`); the default features of the tag do not
choose it. The workflow runs this to build that engine and to see that the program holds it.

Usage: python3 etc/ci/release_engine.py features <engine> <Cargo.toml of preck-shell>
       python3 etc/ci/release_engine.py holds <engine> <program>...
       python3 etc/ci/release_engine.py --self-test

`features` prints the list for `--no-default-features --features` that builds the window with the
engine. It prints an empty line for a tag from before the engine was a feature, which can only be
built as it is, with SpiderMonkey.

`holds` fails unless every program has the text of the engine and none of the other engine's.
"""

import mmap
import os
import re
import sys
import tempfile
import tomllib

# What a program that links the engine holds, stripped or not. Boa: the paths of its source files,
# which its panics name. SpiderMonkey: words of its own messages, and the name of its crate.
TEXTS = {
    "boa": re.compile(rb"core[\\/]engine[\\/]src[\\/]"),
    "spidermonkey": re.compile(rb"self-hosted|mozjs_sys"),
}


def features(engine: str, manifest: str) -> str:
    """The features of the window with `engine`, or a `ValueError` if the manifest cannot build it."""
    declared = tomllib.loads(manifest).get("features", {})
    if not any(name in declared for name in TEXTS):
        if engine != "spidermonkey":
            raise ValueError(f"the window has no feature for an engine, so it cannot be built with `{engine}`")
        return ""
    if engine not in declared:
        raise ValueError(f"the window has no feature `{engine}`")
    return f"window,{engine}"


def wrong(engine: str, program: str) -> list[str]:
    """Why the program does not hold `engine` and only it. Empty if it does."""
    with open(program, "rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as bytes_:
        found = [name for name, text in TEXTS.items() if text.search(bytes_)]
    reasons = []
    if engine not in found:
        reasons.append(f"{program} holds no text of {engine}")
    reasons.extend(f"{program} holds {name}, and the engine is to be {engine}" for name in found if name != engine)
    return reasons


def self_test() -> None:
    def manifest(names: str) -> str:
        return f"[features]\ndefault = []\nwindow = []\n{names}"

    both = manifest("spidermonkey = []\nboa = []\n")
    assert features("spidermonkey", both) == "window,spidermonkey"
    assert features("boa", both) == "window,boa"
    # Before the engine was a feature (v0.5.1).
    assert features("spidermonkey", manifest("")) == ""
    for engine, text in [("boa", manifest("")), ("boa", manifest("spidermonkey = []\n"))]:
        try:
            features(engine, text)
        except ValueError:
            pass
        else:
            raise AssertionError(f"no error for {engine} with {text!r}")

    samples = {
        "boa": [rb"C:\git\checkouts\boa-0\554f5a7\core\engine\src\lib.rs", b"/boa-0/554f5a7/core/engine/src/vm.rs"],
        "spidermonkey": [b"self-hosted", b"mozjs_sys"],
    }
    with tempfile.TemporaryDirectory() as folder:
        program = os.path.join(folder, "program")

        def reasons(engine: str, content: bytes) -> list[str]:
            with open(program, "wb") as file:
                file.write(b"\0MZ\0" + content + b"\0")
            return wrong(engine, program)

        for engine, other in [("boa", "spidermonkey"), ("spidermonkey", "boa")]:
            for own in samples[engine]:
                assert reasons(engine, own) == [], (engine, own)
                # The other engine alone, and both at once.
                assert len(reasons(other, own)) == 2, (other, own)
                for foreign in samples[other]:
                    assert len(reasons(engine, own + foreign)) == 1, (engine, own, foreign)
            assert len(reasons(engine, b"neither")) == 1
    print("release_engine: self-test passed")


def main(arguments: list[str]) -> int:
    if arguments == ["--self-test"]:
        self_test()
        return 0
    if len(arguments) < 3 or arguments[0] not in ("features", "holds") or arguments[1] not in TEXTS:
        print(__doc__, file=sys.stderr)
        return 2
    command, engine, paths = arguments[0], arguments[1], arguments[2:]
    if command == "features":
        with open(paths[0], encoding="utf-8") as file:
            try:
                print(features(engine, file.read()))
            except ValueError as error:
                print(f"error: {error}.", file=sys.stderr)
                return 1
        return 0
    reasons = [reason for program in paths for reason in wrong(engine, program)]
    for reason in reasons:
        print(f"error: {reason}.", file=sys.stderr)
    if not reasons:
        print(f"{', '.join(paths)}: {engine}, and not the other engine")
    return 1 if reasons else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
