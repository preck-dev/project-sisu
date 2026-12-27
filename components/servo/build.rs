// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Writes `mod multiprocess { .. }` for the test program `tests/multiprocess.rs`: one module for
//! each file of `tests/multiprocess/`, so that a new test file needs no line in a list that every
//! pull request shares. It is a build script and not a macro because Cargo then notices a file
//! that is new in the folder, also in a checkout that has been built before.

use std::path::PathBuf;
use std::{env, fs};

fn main() {
    println!("cargo::rerun-if-changed=tests/multiprocess");

    let variable = |name: &str| PathBuf::from(env::var_os(name).expect("Cargo sets this variable"));
    let folder = variable("CARGO_MANIFEST_DIR").join("tests/multiprocess");

    let mut files: Vec<PathBuf> = fs::read_dir(folder)
        .expect("tests/multiprocess should be readable")
        .map(|entry| entry.expect("tests/multiprocess should be readable").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .collect();
    files.sort();

    let mut modules = String::from("mod multiprocess {\n");
    for path in &files {
        let name = path
            .file_stem()
            .and_then(|name| name.to_str())
            .expect("The name of a test file should be UTF-8");
        let path = path
            .to_str()
            .expect("The path of a test file should be UTF-8");
        modules.push_str(&format!("#[path = {path:?}]\npub(crate) mod {name};\n"));
    }
    modules.push_str("}\n");

    fs::write(variable("OUT_DIR").join("multiprocess_files.rs"), modules)
        .expect("The list of the test files should be writable");
}
