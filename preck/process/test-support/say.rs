// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the test child does for the tests of its output (issue #936, `tests/output.rs`): it
//! writes to its standard streams what the payload asks for.

use std::fs::File;
use std::io::Write;
use std::sync::OnceLock;

static TRACE_PIPE: OnceLock<Option<File>> = OnceLock::new();

/// Take the pipe for a crash trace, if this child was given one.
pub fn keep_trace_pipe() {
    let _ = TRACE_PIPE.set(preck_process::take_trace_pipe());
}

/// Do what `what` says, and return what to answer and whether to stay until ended.
pub fn say(what: &str) -> (String, bool) {
    match what {
        // Much, and then one last line, so that a launcher that does not wait for it at the
        // child's end has not passed it all on.
        "lines" => {
            println!("to standard output");
            let line = "x".repeat(1023);
            for _ in 0..4096 {
                eprintln!("{line}");
            }
            eprintln!("the last to standard error");
            (String::new(), false)
        },
        // One line, and the end.
        "last words" => {
            println!("last words");
            (String::new(), false)
        },
        "one line" => {
            eprintln!("one line");
            (String::new(), true)
        },
        // The start of a line, and no more.
        "half" => {
            let mut error = std::io::stderr();
            error.write_all(b"half a line").expect("the pipe is read");
            error.flush().expect("the pipe is read");
            (String::new(), true)
        },
        // More than is passed on. This returns only if the pipe is read to the end.
        "flood" => {
            let line = "y".repeat(1023);
            for _ in 0..20 * 1024 {
                eprintln!("{line}");
            }
            (String::new(), true)
        },
        // The lines of a trace as text of a page could bring them to the error output.
        "forged trace" => {
            eprintln!("preck-crash signal 11");
            eprintln!("{}preck-crash signal 11", "x".repeat(5000));
            eprintln!("preck-crash end");
            (String::new(), true)
        },
        // The same lines where a crash handler writes them.
        "trace" => {
            let mut pipe = TRACE_PIPE
                .get()
                .and_then(Option::as_ref)
                .expect("a pipe for the trace");
            pipe.write_all(b"preck-crash signal 11\npreck-crash end\n")
                .expect("the pipe is read");
            (String::new(), true)
        },
        "hold" => (standard_streams(), true),
        // Into the pipe of its sound.
        "sound" => {
            let mut pipe = preck_process::content_sound_pipe().expect("there is a pipe");
            pipe.write_all(b"the sound of the child")
                .expect("the pipe is read");
            (String::new(), false)
        },
        other => panic!("nothing is known as {other:?}"),
    }
}

/// On Windows, what only the child can say of itself: how many processes share its console
/// (none: it has no console), and the numbers of its standard handles.
#[cfg(windows)]
fn standard_streams() -> String {
    use windows_sys::Win32::System::Console::{
        GetConsoleProcessList, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    let mut processes = [0u32; 4];
    // SAFETY: the call writes at most as many numbers as it is told there is room for; the
    // other calls only return a number.
    #[allow(unsafe_code)]
    let (console, input, output, error) = unsafe {
        (
            GetConsoleProcessList(processes.as_mut_ptr(), processes.len() as u32),
            GetStdHandle(STD_INPUT_HANDLE) as usize,
            GetStdHandle(STD_OUTPUT_HANDLE) as usize,
            GetStdHandle(STD_ERROR_HANDLE) as usize,
        )
    };
    format!("{console} {input} {output} {error}")
}

/// Elsewhere the test reads it from the system.
#[cfg(not(windows))]
fn standard_streams() -> String {
    String::new()
}
