# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Says whether a run of the checks needs the builds (issue #566, docs/checks.md, "Documents only"), and which parts of
them (issue #1120, docs/checks.md, "Drafts").

Usage:
    python3 etc/ci/builds_needed.py decide      in the first job of the build workflows
    python3 etc/ci/builds_needed.py check       in the Style check
    python3 etc/ci/builds_needed.py --self-test

`decide` reads GITHUB_EVENT_NAME, BASE_REF and HEAD_REF, and writes `build=true` or `build=false` to GITHUB_OUTPUT.
It says `false` only for a pull request into `dev` whose every changed file is a document: Markdown or a picture
under `docs/` that no build and no test reads. In every other case, and in every case of doubt, it says `true`. If it
stops with an error, the required check fails (the workflows see to that).

For a draft pull request into `dev` without the label `full-checks` it also writes `short=true`: the job that the
rulesets require then carries another name, so a short run never counts for it. With SYSTEM=linux or SYSTEM=windows it
writes `parts`, the list of the parts to run: all of them, or for a draft the unit tests and the build with its smoke
test on Linux, and on Windows the unit tests, and only when the change concerns Windows. DRAFT and LABELS (a JSON list)
say what the pull request is.

`check` reads the code and fails when it names a document that `decide` would skip, so that a test cannot start to
read a document without that document being added to READ_BY_TESTS. It also fails for a workflow with a job whose
condition has `always()`: such a job stays in the queue after a newer push has cancelled its run (issue #592).
"""

import fnmatch
import json
import os
import re
import subprocess
import sys

# The kinds of file under `docs/` that no build reads. Everything else under `docs/` (programs, pages, data, expected
# output) builds, and so does everything outside `docs/`.
KINDS = (".md", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg")

# Documents that a build or a test does read: a change to one of them builds. `check` says when one is missing.
READ_BY_TESTS = (
    # preck/blocker/tests/tables.rs reads the model, and the model reads this.
    "docs/design/own-requests.md",
    # preck/broker/tests/inventory.rs
    "docs/design/process-broker.md",
    # preck/broker/tests/embedder.rs
    "docs/design/process-broker/398-embedder-messages.md",
    # preck/broker/tests/inventory.rs
    "docs/design/process-split/README.md",
    # components/config/prefs.rs
    "docs/design/process-other-files.md",
    # preck/shell/src/strings/broken/tests.rs
    "docs/design/ux/broken-site.md",
    # preck/shell/src/commands.rs
    "docs/design/ux/commands.md",
    # preck/shell/src/menu/tests.rs
    "docs/design/ux/menu.md",
    # preck/shell/src/search_engines.rs
    "docs/design/ux/search-engines.md",
    # preck/shell/src/strings/private.rs
    "docs/design/ux/windows.md",
)

# The licence texts go into the Windows download.
BUILT_FOLDERS = ("docs/third-party-licences/",)

# A branch of the monthly merge of Servo. Servo has documents of its own under `docs/`.
SERVO_MERGE_BRANCH = "upstream-merge/"

# Places where the code names a document and does not read it: (file, the name as written there).
ONLY_NAMED = (
    # Messages, and the README.txt of the Windows download and the text of a release, say where to read more.
    (".github/workflows/build-windows.yml", "docs/checks.md"),
    (".github/workflows/build-windows.yml", "docs/shell.md"),
    (".github/workflows/release-build.yml", "docs/shell.md"),
    # The NOTICE files and made-up packages of its self-test, not a file of `docs/`.
    ("etc/ci/licence_pages.py", "README.md"),
    # Files of other projects' packages in GPL_REVIEWED, not files of `docs/`.
    ("etc/ci/licence_sources.py", "README.md"),
)

# The checks that read documents and run in the Style or the Dependencies check, which always run, and this file.
RUN_BY_STYLE = (
    ".github/workflows/style.yml",
    "etc/ci/builds_needed.py",
    "etc/ci/check_accessibility_claims.py",
    "etc/ci/check_checks_doc.py",
    "etc/ci/check_licence_headers.py",
    "etc/ci/check_native_code.py",
    "etc/ci/check_repository_address.py",
)

CODE = (".rs", ".py", ".toml", ".yml", ".yaml", ".sh", ".ps1", ".js", ".mjs")
NOT_READ = ("tests/wpt/", "third_party/", "docs/third-party-licences/")

ENDING = "(?:" + "|".join(re.escape(kind) for kind in KINDS) + ")"
QUOTED = re.compile(r"""["']([^"'`\s]*""" + ENDING + r""")["']""", re.I)
# In JavaScript a backtick quotes a string; in a docstring of Python or Rust it quotes a word of prose.
TEMPLATE = re.compile(r"""`([^"'`\s]*""" + ENDING + r""")`""", re.I)
BARE = re.compile(r"""(?<![\w.:-])((?:[\w.*{}-]+[/\\])*docs[/\\][\w./\\*{}-]*""" + ENDING + r""")(?![\w])""", re.I)
# A line that is a comment and nothing else. Not one: a Rust attribute (`#[doc = include_str!(..)]`), a Rust line that
# assigns through a reference (`*text = ..`), and code after a comment that ends on the same line.
COMMENT = re.compile(r"^\s*(//|/\*(?!.*\*/\s*\S)|\*(?:\s|$|/\s*$)|#(?!!?\[))")
POWERSHELL_COMMENT = re.compile(r"<#.*?#>", re.S)
NAMES_DOCS = re.compile(r"""\bdocs\b["'/\\]""")


def is_document(path: str) -> bool:
    """Whether a change to this file alone needs no build."""
    return (
        path.startswith("docs/")
        and path.lower().endswith(KINDS)
        and path not in READ_BY_TESTS
        and not path.startswith(BUILT_FOLDERS)
    )


def decide(event: str, base: str, head: str, changed: list[str]) -> tuple[bool, str]:
    """Whether to build, and why."""
    if event != "pull_request":
        return True, f"the event is `{event}`, and only a pull request can skip the builds"
    if base != "dev":
        return True, f"the pull request is into `{base}` and not into `dev` (a release builds everything)"
    if head.startswith(SERVO_MERGE_BRANCH):
        return True, "a merge of Servo builds everything"
    if not changed:
        return True, "the list of changed files is empty"
    for path in changed:
        if not is_document(path):
            return True, f"`{path}` is not a document that the builds can do without"
    return False, f"all {len(changed)} changed files are documents that no build and no test reads"


# The label with which a draft gets the whole.
FULL_LABEL = "full-checks"

# The parts of each build workflow: (group, title). Each is a job of its own there, with the group as its id and
# the title in its name (etc/ci/check_checks_doc.py compares them).
LINUX_PARTS = [
    {"group": "build", "title": "(build, smoke tests, window)"},
    {"group": "unit", "title": "(unit tests)"},
    {"group": "engines", "title": "(engine tests)"},
    {"group": "pages", "title": "(page tests)"},
    {"group": "boa", "title": "(servoshell on Boa)"},
]
WINDOWS_PARTS = [
    {"group": "build", "title": "(build, smoke tests, crates)"},
    {"group": "window", "title": "(browser window, UI Automation)"},
    {"group": "unit", "title": "(unit tests)"},
    {"group": "boa", "title": "(servoshell on Boa)"},
]
PARTS = {"linux": LINUX_PARTS, "windows": WINDOWS_PARTS}
LINUX_DRAFT = {"build", "unit"}

# Files that say how every crate is built, and the build workflows.
CONCERNS_WINDOWS = (
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    ".github/workflows/build-linux.yml",
    ".github/workflows/build-windows.yml",
)
# A line of Rust that chooses code by the system.
CODE_BY_SYSTEM = re.compile(
    r"""\bcfg\w*!?\s*[({][^\]{};]{0,200}?\b(?:windows|unix)\b|target_os\s*=\s*"(?:windows|linux)"|target_family"""
    r"""|\bwindows_sys::|\bwinapi::"""
)
# A section of a Cargo.toml that builds the crate differently on a system.
CRATE_BY_SYSTEM = re.compile(r"^\[target\.[^\n]*\b(?:windows|unix|linux|macos|target_family)\b", re.M)


def is_short(event: str, base: str, draft: bool, labels: list[str]) -> bool:
    """Whether this run does only the quick part of the builds."""
    return event == "pull_request" and base == "dev" and draft and FULL_LABEL not in labels


def concerns_windows(path: str, read) -> bool:
    """Whether a change to this file may build or behave differently on Windows. `read` gives the texts of a file,
    before the change and after it, and nothing for a file that is not there."""
    if path in CONCERNS_WINDOWS or "windows" in path.lower() or path.endswith(".ps1"):
        return True
    if path.startswith(("docs/", "tests/wpt/")):
        return False
    if path.endswith(".rs") and any(CODE_BY_SYSTEM.search(text) for text in read(path)):
        return True
    folder = os.path.dirname(path)
    while folder:
        manifests = read(f"{folder}/Cargo.toml")
        if manifests:
            return any(CRATE_BY_SYSTEM.search(text) for text in manifests) or any(
                CODE_BY_SYSTEM.search(text) for text in read(f"{folder}/build.rs")
            )
        folder = os.path.dirname(folder)
    return False


def parts_to_run(system: str, short: bool, changed: list[str], read) -> list[dict]:
    """The parts that run."""
    if not short or not changed:
        return PARTS[system]
    if system == "linux":
        groups = LINUX_DRAFT
    else:
        groups = set()
        for path in changed:
            if concerns_windows(path, read):
                groups.add("unit")
                # The unit tests of our own crates are steps of other parts (`mach test-unit` leaves them out).
                if path.startswith(("preck/shell/", "preck/uia-check/")):
                    groups.add("window")
                elif path.startswith("preck/"):
                    groups.add("build")
    return [part for part in PARTS[system] if part["group"] in groups]


def parts_text(parts: list[dict]) -> str:
    """The output `parts`. The jobs of the parts look for `"group":"<id>"` in it, so it has no spaces."""
    return json.dumps(parts, separators=(",", ":"))


def git(*arguments: str) -> str:
    return subprocess.run(["git", *arguments], check=True, capture_output=True, text=True, encoding="utf-8").stdout


def changed_files() -> list[str]:
    """What a pull request changes: the checked-out merge commit against its first parent, the base branch."""
    parents = git("rev-list", "--parents", "-n", "1", "HEAD").split()[1:]
    if len(parents) != 2:
        return []
    # Without rename detection, a renamed file is listed under its old name and its new one.
    return [path for path in git("diff", "--name-only", "--no-renames", "-z", parents[0], "HEAD").split("\0") if path]


def before_and_after(path: str) -> list[str]:
    """A file of a pull request, in the base branch and in the merge commit, each where it is there."""
    texts = []
    for commit in ("HEAD^1", "HEAD"):
        shown = subprocess.run(["git", "show", f"{commit}:{path}"], capture_output=True)
        if shown.returncode == 0:
            texts.append(shown.stdout.decode("utf-8", errors="replace"))
    return texts


def run_decide() -> int:
    event = os.environ["GITHUB_EVENT_NAME"]
    base = os.environ.get("BASE_REF", "")
    changed = changed_files() if event == "pull_request" else []
    build, reason = decide(event, base, os.environ.get("HEAD_REF", ""), changed)
    labels = json.loads(os.environ.get("LABELS") or "null") or []
    short = is_short(event, base, os.environ.get("DRAFT") == "true", labels)
    for path in changed:
        print(f"changed: {path}")
    said = f"{'The builds are needed' if build else 'The builds are skipped'}: {reason}."
    outputs = {"build": "true" if build else "false", "short": "true" if short else "false"}
    system = os.environ.get("SYSTEM")
    if system:
        parts = parts_to_run(system, short, changed, before_and_after)
        outputs["parts"] = parts_text(parts)
        if short and build:
            groups = ", ".join(part["group"] for part in parts) or "none"
            said += f" A draft, so only these parts run: {groups}. Mark it ready, or add the label `{FULL_LABEL}`."
    print(said)
    # The reason holds a file name, which must stay on its line.
    outputs["reason"] = " ".join(said.split())
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
        file.write("".join(f"{name}={value}\n" for name, value in outputs.items()))
    return 0


def named_documents(path: str, text: str, documents: list[str]) -> set[str]:
    """The documents that a file of code names, other than in a comment."""
    if path.endswith(".ps1"):
        text = POWERSHELL_COMMENT.sub("", text)
    lines = [line for line in text.split("\n") if not COMMENT.match(line)]
    names_docs = path.startswith("docs/") or any(NAMES_DOCS.search(line) for line in lines)
    bare = path.endswith((".yml", ".yaml", ".sh", ".ps1"))
    found: set[str] = set()
    for line in lines:
        literals = QUOTED.findall(line) + (BARE.findall(line) if bare else [])
        if path.endswith((".js", ".mjs")):
            literals += TEMPLATE.findall(line)
        for literal in literals:
            name = re.sub(r"/+", "/", literal.replace("\\", "/"))
            if (path, name) in ONLY_NAMED:
                continue
            # `format!("{name}.md")` can be any name.
            name = re.sub(r"\{[^}]*\}", "*", name)
            if "docs/" in name:
                name = name[name.index("docs/") :]
                if "*" in name:
                    found.update(d for d in documents if fnmatch.fnmatchcase(d, name))
                elif is_document(name):
                    found.add(name)
            elif names_docs:
                # A name that is joined to a folder of `docs/` somewhere else in the file.
                name = re.sub(r"^(\.{0,2}/)+", "", name)
                if name.lower() in KINDS:
                    continue
                found.update(d for d in documents if fnmatch.fnmatchcase(d, "*/" + name))
    return {d for d in found if is_document(d)}


def code_to_read(files: list[str], read) -> list[str]:
    """The code that a build or a test can run: all of it outside `docs/`, and what that code names inside."""
    code = [p for p in files if p.endswith(CODE) and not p.startswith(NOT_READ) and p not in RUN_BY_STYLE]
    outside = [p for p in code if not p.startswith("docs/")]
    inside = [p for p in code if p.startswith("docs/")]
    words: set[str] = set()
    pending = outside
    while pending:
        for path in pending:
            lines = (line for line in read(path).split("\n") if not COMMENT.match(line))
            words.update(word for line in lines for word in re.findall(r"[\w-]+(?:\.[\w-]+)+", line))
        # A program of `docs/` that is run can run another one.
        pending = [p for p in inside if os.path.basename(p) in words]
        inside = [p for p in inside if p not in pending]
        outside += pending
    return outside


# A job (not a step) with `always()` in its condition: the `if:` of a job is indented by four spaces, and the lines that
# a folded condition goes on in by more.
JOB_ALWAYS = re.compile(r"^    if:(?:.*\n(?= {5}|\n))*?.*\balways\(\)", re.M)


def jobs_that_outlive_their_run(files: list[str], read) -> list[str]:
    """A job with `always()` still waits for a runner when a newer push has cancelled its run."""
    return [
        f'{path} has a job with `always()`: use `!cancelled()` (docs/checks.md, "Concurrency")'
        for path in files
        if path.startswith(".github/workflows/") and JOB_ALWAYS.search(read(path))
    ]


def check(files: list[str], read) -> list[str]:
    documents = [path for path in files if is_document(path)]
    problems = []
    for path in code_to_read(files, read):
        for document in sorted(named_documents(path, read(path), documents)):
            problems.append(f"{path} names {document}")
    for document in READ_BY_TESTS:
        if document not in files:
            problems.append(f"READ_BY_TESTS holds {document}, which is not in the tree")
    return problems


def run_check() -> int:
    root = git("rev-parse", "--show-toplevel").strip()
    os.chdir(root)
    files = [path for path in git("ls-files", "-z").split("\0") if path and os.path.isfile(path)]

    def read(path: str) -> str:
        with open(path, encoding="utf-8", errors="replace") as file:
            return file.read()

    problems = check(files, read)
    outliving = jobs_that_outlive_their_run(files, read)
    for problem in [*problems, *outliving]:
        print(f"error: {problem}")
    if problems:
        print(
            "A pull request that changes only such a document would not build (etc/ci/builds_needed.py).\n"
            "If a build or a test reads the document, add it to READ_BY_TESTS. If the code only names it,\n"
            "add the pair to ONLY_NAMED."
        )
    if problems or outliving:
        return 1
    print(f"Every document that the code names builds: {len(READ_BY_TESTS)} documents.")
    return 0


def self_test() -> int:
    failures = []

    def expect(what: str, got, wanted) -> None:
        if got != wanted:
            failures.append(f"{what}: got {got!r}, wanted {wanted!r}")

    def builds(changed, event="pull_request", base="dev", head="someone/1-thing") -> bool:
        return decide(event, base, head, changed)[0]

    spec = "docs/design/proxy.md"
    expect("a specification", builds([spec]), False)
    expect("a picture", builds(["docs/design/ux/a.PNG", spec]), False)
    expect("a push", builds([spec], event="push"), True)
    expect("another event", builds([spec], event="merge_group"), True)
    expect("a release", builds([spec], base="main"), True)
    expect("no base", builds([spec], base=""), True)
    expect("a merge of Servo", builds([spec], head="upstream-merge/2026-12-16"), True)
    expect("no files", builds([]), True)
    for path in READ_BY_TESTS:
        expect(path, builds([path]), True)
    for path in (
        "components/script/lib.rs",
        "README.md",
        "preck/shell/README.md",
        "docs/design/probe/probe.py",
        "docs/media-probe/media-probe.html",
        "docs/media-probe/media-probe.expected.txt",
        "docs/third-party-licences/windows-build/index.md",
        "docs.md",
        ".github/workflows/clippy.yml",
    ):
        expect(path, builds([path]), True)
        expect(f"a specification and {path}", builds([spec, path]), True)

    def short(event="pull_request", base="dev", draft=True, labels=()) -> bool:
        return is_short(event, base, draft, list(labels))

    expect("a draft", short(), True)
    expect("a draft with another label", short(labels=["security"]), True)
    expect("a draft that asks for the whole", short(labels=["security", "full-checks"]), False)
    expect("a ready pull request", short(draft=False), False)
    expect("a draft into main", short(base="main"), False)
    expect("a push, whatever it says", short(event="push"), False)

    sample_tree = {
        "components/plain/Cargo.toml": '[dependencies]\nlog = "1"\n',
        "components/plain/src/lib.rs": "#[cfg(test)]\nmod tests;\n",
        "components/plain/src/system.rs": "#[cfg(windows)]\nfn f() {}\n",
        "components/split/Cargo.toml": "[target.'cfg(windows)'.dependencies]\n",
        "components/split/src/lib.rs": "",
        "components/scripted/Cargo.toml": "[dependencies]\n",
        "components/scripted/build.rs": 'if env("CARGO_CFG") == "x" && cfg!(windows) {}',
        "components/scripted/src/lib.rs": "",
        "docs/design/a.rs": "#[cfg(windows)]\nfn f() {}\n",
    }

    def texts_of(path: str) -> list[str]:
        return [sample_tree[path]] if path in sample_tree else []

    for path, wanted in (
        ("components/plain/src/lib.rs", False),
        ("components/plain/src/system.rs", True),
        ("components/plain/Cargo.toml", False),
        ("components/split/src/lib.rs", True),
        ("components/scripted/src/lib.rs", True),
        ("components/plain/src/windows.rs", True),
        ("components/plain/src/Windows/a.rs", True),
        ("etc/ci/a.ps1", True),
        ("Cargo.lock", True),
        ("Cargo.toml", True),
        ("rust-toolchain.toml", True),
        (".github/workflows/build-linux.yml", True),
        (".github/workflows/build-windows.yml", True),
        (".github/workflows/style.yml", False),
        ("docs/design/a.rs", False),
        ("README.md", False),
    ):
        expect(f"concerns Windows: {path}", concerns_windows(path, texts_of), wanted)
    for line in (
        "#[cfg(unix)]",
        '#[cfg(any(\n    target_vendor = "a",\n    windows\n))]',
        "#[cfg_attr(not(windows), allow(x))]",
        'if cfg!(target_os = "linux") {',
        '#[cfg(target_family = "x")]',
        "use windows_sys::Win32;",
        "use winapi::um;",
    ):
        expect(line, bool(CODE_BY_SYSTEM.search(line)), True)
    for line in ("#[cfg(test)]\nfn windows() {}", '#[cfg(target_os = "android")]', "let windows = 1;"):
        expect(line, bool(CODE_BY_SYSTEM.search(line)), False)
    gone = {"a/b.rs": ["#[cfg(windows)]", ""]}
    expect("code that is gone", concerns_windows("a/b.rs", lambda p: gone.get(p, [])), True)

    def groups(system: str, changed: list[str], short=True) -> list[str]:
        return [part["group"] for part in parts_to_run(system, short, changed, texts_of)]

    plain = "components/plain/src/lib.rs"
    split = "components/split/src/lib.rs"
    every_linux = ["build", "unit", "engines", "pages", "boa"]
    every_windows = ["build", "window", "unit", "boa"]
    expect("Linux, not a draft", groups("linux", [plain], short=False), every_linux)
    expect("Windows, not a draft", groups("windows", [plain], short=False), every_windows)
    expect("Linux, a draft", groups("linux", [plain]), ["build", "unit"])
    expect("a draft with no list of files", groups("windows", []), every_windows)
    expect("Windows, a draft that does not concern it", groups("windows", [plain]), [])
    expect("Windows, a draft that concerns it", groups("windows", [plain, split]), ["unit"])
    expect("the window's crate", groups("windows", ["preck/shell/src/windows.rs"]), ["window", "unit"])
    expect("the check of UI Automation", groups("windows", ["preck/uia-check/src/windows.rs"]), ["window", "unit"])
    expect("another crate of ours", groups("windows", ["preck/process/src/windows.rs"]), ["build", "unit"])
    expect("a crate of ours that does not concern Windows", groups("windows", ["preck/x/README.md"]), [])
    for system, rows in PARTS.items():
        for row in rows:
            looked_for = f'"group":"{row["group"]}"'
            expect(f"{system}: the job of {row['group']} finds itself", looked_for in parts_text(rows), True)

    documents = [spec, "docs/design/ux/tabs.md", "docs/a/notes.md"]

    def named(text: str, path: str = "preck/x/src/lib.rs") -> set[str]:
        return named_documents(path, text, documents)

    expect("include_str", named('include_str!("../../../docs/design/proxy.md");'), {spec})
    expect("concat", named('    "/../../docs/design/proxy.md"'), {spec})
    expect("backslashes", named("$page = 'docs\\design\\proxy.md'", "etc/ci/a.ps1"), {spec})
    expect("not in the tree yet", named('read("docs/new.md")'), {"docs/new.md"})
    expect("a joined name", named('root.join("../../docs/design").join("proxy.md")'), {spec})
    expect("a joined path", named('let d = "../../docs/design";\nd.join("ux/tabs.md")'), {"docs/design/ux/tabs.md"})
    expect("a made-up name", named('format!("../../docs/a/{n}.md")'), {"docs/a/notes.md"})
    expect("unquoted in a workflow", named("run: cat docs/a/notes.md", ".github/workflows/a.yml"), {"docs/a/notes.md"})
    expect("a template", named("read(`docs/design/proxy.md`)", "preck/a.mjs"), {spec})
    expect("prose in a docstring", named('"""As `docs/design/proxy.md` says."""', "etc/a.py"), set())
    expect("a comment", named('// include_str!("docs/design/proxy.md")\n# "docs/design/proxy.md"'), set())
    for line in (
        '#[doc = include_str!("../../../docs/design/proxy.md")]',
        '#![doc = include_str!("../../../docs/design/proxy.md")]',
        '#[test_case("../../docs/design/proxy.md")]',
        '#[cfg(test)] const A: &str = include_str!("../../../docs/design/proxy.md");',
        '    *text = read("../../docs/design/proxy.md");',
        '/* why */ include_str!("../../../docs/design/proxy.md");',
    ):
        expect(line, named(line), {spec})
    expect("block comments", named('/* "docs/a/notes.md"\n * "docs/a/notes.md"\n */\n/* "docs/a/notes.md" */'), set())
    texts = {"x.rs": '#[test_case("docs/a/run.py")]', "docs/a/run.py": f'"{spec}"'}
    expect(
        "a program of docs that an attribute names",
        check([*texts, spec, *READ_BY_TESTS], lambda p: texts.get(p, "")),
        [f"docs/a/run.py names {spec}"],
    )
    expect("another proxy.md", named('dir.join("proxy.md")'), set())
    expect("a listed one", named('include_str!("docs/design/ux/commands.md")'), set())
    expect("only named", named("see docs/shell.md", ".github/workflows/build-windows.yml"), set())
    tree = ["x.rs", spec, *READ_BY_TESTS]
    expect("check finds it", check(tree, lambda _: f'"{spec}"'), [f"x.rs names {spec}"])
    texts = {
        "x.py": 'run("docs/a/run.py")',
        "docs/a/run.py": 'open("docs/design/proxy.md")',
        "docs/a/idle.py": f'"{spec}"',
    }
    expect(
        "a program of docs that is run",
        check([*texts, spec, *READ_BY_TESTS], lambda p: texts.get(p, "")),
        [f"docs/a/run.py names {spec}"],
    )
    expect("a PowerShell comment", named('<#\n  "docs/design/proxy.md"\n#>', "etc/ci/a.ps1"), set())
    expect("check passes", check(tree, lambda _: ""), [])

    def outliving(text: str, path: str = ".github/workflows/a.yml") -> int:
        return len(jobs_that_outlive_their_run([path], lambda _: text))

    expect("a job with always()", outliving("  a:\n    if: ${{ always() }}\n"), 1)
    expect("always() beside another test", outliving("    if: ${{ always() && x }}\n"), 1)
    expect("a job with !cancelled()", outliving("    if: ${{ !cancelled() }}\n"), 0)
    expect("a step with always()", outliving("        if: ${{ always() }}\n"), 0)
    expect("not a workflow", outliving("    if: always()\n", "etc/a.py"), 0)
    expect("a folded condition", outliving("    if: >-\n      ${{ always() }}\n    runs-on: x\n"), 1)
    expect(
        "a folded step",
        outliving("      - if: >-\n          ${{ always() }}\n        if: >-\n          ${{ always() }}\n"),
        0,
    )
    expect("a step after a job's condition", outliving("    if: x\n    steps:\n      - if: always()\n"), 0)
    expect("a listed file that is gone", len(check(["x.rs"], lambda _: "")), len(READ_BY_TESTS))

    for failure in failures:
        print(f"self-test failed: {failure}")
    if not failures:
        print("self-test passed")
    return 1 if failures else 0


def main() -> int:
    commands = {"decide": run_decide, "check": run_check, "--self-test": self_test}
    if len(sys.argv) != 2 or sys.argv[1] not in commands:
        print(__doc__)
        return 2
    return commands[sys.argv[1]]()


if __name__ == "__main__":
    sys.exit(main())
