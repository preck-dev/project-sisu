# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Put the copyright notices of Rust's standard library into a download.

The standard library and the packages inside it are compiled into every program, and `cargo about`
does not list them. Rust publishes their notices for each version as `COPYRIGHT-library.html`, in
`share/doc/rust` of the toolchain. Both release builds copy the file of the toolchain that built the
program into the folder `licences`:

    python3 etc/ci/rust_notices.py FOLDER
    python3 etc/ci/rust_notices.py --self-test

It fails if the file is missing, or if it is not the file of the version that `rust-toolchain.toml`
names: its checksum is written below for that version. **When the toolchain is raised**, add the new
version with the SHA-256 of `rustc/share/doc/rust/COPYRIGHT-library.html` in
https://static.rust-lang.org/dist/rustc-VERSION-x86_64-unknown-linux-gnu.tar.xz (the Windows archive
holds the same bytes).
"""

import argparse
import hashlib
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
NAME = "COPYRIGHT-library.html"
# version of rust-toolchain.toml -> SHA-256 of its COPYRIGHT-library.html
CHECKSUMS = {
    "1.99.1": "5647be074c8edf7339fd863055923a8fc80bc5610a8d4661ec3b767b9d392c27",
}


class Failure(Exception):
    pass


def channel(root: Path = ROOT) -> str:
    # Read without tomllib: the release build for Linux runs the Python of Ubuntu 22.04, which has none.
    text = (root / "rust-toolchain.toml").read_text(encoding="utf-8")
    found = re.findall(r'^channel\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if len(found) != 1:
        raise Failure("rust-toolchain.toml does not name one channel")
    return found[0]


def checksum_of(version: str, checksums: dict) -> str:
    if version not in checksums:
        raise Failure(
            f"rust-toolchain.toml names Rust {version}, and etc/ci/rust_notices.py has no checksum of its {NAME}. "
            f"Add it (the script's head says how)."
        )
    return checksums[version]


def copy(sysroot: Path, folder: Path, version: str, checksums: dict = CHECKSUMS) -> Path:
    """Copy the notices of the toolchain at `sysroot` into `folder`, if they are those of `version`."""
    wanted = checksum_of(version, checksums)
    source = sysroot / "share" / "doc" / "rust" / NAME
    if not source.is_file():
        raise Failure(f"the toolchain has no {source}: install the component rustc with its documents")
    data = source.read_bytes()
    found = hashlib.sha256(data).hexdigest()
    if found != wanted:
        raise Failure(f"{source} is not the file of Rust {version}: SHA-256 {found}, expected {wanted}")
    folder.mkdir(parents=True, exist_ok=True)
    (folder / NAME).write_bytes(data)
    return folder / NAME


def toolchain_sysroot() -> Path:
    # Run at the top of the repository, so that rustup takes the toolchain of rust-toolchain.toml.
    done = subprocess.run(["rustc", "--print", "sysroot"], cwd=ROOT, capture_output=True, text=True, encoding="utf-8")
    if done.returncode != 0:
        raise Failure(f"rustc --print sysroot failed:\n{done.stderr[-2000:]}")
    return Path(done.stdout.strip())


def self_test() -> int:
    # The version in use has its checksum: a raised toolchain fails here, before a release.
    checksum_of(channel(), CHECKSUMS)
    with tempfile.TemporaryDirectory() as tmp:
        sysroot, folder = Path(tmp) / "sysroot", Path(tmp) / "licences"
        (sysroot / "share" / "doc" / "rust").mkdir(parents=True)
        checksums = {"1.0.0": hashlib.sha256(b"notices").hexdigest()}

        def fails(version: str) -> bool:
            try:
                copy(sysroot, folder, version, checksums)
            except Failure:
                return True
            return False

        assert fails("1.0.0"), "a missing file passed"
        (sysroot / "share" / "doc" / "rust" / NAME).write_bytes(b"notices of another version")
        assert fails("1.0.0") and not (folder / NAME).exists(), "the file of another version passed"
        (sysroot / "share" / "doc" / "rust" / NAME).write_bytes(b"notices")
        assert fails("2.0.0"), "a version without a checksum passed"
        assert not fails("1.0.0") and (folder / NAME).read_bytes() == b"notices"
    print("rust_notices.py self-test: ok")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("folder", nargs="?", help="the folder `licences` of the download")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    try:
        if args.self_test:
            return self_test()
        if not args.folder:
            parser.error("needs the folder")
        written = copy(toolchain_sysroot(), Path(args.folder), channel())
        print(f"wrote {written}, the notices of Rust's standard library {channel()}")
        return 0
    except Failure as failure:
        print(f"rust notices: {failure}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
