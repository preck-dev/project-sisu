# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Helper of probe2041.sh: watches the raw log, or counts the results of the test."""

import json
import os
import subprocess
import sys
import time

TEST = "/import-maps/data-driven/resolving.html?scopes-exact-vs-prefix.json"


def entries(lines):
    for line in lines:
        try:
            yield json.loads(line)
        except ValueError:
            pass


def count(path):
    results, durations, started = {}, [], 0
    with open(path, errors="replace") as log:
        for entry in entries(line for line in log if "scopes-exact-vs-prefix" in line):
            if entry.get("test") != TEST:
                continue
            if entry["action"] == "test_start":
                started = entry["time"]
            elif entry["action"] == "test_end":
                results[entry["status"]] = results.get(entry["status"], 0) + 1
                durations.append((entry["time"] - started) / 1000)
    longest = max(durations, default=0)
    print(f"{os.path.basename(path)}: {results}, longest {longest:.1f} s\n")


def dump(directory, number):
    pids = subprocess.run(["pgrep", "-f", "servoshell"], capture_output=True, text=True).stdout.split()
    with open(os.path.join(directory, f"stacks-{number}.txt"), "w") as out:
        for pid in pids:
            for command in (
                ["ps", "-L", "-o", "pid,tid,stat,pcpu,time,wchan:30,comm", "-p", pid],
                ["sudo", "timeout", "90", "gdb", "-p", pid, "-batch", "-ex", "thread apply all bt 60"],
            ):
                out.write(f"\n=== {' '.join(command)}\n")
                out.flush()
                subprocess.run(command, stdout=out, stderr=subprocess.STDOUT)


def watch(directory):
    path, position, running, dumps = None, 0, {}, 0
    while True:
        time.sleep(1)
        try:
            with open(os.path.join(directory, "current")) as current:
                name = current.read().strip()
            if name != path:
                path, position, running = name, 0, {}
            with open(path, "rb") as log:
                log.seek(position)
                data = log.read()
        except OSError:
            continue
        data = data[: data.rfind(b"\n") + 1]
        position += len(data)
        for entry in entries(data.splitlines()):
            if entry.get("action") == "test_start":
                running[entry["thread"]] = (entry["test"], time.time())
            elif entry.get("action") == "test_end":
                running.pop(entry["thread"], None)
        for thread, (test, since) in list(running.items()):
            if test == TEST and time.time() - since > 15 and dumps < 3:
                dumps += 1
                print(f"the test stands still, dump {dumps}", flush=True)
                dump(directory, f"{os.path.basename(path)}-{dumps}")
                del running[thread]


if __name__ == "__main__":
    if sys.argv[1] == "--count":
        count(sys.argv[2])
    else:
        watch(sys.argv[1])
