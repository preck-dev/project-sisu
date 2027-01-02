#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue #2931: replacing a file that another handle holds open, by std and by MoveFileExW alone.

set -o errexit
set -o nounset
set -o pipefail

mkdir -p probe
cat > probe/main.rs <<'END'
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

// REPLACE_EXISTING | WRITE_THROUGH
fn write_through(from: &Path, to: &Path) -> io::Result<()> {
    if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 1 | 8) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn with_fallback(from: &Path, to: &Path) -> io::Result<()> {
    match write_through(from, to) {
        Err(why) if why.kind() == io::ErrorKind::PermissionDenied => {
            fs::rename(from, to)?;
            OpenOptions::new().write(true).open(to)?.sync_all()
        },
        other => other,
    }
}

fn main() {
    let from = Path::new("jar.json.new");
    let to = Path::new("jar.json");
    let ways: [(&str, fn(&Path, &Path) -> io::Result<()>); 3] = [
        ("std::fs::rename", |a, b| fs::rename(a, b)),
        ("MoveFileExW write-through", write_through),
        ("write-through, then std + sync", with_fallback),
    ];
    // 7: read, write, delete. 5: read, delete. 3: read, write. 0: not held.
    for share in [0u32, 7, 5, 3] {
        for (name, rename) in ways {
            fs::write(to, "old").unwrap();
            fs::write(from, "new").unwrap();
            let held: Option<File> = (share != 0).then(|| {
                OpenOptions::new().read(true).share_mode(share).open(to).unwrap()
            });
            let result = rename(from, to);
            let now = fs::read_to_string(to);
            println!("RESULT held with share {share}: {name}: {result:?}, file now {now:?}");
            drop(held);
            let _ = fs::remove_file(from);
            let _ = fs::remove_file(to);
        }
    }
}
END
cd probe
rustc --version
rustc --edition 2024 main.rs
./main.exe | tee "${JOB_RESULTS}/summary.txt"
