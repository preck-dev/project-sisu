// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The compiler process (issue #1990): it is started by the first process, locks itself down,
//! compiles one module for whoever asked, and ends.

use std::io;
use std::process::ExitCode;

use preck_process::{CONTENT_PROCESS_ARGUMENT, enter};
use preck_wasm_compiler::{Task, compile, config};
use wasmtime::Engine;

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let token = match (arguments.next(), arguments.next()) {
        (Some(argument), Some(token)) if argument == CONTENT_PROCESS_ARGUMENT => token,
        _ => {
            eprintln!("this program is started by the browser");
            return ExitCode::FAILURE;
        },
    };
    match run(token) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        },
    }
}

fn run(token: String) -> io::Result<()> {
    // Nothing is received before the lockdown is on.
    let task: Task = enter(token)?.started()?;
    let bytes = task.from_requester.recv().map_err(io::Error::other)?;
    let engine = Engine::new(&config()).map_err(io::Error::other)?;
    // With no reply the asker sees the channel close, as when a limit ended the compiler.
    let Some(reply) = compile(&engine, &bytes) else {
        return Ok(());
    };
    task.to_requester.send(reply).map_err(io::Error::other)
}
