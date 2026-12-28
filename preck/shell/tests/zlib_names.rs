// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The program exports none of zlib's names (issue #1251). It holds zlib-rs, and the system's
//! libraries use the system's C zlib: a name that the program exports would take over some of their
//! calls, on a stream that the other zlib made. `etc/zlib-names-local.ver` keeps the names local.
//! The test reads the dynamic table of the built program with `nm`.

#![cfg(target_os = "linux")]

use std::process::Command;

/// The lines of `nm`: the arguments, then the program.
fn nm(arguments: &[&str]) -> String {
    let output = Command::new("nm")
        .args(arguments)
        .arg(env!("CARGO_BIN_EXE_preck-shell"))
        .output()
        .expect("nm (binutils) runs");
    assert!(output.status.success(), "nm failed: {output:?}");
    String::from_utf8(output.stdout).expect("nm writes text")
}

/// The names of zlib among the symbols that are defined in `lines`.
fn defined_zlib_names(lines: &str) -> Vec<&str> {
    lines
        .lines()
        .filter_map(
            |line| match line.split_whitespace().collect::<Vec<_>>()[..] {
                [_address, _kind, name] => Some(name),
                _ => None,
            },
        )
        .filter(|name| {
            [
                "adler32",
                "compress",
                "crc32",
                "deflate",
                "get_crc_table",
                "inflate",
                "uncompress",
                "zError",
                "zlib",
            ]
            .iter()
            .any(|start| name.starts_with(start))
        })
        .collect()
}

#[test]
fn the_program_exports_no_name_of_zlib() {
    // The control, in SpiderMonkey's build: zlib's C names are in the program, so there is a name
    // that could be exported. The build on Boa has nothing that asks for them (issue #2075), so
    // there the test says only that no such name is exported.
    if cfg!(feature = "spidermonkey") {
        assert!(
            defined_zlib_names(&nm(&[])).contains(&"inflate"),
            "the program does not define inflate, so the test would see nothing"
        );
    }
    let dynamic = nm(&["--dynamic"]);
    assert!(!dynamic.is_empty(), "the program has no dynamic table");
    assert_eq!(defined_zlib_names(&dynamic), Vec::<&str>::new());
}
