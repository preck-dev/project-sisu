# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Checks that docs/checks.md, its pages and the workflows agree: about the `cargo test` commands of the build
workflows, and about the steps of the Style check.

Usage: python3 etc/ci/check_checks_doc.py [--self-test] [root of the checkout]

`./mach test-unit` does not run the tests of the crates under `preck/`, so each of them has a step of its own in
`.github/workflows/build-linux.yml` or `build-windows.yml`, and a row in the table of the crate's page under
`docs/checks/tests/`. A row holds one command, so that two pull requests that each add a test add different lines and
do not conflict. This script keeps the tables honest. It exits with 1, saying what is wrong, when:

* a workflow runs a `cargo test` command that no table has a row for, or a row names a command that no workflow
  runs;
* a row says that a command runs on Linux or on Windows, and that workflow does not run it, or the other way round;
* the rows of a page, or the steps in a workflow, are not in alphabetical order of the command, or a command
  appears twice, on one page or on two;
* docs/checks.md does not link a page under `docs/checks/tests/`.

A command is compared as the workflow writes it, less `--locked` and anything after a lone `--` (so less
`-- --nocapture`).

docs/checks/style-steps.md has a list of the steps of `.github/workflows/style.yml`, under the heading
"The steps of the Style check", one item for each step: `- `name of the step`: what it does`. The list counts and numbers
nothing, so that two pull requests that each add a step do not conflict over a number. It exits with 1 when
a step has no item, an item names no step, a name is there twice, or a step has no `name:`.

The workflows and the list under the heading "The required checks" of docs/checks/branch-protection.md must agree too, since the rulesets require
the checks by name. The list is that of `dev`; `main` requires it without the comparison of the build-check pictures.
It exits with 1 when a name in the list is no job's name, when that comparison is not a job of its name, or when a
part of a build workflow (etc/ci/builds_needed.py, `PARTS`) is not a job of its own: id and name as there, run only
when its group is wanted, the one list of steps, and awaited by the deleting of stores and the download. A build workflow has no `matrix.`,
and its job that says which files changed has another name in a draft. `--self-test` breaks these and the
rules of the tables.

It only reads text files: it needs Python and nothing else, no Rust toolchain and no build.
"""

import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_ROOT = os.path.dirname(os.path.dirname(HERE))
DOC = os.path.join("docs", "checks.md")
# The folder of the pages that hold the tables of tests, one page for each crate.
TESTS = os.path.join("docs", "checks", "tests")
STYLE_WORKFLOW = os.path.join(".github", "workflows", "style.yml")
STYLE_DOC = os.path.join("docs", "checks", "style-steps.md")
STYLE_HEADING = "## The steps of the Style check"
# An item of the list of the Style check's steps: the name of the step in backticks, then a colon.
ITEM = re.compile(r"^- `([^`]+)`:")
# The first line of a step of style.yml, and the name that it should give.
STYLE_STEP = re.compile(r"^      - (?:name:\s*(.*?)\s*$)?")
WORKFLOWS = {
    "Linux": os.path.join(".github", "workflows", "build-linux.yml"),
    "Windows": os.path.join(".github", "workflows", "build-windows.yml"),
}
# The list of the checks that the rulesets require, one name in each item, and the workflows that make them.
REQUIRED_DOC = os.path.join("docs", "checks", "branch-protection.md")
REQUIRED_HEADING = "## The required checks"
ITEM_NAME = re.compile(r"^- `([^`]+)`")
PARTS_SCRIPT = os.path.join("etc", "ci", "builds_needed.py")
# The job of the Linux workflow that is required though it is no part (issue #2428).
COMPARED_JOB, COMPARED_NAME = "build-check-compared", "Linux build-check pictures compared"
CHECK_WORKFLOWS = tuple(
    os.path.join(".github", "workflows", name)
    for name in ("build-linux.yml", "build-windows.yml", "clippy.yml", "dependencies.yml", "sign-off.yml", "style.yml")
)
# A row of the table: the command in backticks, then the systems it runs on.
ROW = re.compile(r"^\| `(cargo test[^`]*)` \| ([^|]*) \|")
# A line of a workflow that starts a `cargo test` command, in a one-line `run:` or in a block. `cargo
# nextest run` runs the same tests, so it counts as that command.
STEP = re.compile(r"^\s*(?:run:\s+)?(cargo (?:test|nextest run)\b.*)$")
# What nextest is given beyond that: its own profile, which says how long a test may take.
NEXTEST_PROFILE = re.compile(r" --profile \S+")


def normalise(command: str) -> str:
    words = []
    for word in command.split():
        if word == "--":
            break
        if word != "--locked":
            words.append(word)
    return " ".join(words)


def workflow_commands(text: str) -> list[str]:
    commands = []
    for line in text.split("\n"):
        match = STEP.match(line)
        if match:
            command = match.group(1)
            if command.startswith("cargo nextest run"):
                command = NEXTEST_PROFILE.sub("", command).replace("cargo nextest run", "cargo test")
            commands.append(normalise(command))
    return commands


def document_rows(text: str) -> list[tuple[str, set[str]]]:
    """The rows of a page's table, in the order of the page: each command, and the systems it runs on."""
    rows = []
    for line in text.split("\n"):
        match = ROW.match(line)
        if match:
            systems = {name for name in WORKFLOWS if name in match.group(2)}
            rows.append((match.group(1), systems))
    return rows


def order_problems(commands: list[str], where: str) -> list[str]:
    problems = []
    for command in sorted(set(commands)):
        if commands.count(command) > 1:
            problems.append(f"{where}: `{command}` appears more than once.")
    for before, after in zip(commands, commands[1:]):
        if before > after:
            problems.append(f"{where}: `{after}` must come before `{before}` (alphabetical order of the command).")
    return problems


def style_steps(path: str) -> list[str | None]:
    """The name of each step of the workflow, or None for a step that does not begin with its name."""
    names = []
    in_steps = False
    with open(path, encoding="utf-8") as file:
        for line in file:
            line = line.rstrip("\n")
            if line == "    steps:":
                in_steps = True
                continue
            match = STYLE_STEP.match(line) if in_steps else None
            if match:
                name = match.group(1)
                if name and name[0] == name[-1] and name[0] in "\"'":
                    name = name[1:-1]
                names.append(name or None)
    return names


def document_steps(path: str) -> list[str]:
    """The names in the items of the page's list of the Style check's steps."""
    names = []
    in_section = False
    with open(path, encoding="utf-8") as file:
        for line in file:
            line = line.rstrip("\n")
            if line.startswith("#"):
                in_section = line == STYLE_HEADING
                continue
            match = ITEM.match(line) if in_section else None
            if match:
                names.append(match.group(1))
    return names


def style_problems(root: str) -> list[str]:
    steps = style_steps(os.path.join(root, STYLE_WORKFLOW))
    items = document_steps(os.path.join(root, STYLE_DOC))
    problems = []
    if not steps:
        problems.append(f"{STYLE_WORKFLOW}: no step found.")
    if None in steps:
        problems.append(f"{STYLE_WORKFLOW}: a step does not begin with `- name:`.")
    named = [name for name in steps if name is not None]
    for where, names in ((STYLE_WORKFLOW, named), (STYLE_DOC, items)):
        for name in sorted(set(names)):
            if names.count(name) > 1:
                problems.append(f"{where}: the step `{name}` appears more than once.")
    for name in sorted(set(named) - set(items)):
        problems.append(f"{STYLE_DOC}: no item under `{STYLE_HEADING}` for the step `{name}` of {STYLE_WORKFLOW}.")
    for name in sorted(set(items) - set(named)):
        problems.append(f"{STYLE_DOC}: the item `{name}` names no step of {STYLE_WORKFLOW}.")
    return problems


def job_blocks(text: str) -> dict[str, str]:
    """Each job of a workflow: its id and its lines, up to the next job."""
    pieces = re.split(r"^  ([\w-]+):[ \t]*(?:#.*)?$", text.split("\njobs:\n", 1)[-1], flags=re.M)
    return dict(zip(pieces[1::2], pieces[2::2]))


def job_line(body: str, key: str) -> str:
    """The value of a line of the job itself, or nothing."""
    found = re.search(rf"^    {key}:[ \t]*(.*?)[ \t]*$", body, re.M)
    return found.group(1) if found else ""


def required_names(files: dict[str, str]) -> list[str]:
    """The items of the list under `REQUIRED_HEADING`."""
    lines = files[REQUIRED_DOC].split("\n")
    if REQUIRED_HEADING not in lines:
        return []
    names = []
    for line in lines[lines.index(REQUIRED_HEADING) + 1 :]:
        if line.startswith("#"):
            break
        match = ITEM_NAME.match(line)
        if match:
            names.append(match.group(1))
    return names


def required_problems(files: dict[str, str]) -> list[str]:
    """`files` holds the text of `REQUIRED_DOC`, of `PARTS_SCRIPT` and of the workflows of `CHECK_WORKFLOWS`."""
    script: dict = {"__name__": "builds_needed"}
    exec(compile(files[PARTS_SCRIPT], PARTS_SCRIPT, "exec"), script)
    problems = []
    wanted = []
    for system, path in WORKFLOWS.items():
        rows = script["PARTS"][system.lower()]
        groups = [row["group"] for row in rows]
        jobs = job_blocks(files[path])
        if re.search(r"\bmatrix\.", files[path]):
            problems.append(f"{path}: there is no matrix; a step names its part with `github.job`.")
        for name in sorted(set(re.findall(r"github\.job == '([^']*)'", files[path])) - set(groups)):
            problems.append(f"{path}: `github.job == '{name}'` names no part.")
        changes = job_line(jobs.get("changes", ""), "name")
        wanted.append(f"{system} changed files")
        if f"'{system} changed files (draft)' || '{system} changed files'" not in changes:
            problems.append(f"{path}: in a draft the job `changes` must be called `{system} changed files (draft)`.")
        for row in rows:
            group = row["group"]
            name = f"{system} part {row['title']}"
            wanted.append(name)
            body = jobs.get(group)
            if body is None:
                problems.append(f"{path}: no job `{group}` for the part of that name.")
                continue
            if job_line(body, "name") != name:
                problems.append(f"{path}: the job `{group}` must be called `{name}`.")
            if f'contains(needs.changes.outputs.parts, \'"group":"{group}"\')' not in job_line(body, "if"):
                problems.append(f"{path}: the job `{group}` must run only when its own group is wanted.")
            if job_line(body, "steps") not in ("&part-steps", "*part-steps"):
                problems.append(f"{path}: the job `{group}` must run the one list of steps (`part-steps`).")
        # The download is offered only when every part passed.
        publish = [name for name in jobs if name.endswith("-publish")]
        for job in (f"{system.lower()}-store-prune", *publish):
            needs = re.findall(r"[\w-]+", job_line(jobs.get(job, ""), "needs"))
            for group in groups:
                if group not in needs:
                    problems.append(f"{path}: the job `{job}` must need `{group}`.")
    linux = WORKFLOWS["Linux"]
    wanted.append(COMPARED_NAME)
    if job_line(job_blocks(files[linux]).get(COMPARED_JOB, ""), "name") != COMPARED_NAME:
        problems.append(f"{linux}: the job `{COMPARED_JOB}` must be called `{COMPARED_NAME}`.")
    for path in CHECK_WORKFLOWS:
        if path not in WORKFLOWS.values():
            wanted += [job_line(body, "name") for body in job_blocks(files[path]).values()]
    listed = required_names(files)
    for name in sorted(set(wanted) - set(listed)):
        problems.append(f"{REQUIRED_DOC}: `{name}` is missing in the list under `{REQUIRED_HEADING}`.")
    for name in sorted(set(listed) - set(wanted)):
        problems.append(f"{REQUIRED_DOC}: the list under `{REQUIRED_HEADING}` names `{name}`, which is no job's name.")
    return problems


def read_files(root: str) -> dict[str, str]:
    files: dict[str, str] = {}
    pages = sorted(os.path.join(TESTS, name) for name in os.listdir(os.path.join(root, TESTS)) if name.endswith(".md"))
    for path in (DOC, REQUIRED_DOC, *pages, PARTS_SCRIPT, *CHECK_WORKFLOWS):
        with open(os.path.join(root, path), encoding="utf-8") as file:
            files[path] = file.read()
    return files


def self_test(root: str) -> list[str]:
    """Break the rules of the required checks and of the tables in memory; returns what was not found."""
    good = read_files(root)
    if required_problems(good) or table_problems(good):
        return ["the files must pass before they can be broken on purpose"]
    linux, windows = WORKFLOWS["Linux"], WORKFLOWS["Windows"]
    missed = []
    for what, path, old, new in (
        ("a step that asks the matrix", linux, "github.job == 'unit'", "matrix.group == 'unit'"),
        ("a step of no part", windows, "github.job == 'unit'", "github.job == 'units'"),
        ("a draft with the required name", linux, "'Linux changed files (draft)'", "'Linux changed files'"),
        ("a part under another name", windows, "Windows part (unit tests)\n", "Windows part (tests)\n"),
        ("a part with no job", PARTS_SCRIPT, '{"group": "pages",', '{"group": "new",'),
        ("a part that runs for another", linux, '\'"group":"pages"\'', '\'"group":"boa"\''),
        ("a part with steps of its own", linux, "steps: *part-steps", "steps: []"),
        ("a part the deleting of stores does not await", linux, "[build, unit, engines,", "[build, unit,"),
        ("a part the deleting does not await", windows, "boa, windows-publish]", "windows-publish]"),
        ("a part the download does not await", windows, "needs: [build, window, unit, boa]\n", "needs: [build]\n"),
        ("a name the list lacks", REQUIRED_DOC, "\n- `Sign-off`", "\n"),
        ("a name of no job", REQUIRED_DOC, "\n- `Sign-off`", "\n- `Signoff`\n- `Sign-off`"),
        ("a list without the comparison", REQUIRED_DOC, "\n- `Linux build-check pictures compared`", ""),
        ("a comparison under another name", linux, "name: Linux build-check pictures compared\n", "name: Compared\n"),
        ("a job with another name", CHECK_WORKFLOWS[-1], "name: Style\n    ", "name: Styles\n    "),
    ):
        broken = dict(good)
        broken[path] = good[path].replace(old, new, 1)
        if broken[path] == good[path] or not required_problems(broken):
            missed.append(what)

    broker, process = (os.path.join(TESTS, f"preck-{name}.md") for name in ("broker", "process"))
    row, release = (
        next(line for line in good[process].split("\n") if line.startswith(f"| `cargo test -p preck-process{end}"))
        for end in ("`", " --release")
    )
    last = [line for line in good[broker].split("\n") if ROW.match(line)][-1]
    for what, path, old, new in (
        ("a command with no row", process, row + "\n", ""),
        ("a row on two pages", broker, last, f"{last}\n{row}"),
        ("rows out of order", process, f"{row}\n{release}", f"{release}\n{row}"),
        ("a row with another system", process, row, row.replace("| Linux and Windows |", "| Linux |")),
        ("a row that no workflow runs", process, row, row.replace("preck-process`", "preck-processes`")),
        ("a page that is not linked", DOC, "(checks/tests/preck-broker.md)", "(checks/tests/gone.md)"),
    ):
        broken = dict(good)
        broken[path] = good[path].replace(old, new)
        if broken[path] == good[path] or not table_problems(broken):
            missed.append(what)
    return missed


def table_rows(files: dict[str, str]) -> dict[str, list[tuple[str, set[str]]]]:
    """The rows of each crate's page."""
    return {path: document_rows(text) for path, text in files.items() if os.path.dirname(path) == TESTS}


def table_problems(files: dict[str, str]) -> list[str]:
    """`files` holds the text of the page, of the crates' pages and of the two build workflows."""
    pages = table_rows(files)
    rows = [row for page in pages.values() for row in page]
    in_doc = {command: systems for command, systems in rows}
    problems = []
    if not rows:
        problems.append(f"{TESTS}: no row found in any page.")
    for path, page in pages.items():
        problems += order_problems([command for command, _ in page], path)
        link = f"](checks/tests/{os.path.basename(path)})"
        if link not in files[DOC]:
            problems.append(f"{DOC} does not link {path}.")
    for command in sorted(in_doc):
        where = [path for path, page in pages.items() if command in (other for other, _ in page)]
        if len(where) > 1:
            problems.append(f"`{command}` has a row on {' and on '.join(where)}.")

    in_workflows: dict[str, set[str]] = {}
    for system, path in WORKFLOWS.items():
        commands = workflow_commands(files[path])
        problems += order_problems(commands, path)
        for command in commands:
            in_workflows.setdefault(command, set()).add(system)

    for command in sorted(set(in_doc) | set(in_workflows)):
        documented = in_doc.get(command)
        running = in_workflows.get(command)
        if documented is None:
            problems.append(
                f"`{command}` runs on {' and '.join(sorted(running or []))} but has no row in the table of "
                f"its crate's page under {TESTS}."
            )
        elif running is None:
            problems.append(f"{TESTS} has a row for `{command}`, which no workflow runs.")
        elif documented != running:
            problems.append(
                f"`{command}`: its row says it runs on {' and '.join(sorted(documented)) or 'no system'}, "
                f"the workflows run it on {' and '.join(sorted(running))}."
            )
    return problems


def check(root: str) -> list[str]:
    files = read_files(root)
    return table_problems(files) + style_problems(root) + required_problems(files)


def main() -> int:
    arguments = [argument for argument in sys.argv[1:] if argument != "--self-test"]
    root = arguments[0] if arguments else DEFAULT_ROOT
    if "--self-test" in sys.argv[1:]:
        missed = self_test(root)
        for what in missed:
            print(f"error: not found: {what}")
        if not missed:
            print("check_checks_doc.py: every broken copy of the required checks and of the tables was found.")
        return 1 if missed else 0
    problems = check(root)
    for problem in problems:
        print(f"error: {problem}")
    if problems:
        print(f"{DOC}, its pages and the workflows disagree (etc/ci/check_checks_doc.py).")
        return 1
    count = sum(len(page) for page in table_rows(read_files(root)).values())
    print(f"{DOC} and the workflows agree: {count} `cargo test` commands, one row each, and every step of Style.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
