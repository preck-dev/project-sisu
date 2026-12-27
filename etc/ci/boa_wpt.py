# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Web platform tests on the Boa build, as a ratchet (issue #627, docs/checks.md, "Web platform tests on Boa").

Usage, from the root of a checkout with a built servoshell (`./mach build --features boa`):

    python3 etc/ci/boa_wpt.py run [--logs DIR]     run the tests and compare them with the list
    python3 etc/ci/boa_wpt.py check LOG            compare a raw log (`./mach test-wpt --log-raw`) with the list
    python3 etc/ci/boa_wpt.py update LOG [LOG ...] write the list from raw logs of complete runs
    python3 etc/ci/boa_wpt.py --self-test

The list names what fails on Boa. It is one file for each directory of DIRECTORIES,
tests/boa/wpt/failures/<directory>.txt (`dom/events` has `failures/dom/events.txt`), so that two branches that work on
different directories do not change the same file. A line is in the file of its test's directory; a directory of which
nothing fails has no file. `tests/wpt/meta` describes SpiderMonkey and is not asked what to expect. A line is

    STATUS /test/id                  the test itself (its harness) does not end with OK or PASS
    STATUS /test/id "subtest name"   the subtest does not pass; the name is a JSON string
    FLAKY ...                        either result passes; for a test, with all its subtests

A test that ends in CRASH or TIMEOUT has one line, for itself: which subtests it reported before it ended is chance.

The comparison fails on a failure that is not listed, on a crash where no crash is listed, on a listed line that
passes or is not reported, and on a run that did not end. `run` first runs the tests that differ a second time: what
does not differ again is printed as a warning and does not fail.
"""

import argparse
import json
import os
import pathlib
import subprocess
import sys
import tempfile

DIRECTORIES = (
    "console",
    "html/webappapis/timers",
    "dom/events",
    "dom/nodes",
    "content-security-policy/wasm-unsafe-eval",
)
PROCESSES = 4
EXPECTED = os.path.join("tests", "boa", "wpt", "failures")
# More tests than this that differ are a real change, not chance: they are not run again.
RERUN_AT_MOST = 40
# The results of a test or a subtest that are not a failure. SKIP is a test that the runner did not run.
PASSING = ("OK", "PASS", "SKIP")
# A test that ended like this reported some of its subtests or none.
CUT_SHORT = ("CRASH", "TIMEOUT")
FLAKY = "FLAKY"

HEADER = """\
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The web platform tests and subtests that fail on the Boa build (issue #627). Read and written by
# etc/ci/boa_wpt.py, which says what a line means; docs/checks.md, "Web platform tests on Boa".
"""


class Incomplete(Exception):
    """A log that is not of a whole run, so that nothing can be said from it."""


def read_log(lines):
    """The results of a raw log: {test: (status, {subtest: status})}."""
    listed, ended, subtests, results = set(), False, {}, {}
    for line in lines:
        try:
            entry = json.loads(line)
        except ValueError:
            # The last line of a runner that was ended.
            continue
        action = entry.get("action")
        if action == "suite_start":
            tests = entry.get("tests", {})
            for group in tests.values() if isinstance(tests, dict) else [tests]:
                listed.update(group)
        elif action == "suite_end":
            ended = True
        elif action == "test_start":
            subtests[entry["test"]] = {}
        elif action == "test_status":
            reported = subtests.setdefault(entry["test"], {})
            # Two subtests may have one name: a failure of either counts.
            if reported.get(entry["subtest"], "PASS") in PASSING:
                reported[entry["subtest"]] = entry["status"]
        elif action == "test_end":
            results[entry["test"]] = (entry["status"], subtests.pop(entry["test"], {}))
    if not ended:
        raise Incomplete("the run did not end (no suite_end in the log)")
    if not results:
        raise Incomplete("no test ran")
    missing = sorted(listed - set(results))
    if missing:
        raise Incomplete(f"{len(missing)} tests of the run have no result, the first: {missing[0]}")
    return results


def failures(results):
    """The lines of the list that these results ask for: {(test, subtest or None): status}."""
    lines = {}
    for test, (status, subtests) in results.items():
        if status not in PASSING:
            lines[(test, None)] = status
        if status not in CUT_SHORT:
            for name, result in subtests.items():
                if result not in PASSING:
                    lines[(test, name)] = result
    return lines


def format_line(key, status):
    test, subtest = key
    return f"{status} {test}" if subtest is None else f"{status} {test} {json.dumps(subtest)}"


def parse_list(text):
    """The list: {(test, subtest or None): status}."""
    lines = {}
    for number, line in enumerate(text.splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        status, _, rest = line.partition(" ")
        test, quote, name = rest.partition(' "')
        if not test.startswith("/") or not status.isupper():
            raise ValueError(f'line {number} of the list is not `STATUS /test` or `STATUS /test "subtest"`')
        key = (test, json.loads('"' + name) if quote else None)
        if key in lines:
            raise ValueError(f"line {number} of the list names a test or subtest a second time")
        lines[key] = status
    return lines


def compare(expected, results):
    """What differs from the list: [(test, message)]."""
    actual = failures(results)
    # A test line that is FLAKY stands for the test with everything in it.
    flaky_tests = {test for (test, subtest), status in expected.items() if subtest is None and status == FLAKY}
    differences = []
    for key, status in actual.items():
        listed = expected.get(key)
        if key[0] in flaky_tests:
            continue
        if status == "CRASH" and listed != "CRASH":
            differences.append((key[0], f"new crash: {format_line(key, status)}"))
        elif listed is None:
            differences.append((key[0], f"new failure: {format_line(key, status)}"))
    for key, listed in expected.items():
        test, subtest = key
        if listed == FLAKY or test in flaky_tests or key in actual:
            continue
        if test not in results:
            differences.append((test, f"listed but not run: {format_line(key, listed)}"))
            continue
        status, subtests = results[test]
        if subtest is None:
            differences.append((test, f"listed but passes: {format_line(key, listed)}"))
        # A test that was cut short has its own line, new or listed, which says enough.
        elif status not in CUT_SHORT:
            what = "passes" if subtests.get(subtest) in PASSING else "is not reported"
            differences.append((test, f"listed but {what}: {format_line(key, listed)}"))
    return differences


def judge(expected, first, again=None):
    """What fails the check, and what differed in the first run only."""
    differences = compare(expected, first)
    if again is None:
        return differences, []
    differed = {test for test, _ in differences}
    second = compare(expected, {**first, **{test: again[test] for test in differed if test in again}})
    second_messages = {message for _, message in second}
    # A difference of the second run counts, and so does one of the first whose test was not run again.
    failed = [(t, m) for t, m in second if t in again] + [(t, m) for t, m in differences if t not in again]
    forgiven = [(t, m) for t, m in differences if t in again and m not in second_messages]
    return failed, forgiven


def new_list(logs, old):
    """The list for these runs. What the runs do not agree on is FLAKY, and what was FLAKY stays so."""
    tables = [failures(results) for results in logs]
    keys = set().union(*tables)
    lines = {key: status for key, status in old.items() if status == FLAKY}
    flaky_tests = {test for test, subtest in lines if subtest is None}
    for test, subtest in sorted(keys, key=lambda k: (k[0], k[1] is not None, k[1] or "")):
        if subtest is not None:
            continue
        statuses = {table.get((test, None)) for table in tables}
        # A test that ended differently: in one run it passed, or crashed, or was cut short, and not in another.
        if len({(s is None, s == "CRASH", s == "TIMEOUT") for s in statuses}) > 1:
            flaky_tests.add(test)
            lines[(test, None)] = FLAKY
    for key in keys:
        if key[0] in flaky_tests or key in lines:
            continue
        statuses = [table.get(key) for table in tables]
        lines[key] = FLAKY if None in statuses else tables[0][key]
    return {k: v for k, v in lines.items() if k[1] is None or k[0] not in flaky_tests}


def directory_of(test):
    """The directory of DIRECTORIES that a test is in, or None."""
    return max((d for d in DIRECTORIES if test.startswith(f"/{d}/")), key=len, default=None)


def list_files(folder):
    """The files of the list that there are: {directory: path}."""
    files = {}
    for root, _, names in os.walk(folder):
        for name in names:
            if name.endswith(".txt"):
                path = os.path.join(root, name)
                files[os.path.relpath(path, folder)[: -len(".txt")].replace(os.sep, "/")] = path
    return dict(sorted(files.items()))


def write_list(folder, lines):
    """Writes each line into the file of its directory, and removes the file of a directory without a line."""
    parts = {}
    for key in sorted(lines, key=lambda k: (k[0], k[1] is not None, k[1] or "")):
        directory = directory_of(key[0])
        if directory is None:
            raise ValueError(f"{key[0]} is in none of the directories of the list ({', '.join(DIRECTORIES)})")
        parts.setdefault(directory, []).append(format_line(key, lines[key]) + "\n")
    for directory, path in list_files(folder).items():
        if directory not in parts:
            os.remove(path)
    for directory, part in parts.items():
        path = os.path.join(folder, *directory.split("/")) + ".txt"
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="\n") as file:
            file.write(HEADER + "\n" + "".join(part))


def load_log(path):
    with open(path, encoding="utf-8", errors="replace") as file:
        return read_log(file)


def load_list(folder):
    """The lines of all the files of the list. A directory without a file has none."""
    lines = {}
    for directory, path in list_files(folder).items():
        with open(path, encoding="utf-8") as file:
            try:
                part = parse_list(file.read())
            except ValueError as error:
                raise ValueError(f"{path}: {error}") from error
        for key, status in part.items():
            if directory_of(key[0]) != directory:
                raise ValueError(f"{path}: a line in the wrong file: {format_line(key, status)}")
            lines[key] = status
    return lines


def run_tests(logs, name, tests):
    """Runs `./mach test-wpt` and gives the results. Its own exit code is not asked: it compares with SpiderMonkey."""
    log = os.path.join(logs, f"{name}.raw.log")
    output = os.path.join(logs, f"{name}.output.txt")
    if os.path.exists(log):
        os.remove(log)
    command = ["./mach", "test-wpt", "--processes", str(PROCESSES), "--log-raw", log, *tests]
    print(" ".join(command[:6]) + f" ({len(tests)} paths)", flush=True)
    with open(output, "w") as file:
        code = subprocess.run(command, stdout=file, stderr=subprocess.STDOUT).returncode
    try:
        return load_log(log)
    except (OSError, Incomplete) as error:
        with open(output, errors="replace") as file:
            print("".join(file.readlines()[-60:]))
        raise Incomplete(f"{name}: {error}; `./mach test-wpt` ended with {code}") from error


def report(failed, forgiven, results, expected):
    statuses = {}
    for status, _ in results.values():
        statuses[status] = statuses.get(status, 0) + 1
    subtests = [result for _, reported in results.values() for result in reported.values()]
    print(f"Tests: {len(results)} ({', '.join(f'{v} {k}' for k, v in sorted(statuses.items()))})")
    print(f"Subtests: {sum(result == 'PASS' for result in subtests)} passed of {len(subtests)} reported")
    print(f"Lines in the list: {len(expected)}, {sum(s == FLAKY for s in expected.values())} of them FLAKY")
    for _, message in forgiven:
        print(f"::warning title=Differed once on Boa::{message}")
    for _, message in failed:
        print(f"error: {message}")
    if failed:
        print(
            f"{len(failed)} differences from {EXPECTED}. A line that passes is taken out of the list; a new failure "
            "is mended, or added to the list with the reason in the pull request."
        )
        return 1
    print("The tests are as the list says.")
    return 0


def run(arguments):
    logs = os.path.abspath(arguments.logs)
    os.makedirs(logs, exist_ok=True)
    expected = load_list(arguments.expected)
    first = run_tests(logs, "first", list(DIRECTORIES))
    differences = compare(expected, first)
    differed = sorted({test for test, _ in differences})
    again = None
    if 0 < len(differed) <= RERUN_AT_MOST:
        # Said now: a second run that does not end leaves no report.
        for _, message in differences:
            print(f"first run: {message}")
        print(f"{len(differed)} tests differ from the list; they are run again.", flush=True)
        again = run_tests(logs, "again", differed)
    failed, forgiven = judge(expected, first, again)
    return report(failed, forgiven, first, expected)


def self_test():
    failed = []

    def expect(what, got, wanted):
        if got != wanted:
            failed.append(f"{what}: got {got!r}, wanted {wanted!r}")

    def log(tests, end=True, listed=None):
        """A raw log of tests given as {test: (status, {subtest: status})}."""
        entries = [{"action": "suite_start", "tests": {"/a": listed if listed is not None else list(tests)}}]
        for test, (status, subtests) in tests.items():
            entries.append({"action": "test_start", "test": test})
            for name, result in subtests.items():
                entries.append({"action": "test_status", "test": test, "subtest": name, "status": result})
            entries.append({"action": "test_end", "test": test, "status": status})
        if end:
            entries.append({"action": "suite_end"})
        return [json.dumps(entry) for entry in entries] + ['{"action": "te']

    def results(tests):
        return read_log(log(tests))

    def refused(lines):
        try:
            read_log(lines)
        except Incomplete:
            return True
        return False

    good = {"/a.html": ("OK", {"x": "PASS", "y": "FAIL"})}
    expect("a log", results(good), good)
    expect("no end", refused(log(good, end=False)), True)
    expect("a test without a result", refused(log(good, listed=["/a.html", "/b.html"])), True)
    expect("no test", refused(log({})), True)
    twice = log(good)
    twice.insert(2, json.dumps({"action": "test_status", "test": "/a.html", "subtest": "y", "status": "PASS"}))
    expect("one name twice", read_log(twice)["/a.html"][1]["y"], "FAIL")
    twice.insert(5, json.dumps({"action": "test_status", "test": "/a.html", "subtest": "y", "status": "PASS"}))
    expect("one name, passing last", read_log(twice)["/a.html"][1]["y"], "FAIL")

    odd = 'a "quoted" \\ name\nwith a line break and é '
    table = {("/a.html?x", None): "TIMEOUT", ("/a.html?x", odd): "FAIL", ("/b.html", ""): "NOTRUN"}
    text = "# comment\n\n" + "".join(format_line(key, status) + "\n" for key, status in table.items())
    expect("the list, written and read", parse_list(text), table)
    for bad in ("FAIL a.html", "fail /a.html", "FAIL /a.html\nFAIL /a.html"):
        try:
            parse_list(bad)
            failed.append(f"the list took {bad!r}")
        except ValueError:
            pass

    y = ("/a.html", "y")
    listed = {y: "FAIL"}

    def kinds(expected, tests):
        return sorted(message.split(":")[0] for _, message in compare(expected, results(tests)))

    def one(status, **subtests):
        return {"/a.html": (status, subtests)}

    expect("as listed", kinds(listed, one("OK", x="PASS", y="FAIL")), [])
    expect("fails in another way", kinds(listed, one("OK", y="TIMEOUT")), [])
    expect("a new failure", kinds(listed, one("OK", x="FAIL", y="FAIL")), ["new failure"])
    expect("a new failing test", kinds(listed, one("ERROR", y="FAIL")), ["new failure"])
    expect("a listed line that passes", kinds(listed, one("OK", y="PASS")), ["listed but passes"])
    expect("a listed subtest that is gone", kinds(listed, one("OK", x="PASS")), ["listed but is not reported"])
    expect("a listed test that did not run", kinds(listed, {"/b.html": ("OK", {})}), ["listed but not run"])
    test_line = {("/a.html", None): "TIMEOUT"}
    expect("a listed test that passes", kinds(test_line, one("OK")), ["listed but passes"])
    expect("a listed test that is skipped", kinds(test_line, one("SKIP")), ["listed but passes"])
    expect("a new crash", kinds({}, one("CRASH")), ["new crash"])
    expect("a listed failure that crashes", kinds({("/a.html", None): "ERROR"}, one("CRASH")), ["new crash"])
    expect("a listed crash", kinds({("/a.html", None): "CRASH"}, one("CRASH", x="FAIL")), [])
    expect("a listed crash that times out", kinds({("/a.html", None): "CRASH"}, one("TIMEOUT")), [])
    expect("cut short", kinds(test_line, one("TIMEOUT", x="FAIL", y="NOTRUN")), [])
    expect("a subtest of a test cut short", kinds(listed, one("TIMEOUT")), ["new failure"])
    expect("a flaky subtest fails", kinds({y: FLAKY}, one("OK", y="FAIL")), [])
    expect("a flaky subtest passes", kinds({y: FLAKY}, one("OK", y="PASS")), [])
    expect("beside a flaky subtest", kinds({y: FLAKY}, one("OK", x="FAIL")), ["new failure"])
    whole = {("/a.html", None): FLAKY}
    expect("a flaky test crashes", kinds(whole, one("CRASH")), [])
    expect("a flaky test fails inside", kinds(whole, one("OK", x="FAIL")), [])
    expect("a flaky test passes", kinds(whole, one("OK")), [])

    bad = results(one("OK", x="FAIL", y="FAIL"))
    fine = results(one("OK", x="PASS", y="FAIL"))
    expect("differs twice", len(judge(listed, bad, bad)[0]), 1)
    expect("differs once", [len(part) for part in judge(listed, bad, fine)], [0, 1])
    expect("not run again", len(judge(listed, bad, {})[0]), 1)
    expect("no second run", len(judge(listed, bad)[0]), 1)
    other = results(one("OK", z="FAIL", y="FAIL"))
    expect("another difference the second time", [len(part) for part in judge(listed, bad, other)], [1, 1])

    def made(*runs, old=None):
        return new_list([results(tests) for tests in runs], old or {})

    expect("one run", made(one("OK", x="PASS", y="FAIL")), {y: "FAIL"})
    expect("runs that agree", made(one("OK", y="FAIL"), one("OK", y="FAIL")), {y: "FAIL"})
    expect("a subtest that differs", made(one("OK", y="FAIL"), one("OK", y="PASS")), {y: FLAKY})
    expect("cut short in one run", made(one("OK", y="FAIL"), one("TIMEOUT")), whole)
    expect("a crash in one run", made(one("ERROR"), one("CRASH")), whole)
    expect("a harness that fails in one run", made(one("ERROR"), one("OK")), whole)
    expect("what was flaky", made(one("OK", y="PASS"), old={y: FLAKY, ("/b.html", None): "FAIL"}), {y: FLAKY})
    expect("a flaky test stays one line", made(one("OK", y="FAIL"), old=whole), whole)

    def files(folder):
        return {name: parse_list(pathlib.Path(path).read_text("utf-8")) for name, path in list_files(folder).items()}

    def error_of(function, *arguments):
        try:
            function(*arguments)
        except ValueError as error:
            return str(error)
        return ""

    events = ("/dom/events/a.html", None)
    nodes = ("/dom/nodes/b.html", "y")
    console = ("/console/c.html", None)
    with tempfile.TemporaryDirectory() as folder:
        expect("no file at all", load_list(folder), {})
        expect("no folder", load_list(os.path.join(folder, "none")), {})
        write_list(folder, {events: "ERROR", nodes: "FAIL"})
        expect(
            "a file for each directory", files(folder), {"dom/events": {events: "ERROR"}, "dom/nodes": {nodes: "FAIL"}}
        )
        expect("a directory without a file", load_list(folder), {events: "ERROR", nodes: "FAIL"})
        write_list(folder, {console: "ERROR", nodes: "FAIL"})
        expect("a directory of which nothing fails", sorted(files(folder)), ["console", "dom/nodes"])
        outside = error_of(write_list, folder, {("/dom/other.html", None): "FAIL"})
        expect("a test outside the directories", "none of the directories" in outside, True)
        expect("nothing is written then", load_list(folder), {console: "ERROR", nodes: "FAIL"})
        for name in ("console", "dom/events", "dom/other"):
            path = pathlib.Path(folder, name + ".txt")
            path.parent.mkdir(parents=True, exist_ok=True)
            before = path.read_text("utf-8") if path.exists() else None
            path.write_text("FAIL /dom/nodes/d.html\n", "utf-8")
            expect(f"a line in the wrong file, {name}", "wrong file" in error_of(load_list, folder), True)
            path.write_text(before, "utf-8") if before is not None else path.unlink()

    for failure in failed:
        print(f"self-test failed: {failure}")
    if not failed:
        print("self-test passed")
    return 1 if failed else 0


def main():
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--expected", default=EXPECTED)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("run").add_argument("--logs", default=os.path.join("target", "boa-wpt"))
    commands.add_parser("check").add_argument("log")
    commands.add_parser("update").add_argument("log", nargs="+")
    arguments = parser.parse_args()
    try:
        if arguments.command == "run":
            return run(arguments)
        if arguments.command == "check":
            results = load_log(arguments.log)
            expected = load_list(arguments.expected)
            return report(*judge(expected, results), results, expected)
        old = load_list(arguments.expected)
        lines = new_list([load_log(path) for path in arguments.log], old)
        write_list(arguments.expected, lines)
        print(f"{arguments.expected}: {len(lines)} lines, {sum(s == FLAKY for s in lines.values())} of them FLAKY")
        return 0
    except (Incomplete, OSError, ValueError) as error:
        print(f"error: {error}")
        return 1


if __name__ == "__main__":
    sys.exit(main())
