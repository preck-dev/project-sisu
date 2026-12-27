# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The work of `.github/workflows/job.yml`, a job started by hand (issue #758, docs/checks.md, "Jobs by hand").

Usage: python3 etc/ci/job_run.py plan | run | --self-test

Both commands take what they are told from environment variables only, so that no input of the workflow is
ever put into the text of a script.

`plan` reads JOB_REF, JOB_COMMIT, JOB_SCRIPT, JOB_SYSTEM, JOB_MINUTES, JOB_PARTS and GITHUB_RUN_NUMBER,
refuses what is not allowed, and writes the matrix and the limits to GITHUB_OUTPUT. Each part gets the place
(concurrency group) with the least work before it: for that it reads the running and waiting jobs of this
workflow from GitHub (GITHUB_TOKEN with `actions: read`, GITHUB_REPOSITORY, GITHUB_API_URL). If they cannot be
read, the place follows from the run number.

`run` runs JOB_SCRIPT of the checkout it is started in, with the time limit JOB_MINUTES. The script gets
JOB_PART (from 1), JOB_PARTS, JOB_SYSTEM and JOB_RESULTS (a folder that is kept). Its output goes to the log
of the step and to `job.log` in that folder; its exit code and a short summary go beside it and on the run's
page. The command ends with the exit code of the script, or with 124 when the time ran out.
"""

import contextlib
import io
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import urllib.request

SYSTEMS = {"linux": "ubuntu-24.04", "linux-arm": "ubuntu-24.04-arm", "windows": "windows-2022"}
MAX_MINUTES = 300
# A matrix has at most 256 entries, and a concurrency group holds at most 100 waiting jobs.
MAX_PARTS = 100
# The jobs of all runs share this many concurrency groups, and a group runs one job at a time.
SLOTS = 32
# The one group of the jobs on Linux arm64, beside the others: they are not counted among them.
# A branch made when there were 16 places has its arm64 group at 16, which is a place like the others now:
# its arm64 jobs take turns with the jobs there, and are counted there.
ARM_SLOT = SLOTS
# The places of a branch whose job.yml is older and names no place: its job_run.py took the run number in these.
OLD_SLOTS = 10
# What the job takes besides the script (tools, system packages, cache, upload). GitHub ends a job after 360.
SETUP_MINUTES = 45
TIMED_OUT = 124
COMMIT = re.compile(r"[0-9a-f]{40}")
SCRIPT = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_./-]*\.(sh|py|ps1)")
NUMBER = re.compile(r"[0-9]{1,4}")
SUMMARY_BYTES = 20000
LAST_LINES = 30
# The name job.yml gives a part; the place and the job's time limit are how later runs see what waits where.
# A branch with an older job.yml names its parts `Part <n>`, and their place follows from the run number (OLD_SLOTS).
PART_NAME = re.compile(r"Part ([0-9]{1,3})(?: \(place ([0-9]{1,2}), ([0-9]{1,3}) min\))?")
# The limit taken for a part that does not say it: a script's default of 60 minutes and the set-up.
UNKNOWN_MINUTES = 60 + SETUP_MINUTES
# The states of a run that is not over.
OPEN_RUNS = ("requested", "waiting", "pending", "queued", "in_progress")
# Seconds for reading the whole list, so that the first job ends within its own limit.
LIST_SECONDS = 120


def pages(get, path: str, key: str):
    """Every entry of a list of the API, 100 to a page."""
    page = 1
    while True:
        entries = get(f"{path}per_page=100&page={page}")[key]
        yield from entries
        if len(entries) < 100:
            return
        page += 1


def queued_work(get) -> list[int]:
    """The minutes that the running and waiting parts of all runs may take in each place. `get` answers one
    request of GitHub's API, given the path below the repository."""
    runs = {}
    for status in OPEN_RUNS:
        for run in pages(get, f"actions/workflows/job.yml/runs?status={status}&", "workflow_runs"):
            runs[run["id"]] = run["run_number"]
    work = [0] * SLOTS
    for run_id, number in runs.items():
        for job in pages(get, f"actions/runs/{run_id}/jobs?", "jobs"):
            name = PART_NAME.fullmatch(job["name"])
            if job["status"] == "completed" or not name:
                continue
            part, place, minutes = name.groups()
            if place is None:
                work[(number + int(part)) % OLD_SLOTS] += UNKNOWN_MINUTES
            elif int(place) < SLOTS:  # A branch writes its own names; one must not stop the reading.
                work[int(place)] += int(minutes)
    return work


def read_queue(environment: dict[str, str]) -> list[int] | None:
    """`queued_work` as GitHub says it now, or None if it cannot be read."""
    end = time.monotonic() + LIST_SECONDS

    def get(path: str) -> dict:
        if time.monotonic() >= end:
            raise TimeoutError(f"the list was not read within {LIST_SECONDS} s")
        request = urllib.request.Request(
            f"{environment['GITHUB_API_URL']}/repos/{environment['GITHUB_REPOSITORY']}/{path}",
            headers={
                "Accept": "application/vnd.github+json",
                "Authorization": f"Bearer {environment['GITHUB_TOKEN']}",
            },
        )
        with urllib.request.urlopen(request, timeout=20) as answer:
            return json.load(answer)

    try:
        work = queued_work(get)
    except Exception as error:  # Whatever is wrong with the list, the job still runs.
        print(f"The running and waiting jobs cannot be read ({type(error).__name__}: {error}).")
        print("Each part takes the place of its run number instead.")
        return None
    print(f"Minutes of running and waiting jobs in places 0 to {SLOTS - 1}: {work}")
    return work


def places(parts: int, run_number: int, job_minutes: int, work: list[int] | None) -> list[int]:
    """The place of each part: the one with the least work before it, or without a list the one of its number."""
    by_number = [(run_number + part) % SLOTS for part in range(1, parts + 1)]
    if work is None:
        return by_number
    work = list(work)
    chosen = []
    for turn in by_number:
        # Among equal places the one of the run number, so that runs started at once do not all take the first.
        place = min(range(SLOTS), key=lambda slot: (work[slot], (slot - turn) % SLOTS))
        work[place] += job_minutes
        chosen.append(place)
    return chosen


def plan(
    ref: str,
    commit: str,
    script: str,
    system: str,
    minutes: str,
    parts: str,
    run_number: str,
    queue=lambda: None,
) -> dict[str, str]:
    """The outputs of the first job. Raises ValueError with what is wrong. `queue` gives the minutes of work in
    each place (`queued_work`), or None; it is asked only when the inputs are allowed."""
    # A run can write the caches of its own branch, whatever its steps say: a script could take the run's
    # token. On `dev` that is the cache of the checks, so a job runs only on a branch of its own.
    if not ref.startswith("refs/heads/job/"):
        raise ValueError(f"start this workflow on a branch named job/..., not on `{ref}`")
    if not COMMIT.fullmatch(commit):
        raise ValueError("the commit must be a full SHA of 40 hexadecimal digits")
    if not SCRIPT.fullmatch(script) or ".." in script.split("/"):
        raise ValueError("the script must be a relative path in the repository that ends in .sh, .py or .ps1")
    if system not in SYSTEMS:
        raise ValueError("the system must be `linux`, `linux-arm` or `windows`")
    for what, text, highest in (("minutes", minutes, MAX_MINUTES), ("parts", parts, MAX_PARTS)):
        if not NUMBER.fullmatch(text) or not 1 <= int(text) <= highest:
            raise ValueError(f"{what} must be a whole number from 1 to {highest}")
    job_minutes = int(minutes) + SETUP_MINUTES
    if system == "linux-arm":
        chosen = [ARM_SLOT] * int(parts)
    else:
        chosen = places(int(parts), int(run_number), job_minutes, queue())
    matrix = [{"part": part, "slot": slot} for part, slot in enumerate(chosen, 1)]
    return {
        "matrix": json.dumps({"include": matrix}, separators=(",", ":")),
        "runner": SYSTEMS[system],
        "job_minutes": str(job_minutes),
    }


def command_for(script: str) -> list[str]:
    if script.endswith(".py"):
        return [sys.executable, script]
    if script.endswith(".ps1"):
        return ["pwsh", "-NoProfile", "-NonInteractive", "-File", script]
    if os.name == "nt":
        # A bare `bash` is the one of the Windows folder (WSL), which Windows searches first.
        return [os.path.join(os.environ["ProgramFiles"], "Git", "bin", "bash.exe"), script]
    return ["bash", script]


def end_tree(process: subprocess.Popen) -> None:
    """Ends the script and everything it started and left behind."""
    if os.name == "nt":
        if process.poll() is None:
            subprocess.run(["taskkill", "/F", "/T", "/PID", str(process.pid)], check=False)
    else:
        end_session(process.pid)
    process.wait()


def end_session(session: int) -> None:
    """Kills every process of a session. A program may give its children process groups of their own
    (cargo-mutants does), which a signal to the script's group does not reach; they stay in its session."""
    # Again until none is found: a process may start another one while the list is read.
    for _ in range(100):
        found = False
        for name in os.listdir("/proc"):
            if not name.isdigit():
                continue
            try:
                with open(f"/proc/{name}/stat", "rb") as file:
                    # After the name in brackets: state, parent, process group, session.
                    fields = file.read().rsplit(b")", 1)[1].split()
                if fields[0] != b"Z" and int(fields[3]) == session:
                    os.kill(int(name), signal.SIGKILL)
                    found = True
            except OSError:
                pass  # It has ended, or it is another user's.
        if not found:
            return
        time.sleep(0.05)


def run_script(script: str, seconds: float, log_path: str, environment: dict[str, str], output) -> int:
    """Runs the script, copies what it writes to `log_path` and to `output`, and returns its exit code."""
    # The script writes into the file itself: a process that it leaves behind cannot hold up a pipe.
    with open(log_path, "wb") as log, open(log_path, "rb") as copy:
        process = subprocess.Popen(
            command_for(script),
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
            env=environment,
            start_new_session=os.name != "nt",
        )
        end = time.monotonic() + seconds
        timed_out = False
        while process.poll() is None:
            output.write(copy.read())
            output.flush()
            if time.monotonic() >= end:
                timed_out = True
                break
            time.sleep(0.2)
        end_tree(process)
        output.write(copy.read())
        output.flush()
    if timed_out:
        return TIMED_OUT
    # A script that a signal ended has a negative code; a shell would say 128 and the signal.
    return process.returncode if process.returncode >= 0 else 128 - process.returncode


def last_lines(path: str) -> str:
    with open(path, "rb") as file:
        file.seek(0, os.SEEK_END)
        file.seek(max(0, file.tell() - SUMMARY_BYTES))
        text = file.read().decode("utf-8", errors="replace")
    return "\n".join(text.splitlines()[-LAST_LINES:])


def summary(results: str, code: int, seconds: float, environment: dict[str, str]) -> str:
    said = "the time limit was reached" if code == TIMED_OUT else "passed" if code == 0 else "failed"
    text = (
        f"### Part {environment['JOB_PART']} of {environment['JOB_PARTS']}: exit code {code} ({said})\n\n"
        f"`{environment['JOB_SCRIPT']}` on {environment['JOB_SYSTEM']}, {seconds / 60:.1f} minutes "
        "(the script alone).\n\n"
    )
    own = os.path.join(results, "summary.md")
    if os.path.isfile(own):
        with open(own, "rb") as file:
            text += file.read(SUMMARY_BYTES).decode("utf-8", errors="replace") + "\n\n"
    log = last_lines(os.path.join(results, "job.log")).replace("````", "` ` ` `")
    return text + f"<details><summary>The end of the log</summary>\n\n````\n{log}\n````\n\n</details>\n"


def run(environment: dict[str, str], output) -> int:
    script = environment["JOB_SCRIPT"]
    results = environment["JOB_RESULTS"]
    os.makedirs(results, exist_ok=True)
    log_path = os.path.join(results, "job.log")
    started = time.monotonic()
    if os.path.isfile(script):
        code = run_script(script, int(environment["JOB_MINUTES"]) * 60, log_path, environment, output)
    else:
        code = 127
        with open(log_path, "wb") as log:
            log.write(f"The commit has no file `{script}`.\n".encode())
        print(f"error: the commit has no file `{script}`")
    seconds = time.monotonic() - started
    with open(os.path.join(results, "exit_code.txt"), "w", encoding="utf-8") as file:
        file.write(f"{code}\n")
    page = environment.get("GITHUB_STEP_SUMMARY")
    if page:
        with open(page, "a", encoding="utf-8") as file:
            file.write(summary(results, code, seconds, environment))
    print(f"\nThe script ended with exit code {code} after {seconds:.0f} s.")
    return code


def run_plan() -> int:
    names = ("JOB_REF", "JOB_COMMIT", "JOB_SCRIPT", "JOB_SYSTEM", "JOB_MINUTES", "JOB_PARTS", "GITHUB_RUN_NUMBER")
    try:
        outputs = plan(*(os.environ.get(name, "") for name in names), queue=lambda: read_queue(dict(os.environ)))
    except ValueError as error:
        print(f"error: {error}")
        return 1
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
        file.write("".join(f"{key}={value}\n" for key, value in outputs.items()))
    for key, value in outputs.items():
        print(f"{key}={value}")
    return 0


def self_test() -> int:
    failures = []

    def expect(what: str, got, wanted) -> None:
        if got != wanted:
            failures.append(f"{what}: got {got!r}, wanted {wanted!r}")

    good = {
        "ref": "refs/heads/job/x",
        "commit": "a" * 40,
        "script": "etc/job/x.sh",
        "system": "linux",
        "minutes": "60",
        "parts": "12",
        "run_number": "7",
    }
    outputs = plan(**good)
    matrix = json.loads(outputs["matrix"])["include"]
    expect("parts", [entry["part"] for entry in matrix], list(range(1, 13)))
    expect("slots", [entry["slot"] for entry in matrix], list(range(8, 20)))
    expect("runner", outputs["runner"], "ubuntu-24.04")
    expect("minutes of the job", outputs["job_minutes"], "105")
    expect("Windows", plan(**{**good, "system": "windows"})["runner"], "windows-2022")
    arm = plan(**{**good, "system": "linux-arm", "parts": "2"}, queue=lambda: [0] * SLOTS)
    expect("Linux arm64", arm["runner"], "ubuntu-24.04-arm")
    expect("its one place", [entry["slot"] for entry in json.loads(arm["matrix"])["include"]], [32, 32])
    longest = plan(**{**good, "minutes": "300"})["job_minutes"]
    expect("the longest job is under GitHub's limit", int(longest) < 360, True)
    bad = {
        "ref": ("refs/heads/dev", "refs/heads/main", "refs/tags/job/x", "refs/heads/jobs", ""),
        "commit": ("", "dev", "a" * 39, "a" * 41, "A" * 40),
        "script": ("", "x", "x.exe", "/x.sh", "../x.sh", "a/../x.sh", "-x.sh", "a b.sh", "x.sh;id", "x.sh\n"),
        "system": ("", "macos", "Linux"),
        "minutes": ("", "0", "301", "-1", "1.5", "1e2"),
        "parts": ("", "0", "101", "two"),
    }
    for name, values in bad.items():
        for value in values:
            try:
                plan(**{**good, name: value})
                failures.append(f"{name} {value!r} was not refused")
            except ValueError:
                pass

    def slots_of(work, parts: str = "3", run_number: str = "7") -> list[int]:
        outputs = plan(**{**good, "parts": parts, "run_number": run_number}, queue=lambda: work)
        return [entry["slot"] for entry in json.loads(outputs["matrix"])["include"]]

    def busy(**empty: int) -> list[int]:
        """900 minutes in every place but the ones named (`p4=0`)."""
        return [empty.get(f"p{place}", 900) for place in range(32)]

    # A part of 60 minutes counts 105. Place 4 is empty and takes two parts before place 2 (150) gets one.
    expect("the places with the least work", slots_of(busy(p2=150, p4=0, p5=200)), [4, 4, 2])
    expect("places of two digits", slots_of(busy(p10=105, p31=0)), [31, 10, 31])
    wanted = [*range(8, 32), *range(8), 8, 9]
    expect("one part to each empty place", slots_of([0] * 32, "34"), wanted)
    expect("no list", slots_of(None), [8, 9, 10])
    expect("no list, a later run", slots_of(None, run_number="33"), [2, 3, 4])

    # Two pages of runs, then the states one by one; run 1 is seen twice, as when it starts between two requests.
    runs = {
        "queued&per_page=100&page=1": [{"id": n, "run_number": 0} for n in range(100, 200)],
        "queued&per_page=100&page=2": [{"id": 3, "run_number": 0}, {"id": 1, "run_number": 8}],
        "pending&per_page=100&page=1": [{"id": 2, "run_number": 12}],
        "in_progress&per_page=100&page=1": [{"id": 1, "run_number": 8}],
    }
    jobs = {
        1: [
            {"name": "Plan", "status": "completed"},
            {"name": "Part 1 (place 3, 345 min)", "status": "in_progress"},
            {"name": "Part 2 (place 3, 105 min)", "status": "pending"},
            {"name": "Part 3 (place 5, 105 min)", "status": "completed"},
            {"name": "Part 4 (place 12, 200 min)", "status": "pending"},
            # There is no such place.
            {"name": "Part 5 (place 32, 10 min)", "status": "pending"},
            {"name": "Part 6 (place 31, 50 min)", "status": "pending"},
            # The arm64 group of a branch made when there were 16 places.
            {"name": "Part 7 (place 16, 70 min)", "status": "pending"},
        ],
        # A branch with the older job.yml: (12 + 4) % 10 is place 6.
        2: [{"name": "Part 4", "status": "queued"}],
        3: [{"name": "Part 1 (place 9, 60 min)", "status": "pending"}],
        100: [{"name": "Plan", "status": "queued"}],
    }

    def answer(path: str) -> dict:
        if path.startswith("actions/workflows/job.yml/runs?status="):
            return {"workflow_runs": runs.get(path.split("=", 1)[1], [])}
        return {"jobs": jobs.get(int(path.split("/")[2]), [])}

    queued = {3: 450, 6: 105, 9: 60, 12: 200, 16: 70, 31: 50}
    expect("the work in the queue", queued_work(answer), [queued.get(place, 0) for place in range(32)])

    # The names that job.yml gives its parts are the ones that are read.
    workflow = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".github", "workflows", "job.yml")
    with open(workflow, encoding="utf-8") as file:
        text = file.read()
    # Without these two lines of the job `plan` the list cannot be read, and only its log would say so.
    planning = text.partition("\n  plan:\n")[2].partition("\n  part:\n")[0]
    for line in ("      actions: read", "          GITHUB_TOKEN: ${{ github.token }}"):
        expect(f"the job `plan` has `{line.strip()}`", line in planning.splitlines(), True)
    named = re.search(r"^    name: (Part .*)$", text, re.MULTILINE)
    name = named.group(1) if named else ""
    for expression, value in (
        ("matrix.part", "2"),
        ("matrix.slot", "12"),
        ("needs.plan.outputs.job_minutes", "195"),
    ):
        name = name.replace("${{ " + expression + " }}", value)
    read = PART_NAME.fullmatch(name)
    expect("the name of a part in job.yml", read.groups() if read else name, ("2", "12", "195"))

    unreadable = {"GITHUB_API_URL": "http://127.0.0.1:1", "GITHUB_REPOSITORY": "o/r", "GITHUB_TOKEN": "x"}
    for what, environment in (("no token", {}), ("no server", unreadable)):
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            got = read_queue(environment)
        expect(f"{what}, the list", got, None)
        expect(f"{what}, the log says so", "takes the place of its run number" in said.getvalue(), True)

    with tempfile.TemporaryDirectory() as folder:
        before = os.getcwd()
        os.chdir(folder)
        try:

            def tried(name: str, text: str | None, minutes: str = "1") -> tuple[int, str, str]:
                if text is not None:
                    with open(name, "w", encoding="utf-8") as file:
                        file.write(text)
                results = os.path.join(folder, "results-" + name)
                page = os.path.join(folder, "page-" + name)
                environment = {
                    **os.environ,
                    "JOB_SCRIPT": name,
                    "JOB_RESULTS": results,
                    "JOB_MINUTES": minutes,
                    "JOB_PART": "2",
                    "JOB_PARTS": "3",
                    "JOB_SYSTEM": "linux",
                    "GITHUB_STEP_SUMMARY": page,
                }
                with open(os.path.join(folder, "output"), "wb") as output:
                    code = run(environment, output)
                with open(os.path.join(results, "job.log"), encoding="utf-8") as file:
                    log = file.read()
                with open(os.path.join(results, "exit_code.txt"), encoding="utf-8") as file:
                    expect(f"{name}, the kept exit code", file.read(), f"{code}\n")
                with open(page, encoding="utf-8") as file:
                    return code, log, file.read()

            code, log, page = tried(
                "a.py",
                "import os, sys\n"
                "print('part', os.environ['JOB_PART'], 'of', os.environ['JOB_PARTS'])\n"
                "open(os.path.join(os.environ['JOB_RESULTS'], 'summary.md'), 'w').write('3 missed')\n"
                "sys.exit(3)\n",
            )
            expect("exit code", code, 3)
            expect("log", log.strip(), "part 2 of 3")
            expect("summary", all(s in page for s in ("Part 2 of 3", "exit code 3 (failed)", "3 missed")), True)
            expect("end of the log", "part 2 of 3" in page, True)
            code, log, page = tried("b.py", "print('ok')\n")
            expect("passed", (code, "exit code 0 (passed)" in page), (0, True))
            code, log, page = tried("none.py", None)
            expect("no such script", (code, "no file" in log), (127, True))
            # A minute of 0 stands for the limit that has run out. The script starts a process of its own.
            started = time.monotonic()
            code, log, page = tried(
                "c.py",
                "import subprocess, sys, time\n"
                "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
                "print(child.pid, flush=True)\n"
                "time.sleep(60)\n",
                minutes="0",
            )
            expect("time limit", (code, "time limit" in page), (TIMED_OUT, True))
            expect("ended at once", time.monotonic() - started < 30, True)
            code, log, page = tried(
                "d.py",
                "import subprocess, sys\n"
                "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
                "print(child.pid)\n",
            )
            expect("a process left behind, exit code", code, 0)
            if os.name != "nt":
                time.sleep(1)
                try:
                    with open(f"/proc/{int(log)}/stat", encoding="utf-8") as file:
                        state = file.read().rsplit(")", 1)[1].split()[0]
                except FileNotFoundError:
                    state = "gone"
                expect("a process left behind is ended", state in ("gone", "Z"), True)
            if os.name != "nt":
                # The same with a process group of its own, as cargo-mutants gives its `cargo`.
                code, log, page = tried(
                    "f.py",
                    "import subprocess, sys\n"
                    "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'], process_group=0)\n"
                    "print(child.pid)\n",
                )
                time.sleep(1)
                try:
                    with open(f"/proc/{int(log)}/stat", encoding="utf-8") as file:
                        state = file.read().rsplit(")", 1)[1].split()[0]
                except FileNotFoundError:
                    state = "gone"
                expect("a process left behind in its own group is ended", state in ("gone", "Z"), True)
                code, log, page = tried("e.py", "import os, signal\nos.kill(os.getpid(), signal.SIGTERM)\n")
                expect("ended by a signal", code, 128 + signal.SIGTERM)
        finally:
            os.chdir(before)
    expect("bash", os.path.basename(command_for("x.sh")[0]).startswith("bash"), True)
    expect("PowerShell", command_for("x.ps1")[0], "pwsh")
    expect("Python", command_for("x.py")[0], sys.executable)
    expect("bash is there", shutil.which(command_for("x.sh")[0]) is not None, True)

    for failure in failures:
        print(f"self-test failed: {failure}")
    if not failures:
        print("self-test passed")
    return 1 if failures else 0


def main() -> int:
    commands = {"plan": run_plan, "run": lambda: run(dict(os.environ), sys.stdout.buffer), "--self-test": self_test}
    if len(sys.argv) != 2 or sys.argv[1] not in commands:
        print(__doc__)
        return 2
    return commands[sys.argv[1]]()


if __name__ == "__main__":
    sys.exit(main())
