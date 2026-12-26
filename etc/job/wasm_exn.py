# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue #1953, WebAssembly tags and exceptions on Boa. Part 1: preck-js tests, Clippy, then each
# new rule of the engine taken out (a test must then fail). Part 2: the browser on Boa, its page
# test, and wasm/webapi/ and wasm/jsapi/ of the web platform tests with WebAssembly switched on.
import json
import os
import pathlib
import subprocess

WASM = pathlib.Path("preck/js/src/boa/wasm")
FEATURES = ["--no-default-features", "--features", "boa"]
MUTANTS = [
    ("no-carried-lookup", "bridge/exceptions.rs", "return Some(Left::Same(error));", "let _ = error;"),
    ("no-handler-count", "cost.rs", "=> counted.branches = counted.branches.saturating_add(handlers),", "=> {},"),
    ("no-thrown-arm-at-instantiate", "bridge.rs", "!error.is::<ThrownException>()", "true"),
    ("no-jstag-case", "bridge/exceptions.rs", "Some(value) if for_values =>", "Some(value) if for_values && false =>"),
    ("engine-errors-catchable", "bridge.rs", "if error.as_engine().is_none() &&", "if true &&"),
]
RESULTS = pathlib.Path(os.environ["JOB_RESULTS"])
RESULTS.mkdir(parents=True, exist_ok=True)
rows = []


def report(name, result):
    rows.append(f"| {name} | {result} |")
    (RESULTS / "summary.md").write_text("| run | result |\n| --- | --- |\n" + "\n".join(rows) + "\n")
    print(f"== {name}: {result}", flush=True)


def run(name, command, timeout):
    """Runs `command` into a log of its own and says whether it succeeded."""
    log = RESULTS / f"{name}.log"
    with log.open("w") as out:
        try:
            code = subprocess.run(command, stdout=out, stderr=subprocess.STDOUT, timeout=timeout).returncode
        except subprocess.TimeoutExpired:
            code = "timeout"
    print(log.read_text(errors="replace")[-6000:], flush=True)
    report(name, "passed" if code == 0 else f"failed ({code})")
    return code == 0


def engine():
    tests = ["cargo", "test", "--locked", "--no-fail-fast", "-p", "preck-js", *FEATURES]
    passed = run("tests", tests, 3600)
    run("clippy", ["cargo", "clippy", "--locked", "--all-targets", "-p", "preck-js", "-p", "preck-js-check",
                   *FEATURES, "--", "--deny", "warnings"], 1800)
    assert passed, "the unbroken tests do not pass"
    for name, file, old, new in MUTANTS:
        path = WASM / file
        original = path.read_text()
        assert original.count(old) == 1, f"{name}: {original.count(old)} matches"
        path.write_text(original.replace(old, new))
        assert path.read_text() != original, name
        run(f"mutant-{name} (must fail)", [*tests, "--lib", "--test", "wasm_exceptions"], 1800)
        path.write_text(original)


def browser():
    assert run("build", ["./mach", "build", "--locked", "--features", "boa"], 5400), "no build"
    run("page-test", ["python3", "tests/boa/wasm-compile/run.py", "target/debug/servoshell"], 600)
    raw = RESULTS / "wpt.raw.log"
    # Its exit code compares with SpiderMonkey's expectations, so only the raw log is read.
    run("wpt", ["./mach", "test-wpt", "--processes", "4", "--pref", "dom_webassembly_boa_enabled=true",
                "--log-raw", str(raw), "wasm/webapi", "wasm/jsapi"], 3600)
    counts, lines, ended = {}, [], False
    for text in raw.read_text().splitlines():
        entry = json.loads(text)
        action = entry.get("action")
        ended = ended or action == "suite_end"
        if action not in ("test_status", "test_end"):
            continue
        status = entry["status"]
        if action == "test_end" and status == "OK":
            continue
        count = counts.setdefault("/".join(entry["test"].split("/")[1:3]), [0, 0])
        if status == "PASS":
            count[0] += 1
            continue
        count[1] += 1
        message = " ".join((entry.get("message") or "").split())[:200]
        lines.append(f"{status}\t{entry['test']}\t{entry.get('subtest', '')}\t{message}")
    (RESULTS / "wpt-failures.tsv").write_text("\n".join(lines) + "\n")
    for directory, (good, bad) in sorted(counts.items()):
        report(directory, f"{good} passed, {bad} not")
    report("wpt run ended", str(ended))
    assert ended, "the run did not end"


if os.environ.get("JOB_PART") == "2":
    browser()
else:
    engine()
