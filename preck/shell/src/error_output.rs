// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The window's lines for the error output, written without waiting for whoever reads it
//! (issue #2553). A program that starts the browser with that output on a pipe and does not read
//! it fills the pipe, and a write then waits: here a thread of its own does, and the window goes
//! on. While it waits, lines are kept up to [`ROOM`], further ones are dropped, and the next line
//! that finds room says how many.
//!
//! `note!` takes what `eprintln!` takes. [`flush`] is called before the program ends.
//!
//! Not written this way: the engine's log and the message of a panic. The log says only errors
//! unless `RUST_LOG` asks for more, and to take them in would mean to redirect the output of the
//! whole process, where the last words of a crash could be lost.

use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, LazyLock};
use std::thread;
use std::time::{Duration, Instant};

/// How many lines wait for a reader before further ones are dropped.
const ROOM: usize = 1000;

/// How long the end of the program waits for a reader.
const AT_THE_END: Duration = Duration::from_secs(1);

macro_rules! note {
    ($($said:tt)*) => {
        $crate::error_output::line(format!($($said)*))
    };
}

/// A line, and how many were dropped before it.
type Line = (usize, String);

struct Lines {
    send: SyncSender<Line>,
    waiting: Arc<AtomicUsize>,
    dropped: AtomicUsize,
}

impl Lines {
    fn new(mut out: impl Write + Send + 'static, room: usize) -> Lines {
        let (send, receive) = sync_channel::<Line>(room);
        let waiting = Arc::new(AtomicUsize::new(0));
        let written = waiting.clone();
        // Without the thread the lines are dropped: the receiver goes with the closure.
        let _ = thread::Builder::new()
            .name("ErrorOutput".to_owned())
            .spawn(move || {
                for (dropped, line) in receive {
                    // What cannot be written is given up: `eprintln!` would panic instead.
                    if dropped > 0 {
                        let _ = writeln!(
                            out,
                            "preck-shell: {dropped} lines were left out: the error output was \
                             not read"
                        );
                    }
                    let _ = writeln!(out, "{line}");
                    written.fetch_sub(1, Ordering::SeqCst);
                }
            });
        Lines {
            send,
            waiting,
            dropped: AtomicUsize::new(0),
        }
    }

    fn line(&self, line: String) {
        let dropped = self.dropped.swap(0, Ordering::SeqCst);
        self.waiting.fetch_add(1, Ordering::SeqCst);
        if self.send.try_send((dropped, line)).is_err() {
            self.waiting.fetch_sub(1, Ordering::SeqCst);
            self.dropped.fetch_add(dropped + 1, Ordering::SeqCst);
        }
    }

    /// Waits until every line that was taken is written, but no longer than `limit`.
    fn flush(&self, limit: Duration) {
        let started = Instant::now();
        while self.waiting.load(Ordering::SeqCst) > 0 && started.elapsed() < limit {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

static ERRORS: LazyLock<Lines> = LazyLock::new(|| Lines::new(io::stderr(), ROOM));

/// Hands a line over to be written, and returns at once.
pub fn line(line: String) {
    ERRORS.line(line);
}

/// Gives the lines that were handed over a moment to be written, before the program ends.
pub fn flush() {
    ERRORS.flush(AT_THE_END);
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, channel};

    use super::*;

    /// An output that takes nothing until it is let go, as a full pipe.
    struct Unread {
        started: Sender<()>,
        go: Receiver<()>,
        written: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for Unread {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let _ = self.started.send(());
            // An error once the sender is gone: from then on everything is taken.
            let _ = self.go.recv();
            self.written.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn an_output_that_is_not_read_holds_nothing_up() {
        let (started, has_started) = channel();
        let (let_go, go) = channel();
        let written = Arc::new(Mutex::new(Vec::new()));
        let out = Unread {
            started,
            go,
            written: written.clone(),
        };
        // On a thread of its own, so that a window that would wait fails the test.
        let (done, is_done) = channel();
        thread::spawn(move || {
            let lines = Lines::new(out, 2);
            lines.line("line 0".to_owned());
            // The writer holds line 0 and waits: two more are kept, three are dropped.
            has_started.recv().unwrap();
            for number in 1..6 {
                lines.line(format!("line {number}"));
            }
            lines.flush(Duration::from_millis(20));
            done.send(lines).unwrap();
        });
        let lines = is_done
            .recv_timeout(Duration::from_secs(30))
            .expect("the lines and the flush returned");
        assert!(written.lock().unwrap().is_empty());

        drop(let_go);
        lines.flush(Duration::from_secs(30));
        lines.line("after".to_owned());
        lines.flush(Duration::from_secs(30));
        assert_eq!(
            String::from_utf8(written.lock().unwrap().clone()).unwrap(),
            "line 0\nline 1\nline 2\n\
             preck-shell: 3 lines were left out: the error output was not read\n\
             after\n"
        );
    }
}
