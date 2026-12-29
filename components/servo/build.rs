// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Writes the `mod` lines of the engine's two large test programs, so that a new test file needs no
//! line in a list that every pull request shares:
//!
//! * `mod engine { .. }` for `tests/engine.rs`: one module for each file of `tests/` that is not a
//!   program of its own (issue #2318: a program for each file took about 1.1 GiB each).
//! * `mod multiprocess { .. }` for `tests/multiprocess.rs`: one module for each file of
//!   `tests/multiprocess/`.
//!
//! It is a build script and not a macro because Cargo then notices a file that is new in a folder,
//! also in a checkout that has been built before.

use std::path::PathBuf;
use std::{env, fs};

/// The files of `tests/` that are programs of their own. `Cargo.toml` has a `[[test]]` for each.
const PROGRAMS: [&str; 3] = ["engine", "multiprocess", "multiprocess_image_codec"];

fn main() {
    // Cargo looks at every file below the folder, `tests/multiprocess/` too.
    println!("cargo::rerun-if-changed=tests");

    write_modules("tests", "engine", &PROGRAMS);
    write_modules("tests/multiprocess", "multiprocess", &[]);
}

/// Writes `$OUT_DIR/{module}_files.rs`: `mod {module}` with one module for each `.rs` file that is
/// directly in `folder` and is not named in `left_out`.
fn write_modules(folder: &str, module: &str, left_out: &[&str]) {
    let variable = |name: &str| PathBuf::from(env::var_os(name).expect("Cargo sets this variable"));

    let mut files: Vec<PathBuf> = fs::read_dir(variable("CARGO_MANIFEST_DIR").join(folder))
        .expect("The folder of the test files should be readable")
        .map(|entry| {
            entry
                .expect("The folder of the test files should be readable")
                .path()
        })
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .collect();
    files.sort();

    let mut modules = format!("mod {module} {{\n");
    for path in &files {
        let name = path
            .file_stem()
            .and_then(|name| name.to_str())
            .expect("The name of a test file should be UTF-8");
        if left_out.contains(&name) {
            continue;
        }
        let path = path
            .to_str()
            .expect("The path of a test file should be UTF-8");
        modules.push_str(&format!("#[path = {path:?}]\npub(crate) mod {name};\n"));
    }
    modules.push_str("}\n");

    fs::write(
        variable("OUT_DIR").join(format!("{module}_files.rs")),
        modules,
    )
    .expect("The list of the test files should be writable");
}
