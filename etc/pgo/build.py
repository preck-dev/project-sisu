#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""A build that the compiler makes with a recorded profile (issue #561; docs/design/boa-speed.md, "Step 4").

    build.py --work DIR --program PROGRAM --as preck-shell|servoshell|preck-js-measure -- COMMAND...

COMMAND is the build, for example `./mach build --release -p preck-shell`, and PROGRAM the program that it
makes. It runs twice. The first build counts how often each piece of the program runs. That program then opens
the training pages (`pages/`, our own, and the public libraries that `libraries.tsv` pins), each in a run of its
own. The second build is told the counts. PROGRAM is the result; the counts are DIR/merged.profdata.

    --profile FILE   do not record: build once, with this file (to make the same program again, give the same --work)
    --check-only     build nothing: only check PROGRAM, as below (for a build without a profile); no --work, no COMMAND

At the end the finished PROGRAM runs a loop of 100 million rounds in WebAssembly (`pages/wasm.html#full`, issue #2677).
Pulley's tail loop ends it in a stack overflow if the compiler did not make its tail calls, and the build fails here.

What the training does not run, the compiler takes for rare. So two of the pages are opened over HTTP as well,
from a server on 127.0.0.1, and the window is drawn both by the processor and by `wgpu`. Three pages work in
animation frames; the window stays on each of them for more than ten seconds, and the training fails if the page has
not told the server by then that it is done.

Only Rust code is counted. DIR must be empty or not there, and its path must hold no space.
The training needs what the program needs: preck-shell wants a desktop.
"""

import argparse
import contextlib
import functools
import gzip
import hashlib
import http.server
import io
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.request
from collections.abc import Iterator

HERE = pathlib.Path(__file__).resolve().parent
PAGES = HERE / "pages"
PAGE_LIMIT = 170  # seconds for one page with the counting program, which is several times slower
OVER_HTTP = ("script", "text")  # the pages that are opened over HTTP too
IN_FRAMES = ("changes", "paint", "scroll")  # the pages that work in animation frames, and say when they are done
MUST_SAY = ("script", "http-script", "wasm", "check-wasm")  # the runs that fail without a page's `training script:`
MOST_IN_ONE_PLACE = 0.5  # of all counts; see `check`
SAID = re.compile(r"training script: (\d+) parts ran, (\d+) failed.*")


def libraries() -> list[list[str]]:
    lines = (HERE / "libraries.tsv").read_text(encoding="utf-8").splitlines()
    return [line.split("\t") for line in lines if line and not line.startswith("#")]


def fetch(package: str, version: str, checksum: str) -> bytes:
    """A package of the registry, refused if it is not the one that `libraries.tsv` names."""
    address = f"https://registry.npmjs.org/{package}/-/{package.split('/')[-1]}-{version}.tgz"
    for attempt in range(4):
        try:
            with urllib.request.urlopen(address, timeout=60) as answer:
                data = answer.read()
            break
        except OSError as error:
            if attempt == 3:
                sys.exit(f"build.py: {address}: {error}")
            time.sleep(10 * (attempt + 1))
    found = hashlib.sha256(data).hexdigest()
    if found != checksum:
        sys.exit(f"build.py: {address} has the SHA-256 sum {found}, not {checksum}")
    return data


def prepare(folder: pathlib.Path) -> None:
    """The pages with the libraries beside them, in `folder`."""
    shutil.copytree(PAGES, folder)
    (folder / "libraries").mkdir()
    for name, package, version, checksum, path in libraries():
        with tarfile.open(fileobj=io.BytesIO(fetch(package, version, checksum)), mode="r:gz") as archive:
            member = archive.extractfile(path)
            assert member is not None, f"{package} {version} has no {path}"
            (folder / "libraries" / f"{name}.js").write_bytes(member.read())


class Server(http.server.ThreadingHTTPServer):
    """Sends the files of one folder and remembers their names, and when a page said that it was done."""

    def __init__(self, folder: pathlib.Path) -> None:
        super().__init__(("127.0.0.1", 0), functools.partial(Handler, directory=str(folder)))
        self.sent: set[str] = set()
        self.done: dict[str, float] = {}


class Handler(http.server.SimpleHTTPRequestHandler):
    """Packs each file with gzip, as most sites do."""

    protocol_version = "HTTP/1.1"
    server: Server

    def do_GET(self) -> None:
        if self.path.startswith("/done-"):
            self.server.done.setdefault(self.path.removeprefix("/done-"), time.monotonic())
            self.send_response(204)
            self.end_headers()
            return
        file = pathlib.Path(self.translate_path(self.path))
        if not file.is_file():
            self.send_error(404)
            return
        data = gzip.compress(file.read_bytes())
        self.send_response(200)
        self.send_header("Content-Type", self.guess_type(str(file)))
        self.send_header("Content-Encoding", "gzip")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)
        self.server.sent.add(file.name)

    def log_message(self, format: str, *args: object) -> None:
        pass


@contextlib.contextmanager
def served(folder: pathlib.Path) -> Iterator[Server]:
    server = Server(folder)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        yield server
    finally:
        server.shutdown()


def runs(kind: str, program: str, folder: pathlib.Path, site: str) -> list[tuple[str, list[str], dict[str, str]]]:
    """The runs that make the profile: a name, a command and its own variables for each."""
    if kind == "preck-js-measure":
        # No page: the libraries and our script, as files.
        own = re.search(r'<script id="own">(.*?)</script>', (PAGES / "script.html").read_text(encoding="utf-8"), re.S)
        assert own is not None
        # Without a page `script.html` cannot say how it went, so its last value is asked for.
        text = own[1].replace('if (typeof console === "object") console.log(said);', "globalThis.said = said;")
        (folder / "own.js").write_text(text, encoding="utf-8")
        (folder / "names.js").write_text("var self = this, console = { log() {}, warn() {}, error() {} };\n")
        # jQuery ends with an error, because there is no document; our script then leaves it out.
        files = [str(folder / "libraries" / f"{row[0]}.js") for row in libraries()]
        prelude = ["--prelude", str(folder / "names.js")]
        return [("script", [program, *prelude, "--after", "said", *files, str(folder / "own.js")], {})] * 2
    pages = [(page.stem, page.as_uri()) for page in sorted(folder.glob("*.html"))]
    pages += [(f"http-{name}", f"{site}/{name}.html") for name in OVER_HTTP]
    if kind == "servoshell":
        common = [program, "--headless", "--exit", "--output"]
        return [(name, [*common, str((folder / name).with_suffix(".png")), address], {}) for name, address in pages]
    # The window: each page until it is drawn, then a page that is scrolled for ten seconds, and the self-check.
    # Where there is a graphics card the window is drawn by `wgpu`, so these two run with it as well.
    # `--screenshot` ends ten pictures after the load, long before the pages of IN_FRAMES are done. `--check-smooth`
    # stays for more than ten seconds.
    # The page with WebAssembly runs in the window's own process, whose counts are surely written.
    common = [program, "--no-profile"]
    smooth = [program, "--check-smooth", (folder / "boxes.html").as_uri()]  # keeps nothing; refuses --no-profile
    return [
        *(
            (
                name,
                [*common, *(["--one-process"] if name == "wasm" else []), "--screenshot"]
                + [str((folder / name).with_suffix(".png")), address],
                {},
            )
            for name, address in pages
        ),
        *((f"whole-{name}", [program, "--check-smooth", f"{site}/{name}.html"], {}) for name in IN_FRAMES),
        ("smooth", smooth, {}),
        ("check", [*common, "--check"], {}),
        ("smooth-wgpu", smooth, {"ICED_BACKEND": "wgpu"}),
        ("check-wgpu", [*common, "--check"], {"ICED_BACKEND": "wgpu"}),
    ]


def train(kind: str, program: str, work: pathlib.Path) -> None:
    folder = work / "training"
    prepare(folder)
    # %m: one file for each program, which runs add to; %p: a process of its own does not wait for another.
    env = dict(os.environ, LLVM_PROFILE_FILE=str(work / "counts" / "%m-%p.profraw"))
    with served(folder) as server:
        for name, command, own in runs(kind, program, folder, f"http://127.0.0.1:{server.server_port}"):
            server.sent.clear()
            server.done.clear()
            started = time.monotonic()
            train_once(name, command, env | own, folder)
            # A page that says "not found" is drawn, too, and ends well.
            if name.startswith("http-") and f"{name.removeprefix('http-')}.html" not in server.sent:
                sys.exit(f"build.py: training {name} never asked for its page")
            if name.startswith("whole-"):
                page = name.removeprefix("whole-")
                if page not in server.done:
                    sys.exit(f"build.py: training {name} ended before the page had done all its frames")
                print(f"  {page}.html was done after {server.done[page] - started:.1f} s", flush=True)


def train_once(name: str, command: list[str], env: dict[str, str], folder: pathlib.Path) -> None:
    started = time.monotonic()
    try:
        done = subprocess.run(
            command, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=PAGE_LIMIT, cwd=folder
        )
    except subprocess.TimeoutExpired as late:
        sys.exit(f"build.py: training {name} did not end in {PAGE_LIMIT} s\n{(late.stdout or b'')[-3000:]!r}")
    text = done.stdout.decode(errors="replace")
    said = SAID.search(text)
    print(f"training {name}: {time.monotonic() - started:.0f} s, exit code {done.returncode}", flush=True)
    if said:
        print(f"  {said[0]}", flush=True)
    if done.returncode != 0 or (said and said[2] != "0"):
        sys.exit(f"build.py: training {name} failed\n{text[-3000:]}")
    if name in MUST_SAY and not said:
        sys.exit(f"build.py: the training script did not say how it went\n{text[-3000:]}")


def check_wasm(kind: str, program: str, folder: pathlib.Path) -> None:
    """The loop of 100 million rounds in the finished program; see the top of this file."""
    if kind == "preck-js-measure":
        return
    page = (folder / "wasm.html").as_uri() + "#full"
    picture = str(folder / "check-wasm.png")
    if kind == "servoshell":
        command = [program, "--headless", "--exit", "--output", picture, page]
    else:
        # A release on Boa has WebAssembly only with content processes and the lockdown (issue #2131). A content
        # process that dies says nothing, and the run fails.
        command = [program, "--no-profile", "--multiprocess", "--sandbox", "--screenshot", picture, page]
    train_once("check-wasm", command, dict(os.environ), folder)


def merge(work: pathlib.Path) -> pathlib.Path:
    """The counts of all runs in one file, made by the LLVM tools of the pinned toolchain."""
    root = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True).stdout.strip()
    version = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    host = next(line.split()[1] for line in version.splitlines() if line.startswith("host:"))
    tool = pathlib.Path(root, "lib/rustlib", host, "bin", "llvm-profdata" + (".exe" if os.name == "nt" else ""))
    counts = sorted((work / "counts").glob("*.profraw"))
    if not counts:
        sys.exit("build.py: the training left no counts")
    merged = work / "merged.profdata"
    subprocess.run([str(tool), "merge", "-o", str(merged), *map(str, counts)], check=True)
    digest = hashlib.sha256(merged.read_bytes()).hexdigest()
    print(f"profile: {len(counts)} files, merged {merged.stat().st_size / 1e6:.1f} MB, SHA-256 {digest}", flush=True)
    check(tool, merged)
    return merged


def check(tool: pathlib.Path, merged: pathlib.Path) -> None:
    """Stop if one place holds most of the counts.

    The compiler takes for rare what is far below the largest counts. For the remainder of two BigInts the counting
    build once wrote a random number of 15 digits, more than 99.99% of all counts, and with that profile next to
    nothing became faster. In sound profiles the largest count was 2 to 11% of the sum for Boa, and 20% for the
    window, where the processor filled rectangles pixel by pixel.
    """
    text = subprocess.run([str(tool), "show", str(merged)], capture_output=True, text=True, check=True).stdout
    found = {name: int(value) for name, value in re.findall(r"^(Maximum [a-z ]+|Total count): (\d+)$", text, re.M)}
    total = found.pop("Total count")
    share = max(found.values()) / max(total, 1)
    print(f"counts: {total} in the sum, the largest is {share:.1%} of it", flush=True)
    if share > MOST_IN_ONE_PLACE:
        sys.exit(f"build.py: one place holds more than half of all counts, so this profile is of no use\n{text}")


def build(command: list[str], flag: str, work: pathlib.Path, name: str) -> None:
    env = dict(os.environ)
    env["RUSTFLAGS"] = f"{env.get('RUSTFLAGS', '')} {flag}".strip()
    # Build scripts and macros count too while they run in the build. Their counts are not wanted.
    env["LLVM_PROFILE_FILE"] = str(work / "ignored" / "%m.profraw")
    if flag.startswith("-Cprofile-generate"):
        # A release has WebAssembly only with locked content processes (issue #2131), which write no counts. So the
        # counting program, which nobody gets, is not built as a release.
        env.pop("PRECK_RELEASE_TAG", None)
    if os.name == "nt" and command[0].startswith((".\\mach", "./mach")):
        # What `mach.bat` does; a list of arguments does not start a file of commands safely.
        command = ["uv", "run", "--frozen", "python", "mach", *command[1:]]
    print(f"build.py: {name}: RUSTFLAGS={env['RUSTFLAGS']} {' '.join(command)}", flush=True)
    started = time.monotonic()
    code = subprocess.run(command, env=env).returncode
    print(f"build.py: {name} took {time.monotonic() - started:.0f} s, exit code {code}", flush=True)
    if code != 0:
        sys.exit(code)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--work", type=pathlib.Path)
    parser.add_argument("--program", required=True)
    parser.add_argument("--as", dest="kind", required=True, choices=["preck-shell", "servoshell", "preck-js-measure"])
    parser.add_argument("--profile", type=pathlib.Path)
    parser.add_argument("--keep-counting", help="also keep a copy of the counting program here (for measuring)")
    parser.add_argument("--check-only", action="store_true")
    parser.add_argument("command", nargs="*")
    options = parser.parse_args()
    if options.check_only:
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
            shutil.copy2(PAGES / "wasm.html", folder)
            check_wasm(options.kind, str(pathlib.Path(options.program).resolve()), pathlib.Path(folder))
        return
    if not options.work or not options.command:
        parser.error("give --work and the build's command")
    work = options.work.resolve()
    if " " in str(work):
        sys.exit("build.py: the path of --work must hold no space (it goes into RUSTFLAGS)")
    if work.exists() and any(work.iterdir()):
        sys.exit(f"build.py: {work} is not empty")
    for folder in ("counts", "ignored"):
        (work / folder).mkdir(parents=True)
    if options.profile:
        # Under the name that a recording has: the path is one of the compiler's flags, which go into the program.
        profile = work / "merged.profdata"
        shutil.copy2(options.profile, profile)
    else:
        build(options.command, f"-Cprofile-generate={work / 'counts'}", work, "the counting build")
        program = str(pathlib.Path(options.program).resolve())
        if options.keep_counting:
            shutil.copy2(program, options.keep_counting)
        train(options.kind, program, work)
        profile = merge(work)
        os.remove(program)  # or a second build that made nothing would leave the counting program there
    build(options.command, f"-Cprofile-use={profile}", work, "the build with the profile")
    if not os.path.exists(options.program):
        sys.exit(f"build.py: the build made no {options.program}")
    if not (work / "training").exists():  # built with --profile
        (work / "training").mkdir()
        shutil.copy2(PAGES / "wasm.html", work / "training")
    check_wasm(options.kind, str(pathlib.Path(options.program).resolve()), work / "training")


if __name__ == "__main__":
    main()
