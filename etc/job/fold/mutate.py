# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Takes one rule out at a time and runs the tests.

mutate.py LIST TREE TARGET_DIR|- [WORKERS]    LIST sets MUTANTS (name, file, old, new) and TESTS (arguments of
`cargo test`). TREE stays as it is; each worker has a copy. With - it only looks whether the texts are there.
"""
import concurrent.futures
import os
import re
import resource
import runpy
import shutil
import signal
import subprocess
import sys

listing, tree, target = sys.argv[1:4]
workers = int(sys.argv[4]) if len(sys.argv) > 4 else 4
found = runpy.run_path(listing)
MUTANTS, TESTS = [("nothing changed", found["MUTANTS"][0][1], "", ""), *found["MUTANTS"]], found["TESTS"]

wrong = []
for name, path, old, _ in MUTANTS[1:]:
    count = open(f"{tree}/{path}", encoding="utf-8").read().count(old)
    if count != 1:
        wrong.append(f"{name}: found {count} times")
if wrong:
    sys.exit("\n".join(wrong))
if target == "-":
    print(f"{len(MUTANTS)} mutants fit")
    sys.exit()


def limited():
    resource.setrlimit(resource.RLIMIT_AS, (int(os.environ.get("LIMIT", 8)) << 30,) * 2)


def run(command, timeout, **options):
    process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True,
                               preexec_fn=limited, **options)
    try:
        out, err = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.communicate()
        raise
    return process.returncode, out + err


def one(copy, number, name, path, old, new):
    original = open(f"{tree}/{path}", encoding="utf-8").read()
    with open(f"{copy}/tree/{path}", "w", encoding="utf-8") as file:
        file.write(original.replace(old, new) if old else original)
    failed, out, status = [], "", 0
    for tests in TESTS:
        try:
            code, text = run(["cargo", "test", "--offline", "--no-fail-fast", *tests], cwd=f"{copy}/tree",
                             env={**os.environ, "CARGO_TARGET_DIR": f"{copy}/target", "RUSTFLAGS": "-Awarnings"},
                             text=True, errors="replace", timeout=1500)
            out += text
            status |= code
        except subprocess.TimeoutExpired:
            failed.append("does-not-end")
    with open(f"{copy}/tree/{path}", "w", encoding="utf-8") as file:
        file.write(original)
    failed += re.findall(r"^test (\S+) \.\.\. FAILED", out, re.M)
    if "could not compile" in out:
        verdict = "DOES NOT COMPILE " + str(re.findall(r"^error.*", out, re.M)[:1])
    elif failed:
        verdict = "caught by " + ", ".join(sorted({test.split("::")[-1] for test in failed}))
    elif status:
        verdict = "caught: the process ended " + str(re.findall(r"signal: \d+[^)]*", out)[:1])
    else:
        verdict = "NO TEST FAILS"
    print(f"{number}\t{verdict}\t{name}", flush=True)
    return verdict


def work(slot):
    copy = f"{target}/mutants-{slot}"
    if not os.path.exists(f"{copy}/tree"):
        os.makedirs(copy, exist_ok=True)
        shutil.copytree(tree, f"{copy}/tree", ignore=shutil.ignore_patterns(".git", "target"))
    results = []
    while True:
        try:
            number, mutant = queue.pop(0)
        except IndexError:
            return results
        results.append(one(copy, number, *mutant))


# With a test that fails anyway, every mutant would count as caught.
queue = list(enumerate(MUTANTS))
if os.environ.get("ONLY"):
    only = {0, *(int(number) for number in os.environ["ONLY"].split(","))}
    queue = [entry for entry in queue if entry[0] in only]
first = queue.pop(0)
os.makedirs(f"{target}/mutants-0", exist_ok=True)
if not os.path.exists(f"{target}/mutants-0/tree"):
    shutil.copytree(tree, f"{target}/mutants-0/tree", ignore=shutil.ignore_patterns(".git", "target"))
if one(f"{target}/mutants-0", first[0], *first[1]) != "NO TEST FAILS":
    sys.exit("the unchanged tree does not pass: stop")
total = len(queue)
with concurrent.futures.ThreadPoolExecutor(workers) as pool:
    all_results = [verdict for results in pool.map(work, range(workers)) for verdict in results]
print(f"{total} mutants, {all_results.count('NO TEST FAILS')} survive")
