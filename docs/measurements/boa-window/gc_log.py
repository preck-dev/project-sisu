#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Prepares the sources of a measured build so that the collectors' pauses can be read (issue #1871).

Usage: gc_log.py on|off sm|boa

A content process is given only the variables on a written list, in a release build too, so both collectors'
variables (JS_GC_PROFILE, BOA_GC_LOG) are put on that list. SpiderMonkey prints its pauses itself; Boa does
not, so a few lines are put into Cargo's checkout of our Boa (run `cargo fetch` first). So that no other build
pays for either, "off" takes them out again.
"""

import os
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
LIST = 'const EVERY_SYSTEM: &[&str] = &["TZ"];'
LIST_ADDED = 'const EVERY_SYSTEM: &[&str] = &["TZ", "BOA_GC_LOG", "JS_GC_PROFILE"];'
ANCHOR = "    fn collect(gc: &mut BoaGc) {\n"
ADDED = """        struct Timed(std::time::Instant);
        impl Drop for Timed {
            fn drop(&mut self) {
                if std::env::var_os("BOA_GC_LOG").is_some() {
                    eprintln!("BOAGC {:.3}", self.0.elapsed().as_secs_f64() * 1000.0);
                }
            }
        }
        let _timed = Timed(std::time::Instant::now());
"""


def change(source: Path, plain: str, changed: str, on: bool) -> None:
    text = source.read_text(encoding="utf-8").replace(changed, plain)
    if text.count(plain) != 1:
        sys.exit(f"gc_log.py: {source} has not the one line that this expects: {plain.strip()}")
    if on:
        text = text.replace(plain, changed)
    source.write_text(text, encoding="utf-8", newline="\n")


def boa_collectors() -> list[Path]:
    with open(ROOT / "Cargo.toml", "rb") as handle:
        revision = tomllib.load(handle)["workspace"]["dependencies"]["boa_gc"]["rev"]
    home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    found = list(home.glob(f"git/checkouts/boa-*/{revision[:7]}/core/gc/src/lib.rs"))
    if not found:
        sys.exit(f"gc_log.py: no checkout of Boa at {revision} under {home}: run cargo fetch")
    return found


def main() -> None:
    if len(sys.argv) != 3 or sys.argv[1] not in ("on", "off") or sys.argv[2] not in ("sm", "boa"):
        sys.exit(__doc__)
    on = sys.argv[1] == "on"
    change(ROOT / "preck" / "process" / "src" / "environment.rs", LIST, LIST_ADDED, on)
    if sys.argv[2] == "boa":
        for source in boa_collectors():
            change(source, ANCHOR, ANCHOR + ADDED, on)


if __name__ == "__main__":
    main()
