# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""`wasm/core/` of the web platform tests without the features that WebAssembly on Boa has off (issue #2092).

    python3 tests/boa/wasm-core/run.py patch                    change the harness and two limits, before the build
    python3 tests/boa/wasm-core/run.py compare SM.log BOA.log   figures from two raw logs
    python3 tests/boa/wasm-core/run.py check-harness            try the change with `node`

The harness that the tests share, `js/harness/async_index.js`, needs two features that are off, whatever a test
is about: it makes a 64-bit table for every file, and the modules with which it checks results in script declare
`anyref` and `eqref`, types of the garbage collection proposal. `patch` makes the table only where the engine can,
and gives those checking modules `externref` in their place.

The harness also makes a module and an instance for every result that it checks, thousands for one file, all in
one realm. Our limits of 1,000 instances in a realm and 1 GiB of compiled code end such a file early, so `patch`
raises the two for the run (milestone 8, section 7). Run both builds on the patched checkout:

    ./mach test-wpt --log-raw sm.log wasm/core
    ./mach test-wpt --log-raw boa.log --pref dom_webassembly_boa_enabled=true wasm/core

with `--timeout-multiplier 30`, and then `git checkout tests/wpt/tests/wasm preck/js/src/boa/wasm` to undo the change.
"""

import collections
import glob
import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
CORE = os.path.join(ROOT, "tests", "wpt", "tests", "wasm", "core", "js")
HARNESS = os.path.join(CORE, "harness", "async_index.js")

# Only a checking module imports `spectest.eq_ref` with a type of its own. A type section is changed byte for
# byte, so no length changes. A module under test is never touched.
WITHOUT_GC = r"""function withoutGc(bytes) {
  if (!bytes.includes("\x08spectest\x06eq_ref")) return bytes;
  const out = bytes.split("");
  let i = 8;
  const number = () => {
    let result = 0, shift = 0, byte;
    do { byte = bytes.charCodeAt(i++); result |= (byte & 127) << shift; shift += 7; } while (byte & 128);
    return result;
  };
  if (bytes.charCodeAt(i++) !== 1) return bytes;
  number();
  for (let types = number(); types > 0; types--) {
    if (bytes.charCodeAt(i++) !== 0x60) return bytes;
    for (let list = 0; list < 2; list++) {
      for (let values = number(); values > 0; values--, i++) {
        const type = bytes.charCodeAt(i);
        // any, eq
        if (type === 0x6e || type === 0x6d) out[i] = "\x6f";
      }
    }
  }
  return out.join("");
}

"""

TABLE64 = """      table64: new WebAssembly.Table({
        initial: 10n,
        maximum: 20n,
        element: "anyfunc",
        address: "i64"
      }),
"""
AFTER_SPECTEST = "    let handler = {\n"
TABLE64_IF_POSSIBLE = """    try {
      spectest.table64 = new WebAssembly.Table({
        initial: 10n,
        maximum: 20n,
        element: "anyfunc",
        address: "i64"
      });
    } catch (e) {}
"""
BINARY = "function binary(bytes) {\n"

LIMITS = os.path.join(ROOT, "preck", "js", "src", "boa", "wasm", "limits.rs")
RAISED = (
    ("const INSTANCES: usize = 1_000;\n", "const INSTANCES: usize = 1_000_000;\n"),
    ("const PROCESS_CODE: usize = 1 << 30;\n", "const PROCESS_CODE: usize = 1 << 40;\n"),
)

# The directories of `core/` whose subject is a feature that is off.
OFF = ("gc", "memory64")


def replaced(text, old, new, path=HARNESS):
    if text.count(old) != 1:
        sys.exit(f"{path}: expected once, found {text.count(old)} times: {old!r}")
    return text.replace(old, new)


def patched(text):
    text = replaced(text, TABLE64, "")
    text = replaced(text, AFTER_SPECTEST, TABLE64_IF_POSSIBLE + AFTER_SPECTEST)
    return replaced(text, BINARY, WITHOUT_GC + BINARY + "  bytes = withoutGc(bytes);\n")


def patch():
    with open(HARNESS) as file:
        text = file.read()
    with open(HARNESS, "w") as file:
        file.write(patched(text))
    with open(LIMITS) as file:
        text = file.read()
    for old, new in RAISED:
        text = replaced(text, old, new, LIMITS)
    with open(LIMITS, "w") as file:
        file.write(text)


# Every checking module of every test must be valid after the change; `node` decides.
CHECK = r"""
const fs = require("fs"), vm = require("vm");
const [harness, ...files] = process.argv.slice(1);
const source = fs.readFileSync(harness, "utf8");
const from = source.indexOf("function withoutGc"), to = source.indexOf("function binary(");
const withoutGc = vm.runInNewContext(source.slice(from, to) + "withoutGc");
let checking = 0, changed = 0, bad = [];
for (const file of files) {
  const module = bytes => {
    if (!bytes.includes("\x08spectest\x06eq_ref")) return;
    checking++;
    const out = withoutGc(bytes);
    if (out !== bytes) changed++;
    if (out.length !== bytes.length || !WebAssembly.validate(Buffer.from(out, "latin1"))) bad.push(file);
  };
  // The actions are functions that the harness calls later, and the checking modules are made in them.
  const act = (...args) => args.forEach(arg => typeof arg === "function" && arg());
  const sandbox = { module };
  for (const name of ["instance", "call", "exports", "register", "get", "run", "assert_return", "assert_trap",
      "assert_exception", "assert_exhaustion", "assert_invalid", "assert_malformed", "assert_invalid_custom",
      "assert_malformed_custom", "assert_unlinkable", "assert_uninstantiable", "reinitializeRegistry"]) sandbox[name] = act;
  for (const name of ["hostref", "externref", "hostsym"]) sandbox[name] = () => {};
  vm.runInNewContext(fs.readFileSync(file, "utf8"), sandbox);
}
console.log(JSON.stringify({ checking, changed, bad: [...new Set(bad)] }));
"""


def check_harness():
    with open(HARNESS) as file:
        text = file.read()
    import tempfile

    with tempfile.NamedTemporaryFile("w", suffix=".js") as file:
        file.write(text if "function withoutGc" in text else patched(text))
        file.flush()
        files = sorted(glob.glob(os.path.join(CORE, "**", "*.wast.js"), recursive=True))
        result = json.loads(subprocess.check_output(["node", "-e", CHECK, file.name, *files]))
    print(result)
    if result["bad"] or not result["changed"]:
        sys.exit("the harness change does not do what it says")


def load(path):
    """{test: (status, {subtest: status})} of a raw log, for `wasm/core/`."""
    tests = {}
    subtests = collections.defaultdict(dict)
    ended = False
    with open(path) as file:
        for line in file:
            entry = json.loads(line)
            action = entry.get("action")
            if action == "test_status":
                subtests[entry["test"]][entry["subtest"]] = entry["status"]
            elif action == "test_end":
                tests[entry["test"]] = (entry["status"], subtests[entry["test"]])
            elif action == "suite_end":
                ended = True
    if not ended:
        sys.exit(f"{path}: the run did not end")
    return tests


def compare(sm_path, boa_path):
    sm, boa = load(sm_path), load(boa_path)
    totals = collections.defaultdict(lambda: [0, 0, 0])
    short = []
    for test, (_, expected) in sorted(sm.items()):
        parts = test.split("/wasm/core/")[1].split("/")
        directory = parts[0] if len(parts) > 1 else "."
        status, got = boa.get(test, ("MISSING", {}))
        passed = [name for name, result in expected.items() if result == "PASS"]
        lost = [name for name in passed if got.get(name) != "PASS"]
        total = totals[directory]
        total[0] += 1
        total[1] += len(passed)
        total[2] += len(passed) - len(lost)
        if lost or status not in ("OK", "PASS"):
            short.append((test, status, len(passed), lost))
    print("| Directory | Files | SpiderMonkey passes | Boa passes of those |\n| --- | --- | --- | --- |")
    on = [0, 0, 0]
    for directory, total in sorted(totals.items()):
        off = directory in OFF
        print(f"| `{directory}`{' (off)' if off else ''} | {total[0]} | {total[1]} | {total[2]} |")
        if not off:
            on = [a + b for a, b in zip(on, total)]
    print(f"| Features that are on | {on[0]} | {on[1]} | {on[2]} |\n")
    print(f"Files of features that are on where Boa passes less or does not end:")
    for test, status, passed, lost in short:
        parts = test.split("/wasm/core/")[1]
        if parts.split("/")[0] not in OFF:
            print(f"{parts}: {status}, {len(lost)} of {passed} lost; first: {lost[:3]}")


if __name__ == "__main__":
    command = sys.argv[1:]
    if command == ["patch"]:
        patch()
    elif command == ["check-harness"]:
        check_harness()
    elif len(command) == 3 and command[0] == "compare":
        compare(*command[1:])
    else:
        sys.exit(__doc__)
