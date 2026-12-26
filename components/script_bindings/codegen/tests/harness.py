# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What the tests of the binding generator share: running `run.py`, reading its output, and the golden files.

The output depends on the order of the WebIDL files and on Python's hash seed, so every run passes
`--sort-webidls` and `PYTHONHASHSEED=0` to the generator.
"""

import atexit
import difflib
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CODEGEN = os.path.dirname(HERE)
SCRIPT_BINDINGS = os.path.dirname(CODEGEN)
RUN_PY = os.path.join(CODEGEN, "run.py")
GOLDEN = os.path.join(HERE, "golden")
SUFFIX = ".golden"

_temporary = tempfile.TemporaryDirectory(prefix="generator-tests-")
atexit.register(_temporary.cleanup)
_runs: dict[str, dict[str, str]] = {}

# The Cargo features of `script_bindings` that the WebIDL files are cut by (`// skip-unless`). A build of the
# browser with all of them has all the files of `webidls/`.
CARGO_FEATURES = (
    "BLUETOOTH",
    "DEVTOOLS",
    "GAMEPAD",
    "SUBTLECRYPTO",
    "TESTBINDING",
    "WEBGL",
    "WEBGPU",
    "WEBXR",
)


def generate(engine: str, label: str, webidls: str, conf: str, all_features: bool = False) -> dict[str, str]:
    """Runs the generator and returns the text of each file, by path below the output directory.

    A run is made once for each label. The page of supported APIs, which `run.py` writes four directories above
    the output directory, as the build does, is in the result as `doc/apis.html`.
    """
    if label in _runs:
        return _runs[label]
    root = os.path.join(_temporary.name, label)
    out_dir = os.path.join(root, "target", "debug", "build", "style", "out")
    os.makedirs(out_dir)
    css_properties = os.path.join(root, "css-properties.json")
    with open(css_properties, "w", encoding="utf-8") as file:
        file.write("{}")
    environment = dict(os.environ, PYTHONHASHSEED="0", PYTHONDONTWRITEBYTECODE="1")
    for name in list(environment):
        if name.startswith("CARGO_FEATURE_"):
            del environment[name]
    if all_features:
        for feature in CARGO_FEATURES:
            environment[f"CARGO_FEATURE_{feature}"] = "1"
    command = [
        sys.executable,
        RUN_PY,
        "--engine",
        engine,
        "--sort-webidls",
        "--webidls",
        webidls,
        "--conf",
        conf,
        css_properties,
        out_dir,
    ]
    result = subprocess.run(command, env=environment, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise AssertionError(f"{' '.join(command)} failed with {result.returncode}:\n{result.stdout}{result.stderr}")

    files = {}
    for directory, directories, names in os.walk(out_dir):
        if directory == out_dir and "cache" in directories:
            directories.remove("cache")  # the parser's tables, not the generator's output
        for name in names:
            path = os.path.join(directory, name)
            with open(path, encoding="utf-8", newline="") as file:
                files[os.path.relpath(path, out_dir).replace(os.sep, "/")] = file.read()
    with open(os.path.join(root, "target", "doc", "apis.html"), encoding="utf-8", newline="") as file:
        files["doc/apis.html"] = file.read()
    _runs[label] = files
    return files


def generate_small_set(engine: str, label: str | None = None) -> dict[str, str]:
    """The output of a back end on the small set of `webidls/`, with `Bindings.conf` of this directory."""
    return generate(engine, label or engine, os.path.join(HERE, "webidls"), os.path.join(HERE, "Bindings.conf"))


def generate_real_set(engine: str) -> dict[str, str]:
    """The output of a back end on the 589 WebIDL files of `script_bindings`, with every Cargo feature on.

    The attributes that the build adds to `CSSStyleProperties` from Stylo's `css-properties.json` are left out.
    """
    return generate(
        engine,
        f"real-{engine}",
        os.path.join(SCRIPT_BINDINGS, "webidls"),
        os.path.join(CODEGEN, "Bindings.conf"),
        all_features=True,
    )


def generate_shared_set(engine: str) -> dict[str, str]:
    """`generate_real_set` without the files that are for Boa only (`skip-unless ENGINE_BOA`): what both engines
    are given, for the tests that compare their outputs."""
    webidls = os.path.join(_temporary.name, "shared-webidls")
    if not os.path.exists(webidls):
        os.makedirs(webidls)
        source = os.path.join(SCRIPT_BINDINGS, "webidls")
        for name in os.listdir(source):
            with open(os.path.join(source, name), encoding="utf-8") as file:
                if "// skip-unless ENGINE_BOA\n" not in file.read():
                    shutil.copy(os.path.join(source, name), webidls)
    return generate(engine, f"shared-{engine}", webidls, os.path.join(CODEGEN, "Bindings.conf"), all_features=True)


def golden_files(engine: str) -> dict[str, str]:
    """The golden files of an engine, by the path of the output file that each is for."""
    base = os.path.join(GOLDEN, engine)
    files = {}
    for directory, _, names in os.walk(base):
        for name in names:
            path = os.path.join(directory, name)
            with open(path, encoding="utf-8", newline="") as file:
                files[os.path.relpath(path, base).replace(os.sep, "/").removesuffix(SUFFIX)] = file.read()
    return files


def write_golden_files(engine: str, files: dict[str, str]) -> None:
    base = os.path.join(GOLDEN, engine)
    shutil.rmtree(base, ignore_errors=True)
    for path, text in files.items():
        target = os.path.join(base, *path.split("/")) + SUFFIX
        os.makedirs(os.path.dirname(target), exist_ok=True)
        with open(target, "w", encoding="utf-8", newline="") as file:
            file.write(text)


def short_diff(expected: str, actual: str, name: str) -> str:
    lines = list(
        difflib.unified_diff(
            expected.splitlines(), actual.splitlines(), f"golden/{name}", f"output/{name}", lineterm="", n=1
        )
    )
    shown = lines[:40]
    if len(lines) > len(shown):
        shown.append(f"... and {len(lines) - len(shown)} more lines of difference")
    return "\n".join(shown)
