// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The program as a content process (`--multiprocess`, `docs/design/process-launch.md`). The
//! engine starts this same program with `--content-process` and the name of a connection to the
//! process that started it.

use std::ffi::OsString;
use std::process::ExitCode;

/// The argument that the engine puts first (`preck_process::CONTENT_PROCESS_ARGUMENT`).
const ARGUMENT: &str = "--content-process";

/// If the program was started as a content process, runs it as one and answers the exit code to
/// end with. `main` calls this before it does anything else.
pub fn run_if_asked() -> Option<ExitCode> {
    match token(std::env::args_os().skip(1))? {
        Ok(token) => {
            crate::crash::install(crate::crash::Process::Child);
            servo::run_content_process(token, servo::ContentProcessParameters::default());
            Some(ExitCode::SUCCESS)
        },
        Err(message) => {
            eprintln!("preck-shell: {message}");
            Some(ExitCode::from(2))
        },
    }
}

/// The name of the connection, if the first of `args` asks for a content process. Only the first
/// is looked at, which is where the engine puts it: an address or the value of an option that
/// reads like it is not taken for it.
fn token(args: impl IntoIterator<Item = OsString>) -> Option<Result<String, String>> {
    let mut args = args.into_iter();
    if args.next()? != ARGUMENT {
        return None;
    }
    Some(
        args.next()
            .and_then(|token| token.into_string().ok())
            .ok_or_else(|| format!("{ARGUMENT} needs the name of a connection")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Option<Result<String, String>> {
        token(args.iter().map(OsString::from))
    }

    #[test]
    fn only_the_first_argument_makes_a_content_process() {
        assert_eq!(
            read(&["--content-process", "name"]),
            Some(Ok("name".to_string()))
        );
        assert!(matches!(read(&["--content-process"]), Some(Err(_))));
        assert_eq!(read(&[]), None);
        assert_eq!(read(&["--profile", "--content-process", "name"]), None);
    }
}
