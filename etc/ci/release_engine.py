#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The engine that a release is built with (issue #2162, docs/checks.md, "Releases").

Usage: python3 etc/ci/release_engine.py <Cargo.toml of preck-shell>
       python3 etc/ci/release_engine.py --self-test

Prints `boa` or `spidermonkey`: the one of the two features that the window's `default` list names.
It fails if the list names none or both. A tag from before the engine was a feature has neither
`boa` nor `spidermonkey` among its features; it is built with SpiderMonkey.

The release workflow is the one that runs it, so that it asks in one place.
"""

import sys
import tomllib

ENGINES = ("boa", "spidermonkey")


def engine(manifest: str) -> str:
    """The engine of the manifest, or a `ValueError` that says why there is not exactly one."""
    features = tomllib.loads(manifest).get("features", {})
    if not any(name in features for name in ENGINES):
        return "spidermonkey"
    default = features.get("default", [])
    named = [name for name in ENGINES if name in default]
    if len(named) != 1:
        found = "both `boa` and `spidermonkey`" if named else "neither `boa` nor `spidermonkey`"
        raise ValueError(f"the default features {default} name {found}; a release has one engine")
    return named[0]


def self_test() -> None:
    def manifest(default: str) -> str:
        return f"[features]\ndefault = {default}\nspidermonkey = []\nboa = []\nwindow = []\n"

    assert engine(manifest('["window", "spidermonkey"]')) == "spidermonkey"
    assert engine(manifest('["window", "boa"]')) == "boa"
    # A list over several lines, with a comment that names the other engine.
    assert engine(manifest('[\n    "window",\n    # not "spidermonkey"\n    "boa",\n]')) == "boa"
    for default, found in [('["window"]', "neither"), ("[]", "neither"), ('[\n "boa",\n "spidermonkey",\n]', "both")]:
        try:
            engine(manifest(default))
        except ValueError as error:
            assert found in str(error), error
        else:
            raise AssertionError(f"no error for {default}")
    # Before the engine was a feature (v0.5.1).
    assert engine('[features]\ndefault = ["window"]\nwindow = []\n') == "spidermonkey"
    print("release_engine: self-test passed")


def main(arguments: list[str]) -> int:
    if arguments == ["--self-test"]:
        self_test()
        return 0
    if len(arguments) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    with open(arguments[0], encoding="utf-8") as file:
        try:
            print(engine(file.read()))
        except ValueError as error:
            print(f"error: {error}.", file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
