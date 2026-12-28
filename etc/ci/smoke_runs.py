#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Run the runs of the headless smoke test side by side (issue #592).

Each run is `PROGRAM smoke`, with one option more for every run but `default`. Each starts its own
engines, with their own profiles and free ports, and looks only for the content processes of its
own engines, so they do not see each other. Most of a run is waiting, so together they take about
as long as the longest one.

The output of a run is kept and printed as one block when the run ends, so the lines of two runs
are never mixed. All runs are run to their end, also when one has failed, and the step fails if
any of them failed or had not ended in time.

Another check that mostly waits can run beside them: `--beside NAME COMMAND`, a command of
`bash`, with the same handling of its output, its failure and the time limit.

  smoke_runs.py PROGRAM RUN... [--beside NAME COMMAND]...
                                      RUN is `default`, `sandbox` or `single-process`
  smoke_runs.py PROGRAM --beside NAME COMMAND...
                                      no run of the smoke test, only the commands
  smoke_runs.py --self-test
"""

import os
import signal
import subprocess
import sys
import tempfile
import time

RUNS = {"default": [], "sandbox": ["--sandbox"], "single-process": ["--single-process"]}

# A run that has not ended by then is ended, and what it wrote until then is printed.
LIMIT = 20 * 60


def end(process):
    """End a run with everything that it has started."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"], capture_output=True, check=False)
    else:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    process.wait()


def run_together(commands, limit=LIMIT, out=None):
    """Run the (name, command) pairs at the same time. Returns the names of those that failed."""
    out = out or sys.stdout.buffer
    failed = []
    running = {}
    start = time.monotonic()
    try:
        for name, command in commands:
            output = tempfile.TemporaryFile()
            process = subprocess.Popen(
                command, stdout=output, stderr=subprocess.STDOUT, start_new_session=os.name != "nt"
            )
            running[name] = (process, output)
        while running:
            time.sleep(0.2)
            for name, (process, output) in list(running.items()):
                code = process.poll()
                seconds = time.monotonic() - start
                if code is None and seconds < limit:
                    continue
                if code is None:
                    end(process)
                    result = f"had not ended after {seconds:.0f} s and was ended"
                else:
                    result = f"ended with {code} after {seconds:.0f} s"
                if code != 0:
                    failed.append(name)
                output.seek(0)
                text = output.read()
                output.close()
                del running[name]
                out.write(f"===== run `{name}` {result}\n".encode())
                out.write(text if text.endswith(b"\n") or not text else text + b"\n")
                out.flush()
    finally:
        for process, _ in running.values():
            end(process)
    out.write(f"===== failed: {', '.join(failed) or 'none'}\n".encode())
    out.flush()
    return failed


def self_test():
    import io

    def script(code):
        return [sys.executable, "-c", code]

    with tempfile.TemporaryDirectory() as folder:
        # Each of the two waits for the file of the other, so they pass only side by side.
        def meet(mine, other):
            return script(
                "import os, sys, time\n"
                f"open(os.path.join({folder!r}, {mine!r}), 'w').close()\n"
                "for _ in range(200):\n"
                f"    if os.path.exists(os.path.join({folder!r}, {other!r})):\n"
                f"        print('met {other}'); sys.exit(0)\n"
                "    time.sleep(0.05)\n"
                "sys.exit(3)\n"
            )

        out = io.BytesIO()
        failed = run_together([("a", meet("a", "b")), ("b", meet("b", "a"))], limit=60, out=out)
        assert failed == [], f"the runs did not run side by side: {failed}"
        assert b"met a" in out.getvalue() and b"met b" in out.getvalue(), "the output of a run is missing"

    out = io.BytesIO()
    failed = run_together(
        [
            ("bad", script("import sys; print('out'); print('err', file=sys.stderr); sys.exit(1)")),
            ("good", script("import time; time.sleep(1); print('later')")),
        ],
        limit=60,
        out=out,
    )
    assert failed == ["bad"], f"a failed run is not reported: {failed}"
    for line in (b"out", b"err", b"later", b"failed: bad"):
        assert line in out.getvalue(), f"{line} is missing from the output"

    out = io.BytesIO()
    began = time.monotonic()
    failed = run_together(
        [("hangs", script("import time; print('before', flush=True); time.sleep(60)"))], limit=3, out=out
    )
    assert failed == ["hangs"], f"a run that does not end is not reported: {failed}"
    assert time.monotonic() - began < 30, "a run that does not end is not ended"
    assert b"before" in out.getvalue(), "the output of a run that was ended is missing"
    # The exit code of the whole program. Python finds no file `smoke` here, so the run fails.
    out = io.BytesIO()
    with tempfile.TemporaryDirectory() as folder:
        here = os.getcwd()
        os.chdir(folder)
        try:
            assert main([sys.executable, "default"], out) == 1, "a failed run does not fail the step"
            with open("smoke", "w") as program:
                program.write("print('passed')\n")
            assert main([sys.executable, "default"], out) == 0, "a run that passed fails the step"
            if os.name != "nt":
                out = io.BytesIO()
                beside = [sys.executable, "default", "--beside", "one", "echo beside-ran"]
                assert main(beside, out) == 0, "a command beside that passed fails the step"
                assert b"beside-ran" in out.getvalue(), "the command beside did not run"
                beside += ["--beside", "two", "exit 1"]
                out = io.BytesIO()
                assert main(beside, out) == 1, "a failed command beside does not fail the step"
                assert b"failed: two" in out.getvalue(), "the failed command beside is not named"
                out = io.BytesIO()
                alone = [sys.executable, "--beside", "one", "echo alone-ran"]
                assert main(alone, out) == 0 and b"alone-ran" in out.getvalue(), "commands without a run do not run"
                assert commands_of([sys.executable]) is None, "a call with nothing to run is accepted"
        finally:
            os.chdir(here)
    print("smoke_runs.py: self-test passed")


def commands_of(arguments):
    """The (name, command) pairs that the arguments ask for, or None when they are wrong."""
    beside = []
    while len(arguments) >= 3 and arguments[-3] == "--beside":
        beside.insert(0, (arguments[-2], ["bash", "-c", arguments[-1]]))
        arguments = arguments[:-3]
    if not arguments or (len(arguments) == 1 and not beside) or any(run not in RUNS for run in arguments[1:]):
        return None
    program = os.path.abspath(arguments[0])
    return [(run, [program, "smoke", *RUNS[run]]) for run in arguments[1:]] + beside


def main(arguments, out=None):
    if arguments == ["--self-test"]:
        self_test()
        return 0
    commands = commands_of(arguments)
    if commands is None:
        print(__doc__, file=sys.stderr)
        return 2
    return 1 if run_together(commands, out=out) else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
