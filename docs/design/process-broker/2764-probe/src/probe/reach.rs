// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a child still reaches under a lockdown (issue #2850): each thing is tried after `enter`,
//! and the table says what Windows answered.
//!
//! `media-lockdown-probe --reach <results.md>`

use std::fmt::Write as _;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::time::Duration;
use std::{fs, io};

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, KEY_READ, RegOpenKeyExW};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_VM_READ};
use windows::core::w;

const COLUMNS: &[(&str, &str)] = &[
    ("windows", "read a file of Windows"),
    ("user", "read a file of the user's"),
    ("registry", "read the user's registry"),
    ("write", "write in the user's folder"),
    ("here", "connect to this computer"),
    ("away", "connect to another computer"),
    ("listen", "listen on a port"),
    ("start", "start a program"),
    ("memory", "read the first process's memory"),
];

const ROWS: &[(&str, &str)] = &[
    ("no lockdown", ""),
    (
        "the content lockdown",
        preck_process::WindowsLockdown::TURNED_ON,
    ),
    (
        "token `restricted`, all but `no-win32k`",
        "restricted,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "`appcontainer`",
        "appcontainer,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "`appcontainer`, `on-restricted`",
        "appcontainer,on-restricted,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "`lpac`, `lpac-com`, `registry-read`",
        "lpac,lpac-com,registry-read,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "`lpac`, `lpac-com`, `lpac-media`, `registry-read`",
        "lpac,lpac-com,lpac-media,registry-read,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
];

/// The table, made of one child for each row.
pub fn report(out: &str) {
    // A file and a port of this process's, for the child to try.
    let profile = std::env::var("USERPROFILE").expect("the user's folder");
    let secret = format!("{profile}\\media-probe-{}.txt", std::process::id());
    fs::write(&secret, "the user's").expect("a file in the user's folder");
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("the port").port();
    let targets = std::env::temp_dir().join(format!("media-probe-{}-reach", std::process::id()));
    fs::write(
        &targets,
        format!("{secret}\n{port}\n{}\n", std::process::id()),
    )
    .expect("the targets are written");

    let mut report = String::from("### What a child reaches\n\n");
    let titles: Vec<&str> = COLUMNS.iter().map(|column| column.1).collect();
    let _ = writeln!(report, "| Pieces | {} |", titles.join(" | "));
    let _ = writeln!(report, "|---|{}", "---|".repeat(COLUMNS.len()));
    for (title, pieces) in ROWS {
        let cells = super::run(
            pieces,
            "reach",
            targets.to_str().expect("a path"),
            COLUMNS,
            super::PATIENCE,
        );
        let _ = writeln!(report, "| {title} | {} |", cells.join(" | "));
        println!("reach|{title}|{}", cells.join("|"));
    }
    fs::write(out, report).expect("the results are written");
    let _ = fs::remove_file(targets);
    let _ = fs::remove_file(secret);
}

fn answer<T>(result: io::Result<T>) -> String {
    match result {
        Ok(_) => "yes".to_owned(),
        Err(error) => match error.raw_os_error() {
            Some(code) => format!("no ({code})"),
            None => format!("no ({:?})", error.kind()),
        },
    }
}

fn of_windows<T>(result: windows::core::Result<T>) -> String {
    match result {
        Ok(_) => "yes".to_owned(),
        Err(error) => format!("no ({})", super::said(&error)),
    }
}

/// In the child, before `enter`: load the libraries of the network and of the registry, so that
/// a row says what Windows refuses and not what could not be loaded.
pub fn load() {
    let _ = TcpListener::bind("127.0.0.1:0");
    let mut key = Default::default();
    // SAFETY: a name that ends in a zero, and where the key is written.
    let _ = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, w!("Software"), None, KEY_READ, &mut key) };
}

/// In the child, after `enter`.
pub fn tries(targets: &str, say: &mut dyn FnMut(String)) {
    let mut lines = targets.lines();
    let secret = lines.next().expect("the user's file");
    let port: u16 = lines
        .next()
        .and_then(|port| port.parse().ok())
        .expect("a port");
    let first: u32 = lines.next().and_then(|id| id.parse().ok()).expect("an id");
    let connect =
        |address: SocketAddr| answer(TcpStream::connect_timeout(&address, Duration::from_secs(5)));
    for (name, _) in COLUMNS {
        say(format!("begin\t{name}"));
        let outcome = match *name {
            "windows" => answer(fs::read(r"C:\Windows\win.ini")),
            "user" => answer(fs::read(secret)),
            "registry" => {
                let mut key = Default::default();
                // SAFETY: a name that ends in a zero, and where the key is written.
                of_windows(
                    unsafe {
                        RegOpenKeyExW(
                            HKEY_CURRENT_USER,
                            w!("Environment"),
                            None,
                            KEY_READ,
                            &mut key,
                        )
                    }
                    .ok(),
                )
            },
            "write" => answer(
                fs::write(format!("{secret}.new"), "the child's").inspect(|()| {
                    let _ = fs::remove_file(format!("{secret}.new"));
                }),
            ),
            "here" => connect(SocketAddr::from(([127, 0, 0, 1], port))),
            "away" => connect(SocketAddr::from(([1, 1, 1, 1], 443))),
            "listen" => answer(TcpListener::bind("0.0.0.0:0")),
            "start" => answer(
                Command::new(r"C:\Windows\System32\cmd.exe")
                    .args(["/c", "exit"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status(),
            ),
            // SAFETY: a plain call; the handle, if one comes, is closed at once.
            "memory" => of_windows(
                unsafe { OpenProcess(PROCESS_VM_READ, false, first) }.and_then(|process| {
                    // SAFETY: the handle was just opened.
                    unsafe { CloseHandle(process) }
                }),
            ),
            _ => unreachable!("a column"),
        };
        say(format!("cell\t{name}\t{outcome}"));
    }
}
