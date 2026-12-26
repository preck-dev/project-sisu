# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Changes a tree of the Boa fork for this job alone (issue #1942).

trial.py trial TREE       prints each collection, and takes the size of the young part from BOA_YOUNG (MiB)
trial.py random TREE N    young collections at random intervals (seed N) up to 256 KiB, each of them checked
trial.py always TREE      a young collection at every allocation
trial.py checked TREE     switches the checks of boa_gc on in a release build
"""

import sys

kind, tree = sys.argv[1:3]
LIB = "core/gc/src/lib.rs"


def edit(path, old, new):
    with open(f"{tree}/{path}", encoding="utf-8") as file:
        text = file.read()
    if text.count(old) != 1:
        sys.exit(f"{path}: found {text.count(old)} times: {old[:60]!r}")
    with open(f"{tree}/{path}", "w", encoding="utf-8") as file:
        file.write(text.replace(old, new))


def append(path, text):
    with open(f"{tree}/{path}", "a", encoding="utf-8") as file:
        file.write(text)


if kind == "trial":
    with open(f"{tree}/{LIB}", encoding="utf-8") as file:
        young = "collect_young(gc, outside);" in file.read()
    said = 'eprintln!("GC {} {} {}", "%s", start.elapsed().as_micros(), gc.runtime.bytes_allocated);'
    edit(LIB, "            Collector::collect(gc);\n\n" if not young else "        Collector::collect(gc);\n\n",
         "let start = std::time::Instant::now(); Collector::collect(gc); " + said % "full" + "\n\n")
    if young:
        edit(LIB, "                Collector::collect_young(gc, outside);\n",
             "let start = std::time::Instant::now(); let seen = control::young_bytes();"
             "Collector::collect_young(gc, outside); " + said % "young" +
             'let now = control::young_bytes(); eprintln!("GCY {} {}", now.0 - seen.0, now.1 - seen.1);\n')
        edit("cli/src/main.rs", "fn main() -> Result<()> {\n",
             'fn main() -> Result<()> {\n    if let Ok(mib) = std::env::var("BOA_YOUNG") {\n'
             '        boa_gc::control::set_young(mib.parse::<usize>().expect("MiB") << 20);\n    }\n')
elif kind == "random":
    seed = int(sys.argv[3])
    print(f"seed {seed}")
    edit(LIB, "saturating_add(outside) > control::young()", "saturating_add(outside) > random_young(gc.runtime.new_bytes)")
    edit(LIB, "const FLOOR: usize = 16 << 20;", "const FLOOR: usize = 1 << 20;")
    edit(LIB, "survived > new - new / 4 && control::young() > 0", "false")
    append(LIB, f"""
fn random_young(new: usize) -> usize {{
    thread_local!(static STATE: Cell<(u64, usize)> = const {{ Cell::new(({seed}, 0)) }});
    STATE.with(|state| {{
        let (mut x, mut limit) = state.get();
        if new == 0 {{
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            limit = 1 << ((x >> 33) % 19);
            state.set((x, limit));
        }}
        limit
    }})
}}
""")
elif kind == "always":
    edit(LIB, "const YOUNG: usize = 8 << 20;", "const YOUNG: usize = 0;")
elif kind == "checked":
    append("Cargo.toml", "\n[profile.release.package.boa_gc]\ndebug-assertions = true\n")
else:
    sys.exit(f"unknown: {kind}")
