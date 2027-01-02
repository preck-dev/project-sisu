// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a child writes (issue #936).
//!
//! A child is given no handle to the first process's standard streams: it could write to the
//! terminal or the log as if it were the first process, and on some systems read what is typed.
//! It gets a pipe of its own for standard output and one for standard error, and nothing for
//! standard input. The first process reads each pipe on a thread of its own and passes what
//! comes on to its own stream of the same kind, a line at a time, each line marked with the
//! process that wrote it: `[content 4242] ...`, `[worker 4300] ...` or `[media 4301] ...`.
//!
//! What a child writes is not to be trusted, so it is read with limits:
//!
//! * a line that would be more than [`LONGEST_MARKED_LINE`] bytes as it is passed on is passed
//!   on in pieces, each marked and written at once, so that whoever reads this process's output
//!   does not cut a line, or mix it with another, where the child's text would begin one;
//! * control characters other than a tab, the line and paragraph separators and the controls of
//!   the direction of text are written out (`\x1b`, `\u{2028}`), so that a child cannot move the
//!   cursor of a terminal, or make a line that looks like one of another process;
//! * once more than [`BURST`] bytes, and then more than [`PER_SECOND`] bytes a second, would
//!   be passed on for a child, the rest is left out, and a line says how many lines that was.
//!   The bytes are those that are written, with the marks, the characters written out and these
//!   lines (only the last one, when a pipe ends, is not counted). The pipe is read all the
//!   same, so the child is not held up, and it cannot fill a log or keep the others waiting.
//!
//! A line is passed on only when it is whole (or too long, or the child has ended), so a child
//! that stops in the middle of one keeps nobody else from writing.

use std::fmt::Write as _;
use std::io::{self, Read, Write};
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::kind::ChildKind;

/// The most bytes of a line that is passed on, with its mark and its newline. It is `PIPE_BUF`
/// of Linux, the most that is written to a pipe without another writer's text coming inside it,
/// and less than journald takes as one line.
const LONGEST_MARKED_LINE: usize = 4096;

/// What a child may write at once before the limit by time holds.
const BURST: u64 = 8 * 1024 * 1024;

/// What a child may go on writing every second, once it has used [`BURST`].
const PER_SECOND: u64 = 1024 * 1024;

/// How long the launcher waits, when it collects a child that has ended, for what the child
/// wrote to be passed on. The pipe closes with the child, so this takes no time unless the
/// first process's own output is stuck, or something that the child started holds the pipe.
pub(crate) const DRAIN: Duration = Duration::from_secs(1);

/// How long a child that says that it is ending has to do so, before it is ended.
#[cfg(target_os = "linux")]
const END_LIMIT: Duration = Duration::from_millis(1500);

/// Sees each line of a child's error output, before it is passed on, and `None` once the output
/// has ended. It answers `true` for a child that says that it is ending: on Linux, one that has
/// not done so 1.5 s later is ended (issue #2797). What a child writes is not to be trusted.
pub type ErrorWatch = Box<dyn FnMut(Option<&[u8]>) -> bool + Send>;

static WATCH: OnceLock<fn(ChildKind) -> ErrorWatch> = OnceLock::new();

/// Have `watch` make an [`ErrorWatch`] for every child that is started from here on. Only the
/// first call counts.
pub fn watch_child_errors(watch: fn(ChildKind) -> ErrorWatch) {
    let _ = WATCH.set(watch);
}

/// Whether [`watch_child_errors`] has been called: for the tests of who calls it.
#[doc(hidden)]
pub fn child_errors_watched() -> bool {
    WATCH.get().is_some()
}

/// An [`ErrorWatch`] with the means to end the child that it watches.
struct Watched {
    watch: ErrorWatch,
    /// Opened while the child's number is its own, and so never that of another process.
    #[cfg(target_os = "linux")]
    child: Option<OwnedFd>,
    ending: bool,
}

impl Watched {
    fn new(kind: ChildKind, pid: u32) -> Option<Watched> {
        let watch = WATCH.get()?(kind);
        #[cfg(not(target_os = "linux"))]
        let _ = pid;
        Some(Watched {
            watch,
            #[cfg(target_os = "linux")]
            child: pidfd(pid),
            ending: false,
        })
    }

    fn see(&mut self, line: Option<&[u8]>) {
        if !(self.watch)(line) || self.ending {
            return;
        }
        self.ending = true;
        #[cfg(target_os = "linux")]
        if let Some(child) = self.child.take() {
            // Without the thread the child ends by itself, as it does without this.
            let _ = thread::Builder::new()
                .name("ChildEndLimit".to_owned())
                .spawn(move || end_after(child, END_LIMIT));
        }
    }
}

#[cfg(target_os = "linux")]
fn pidfd(pid: u32) -> Option<OwnedFd> {
    // SAFETY: `pidfd_open` takes a number and flags and touches no memory of ours.
    let descriptor = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    // SAFETY: the call returned a new descriptor, which nothing else owns.
    (descriptor >= 0).then(|| unsafe { OwnedFd::from_raw_fd(descriptor as RawFd) })
}

/// End the process of `child` after `limit`, if it is still there.
#[cfg(target_os = "linux")]
fn end_after(child: OwnedFd, limit: Duration) {
    thread::sleep(limit);
    // SAFETY: the call takes numbers and a null pointer. It fails for a process that has ended.
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            child.as_raw_fd(),
            libc::SIGKILL,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
}

/// How many readers have not yet come to the end of their pipe.
static READING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Wait, for at most `limit`, until everything that the children have written has been passed
/// on. A pipe ends when its child does, so the first process calls this as it shuts down, after
/// its children were told to end: what one wrote last is not lost with this process.
pub fn drain_child_output(limit: Duration) {
    let (count, done) = &READING;
    let guard = count.lock().unwrap_or_else(PoisonError::into_inner);
    drop(
        done.wait_timeout_while(guard, limit, |count| *count > 0)
            .unwrap_or_else(PoisonError::into_inner),
    );
}

/// One of the readers in [`READING`], for as long as this lives.
struct Reading;

impl Reading {
    fn start() -> Reading {
        *READING.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Reading
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        *READING.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        READING.1.notify_all();
    }
}

/// The readers of one child's pipes.
#[derive(Debug)]
pub(crate) struct Output {
    /// Closes when both readers have ended.
    ended: Receiver<()>,
}

impl Output {
    /// Pass on what comes out of `output` and `error` to this process's standard output and
    /// standard error, marked as written by process `pid`.
    pub(crate) fn forward(
        kind: ChildKind,
        pid: u32,
        output: impl Read + Send + 'static,
        error: impl Read + Send + 'static,
    ) -> io::Result<Output> {
        let (ends, ended) = channel();
        let mark = mark(kind, pid);
        // One allowance for the child, not one for each of its streams.
        let allowance = Arc::new(Mutex::new(Allowance::new(
            BURST,
            PER_SECOND,
            Instant::now(),
        )));
        read_on_a_thread(&mark, output, io::stdout(), &allowance, ends.clone(), None)?;
        let watched = Watched::new(kind, pid);
        read_on_a_thread(&mark, error, io::stderr(), &allowance, ends, watched)?;
        Ok(Output { ended })
    }

    /// Wait, for at most `limit`, until all that the child wrote has been passed on.
    pub(crate) fn wait(&self, limit: Duration) {
        // Nothing is ever sent: the channel disconnects when both readers have dropped their
        // ends of it.
        let ended = self.ended.recv_timeout(limit);
        debug_assert!(!matches!(ended, Ok(())));
        if ended == Err(RecvTimeoutError::Timeout) {
            log::warn!("Not all output of a child process could be passed on in time");
        }
    }
}

fn mark(kind: ChildKind, pid: u32) -> String {
    let kind = match kind {
        ChildKind::Content => "content",
        ChildKind::Worker => "worker",
        ChildKind::Media => "media",
        ChildKind::Compiler => "compiler",
    };
    format!("[{kind} {pid}] ")
}

fn read_on_a_thread(
    mark: &str,
    pipe: impl Read + Send + 'static,
    to: impl Write + Send + 'static,
    allowance: &Arc<Mutex<Allowance>>,
    ends: Sender<()>,
    watched: Option<Watched>,
) -> io::Result<()> {
    let mark = mark.to_owned();
    let allowance = allowance.clone();
    let reading = Reading::start();
    thread::Builder::new()
        .name("ChildOutput".to_owned())
        .spawn(move || {
            pass_on(&mark, pipe, to, &allowance, watched);
            drop((reading, ends));
        })?;
    Ok(())
}

/// Read `pipe` to its end and write it to `to`, as the module's documentation says.
fn pass_on(
    mark: &str,
    mut pipe: impl Read,
    to: impl Write,
    allowance: &Mutex<Allowance>,
    mut watched: Option<Watched>,
) {
    let mut passing = Passing {
        mark,
        to,
        allowance,
        left_out: 0,
    };
    let mut buffer = [0; 4096];
    let mut line = Vec::new();
    let longest = longest_kept(mark);
    loop {
        let read = match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        for &byte in &buffer[..read] {
            if byte == b'\n' {
                let whole = line.strip_suffix(b"\r").unwrap_or(&line);
                if let Some(watched) = &mut watched {
                    watched.see(Some(whole));
                }
                passing.line(whole);
                line.clear();
                continue;
            }
            // Cut before the first byte of a character, not inside one.
            let continues = byte & 0xc0 == 0x80;
            if line.len() >= longest && (!continues || line.len() >= longest + 3) {
                passing.line(&line);
                line.clear();
            }
            line.push(byte);
        }
    }
    if !line.is_empty() {
        passing.line(&line);
    }
    if let Some(watched) = &mut watched {
        watched.see(None);
    }
    // The last notice is written whatever the allowance says: one for each pipe.
    let notice = passing.notice();
    passing.write(&notice);
}

/// The most bytes of a line that are kept before it is passed on as it is: what fits in one
/// line after `mark`, with room for the rest of a character and the newline. So a line in which
/// nothing has to be written out is not cut a second time.
fn longest_kept(mark: &str) -> usize {
    LONGEST_MARKED_LINE - mark.len() - 4
}

/// Where the lines of one pipe go.
struct Passing<'a, W: Write> {
    mark: &'a str,
    to: W,
    allowance: &'a Mutex<Allowance>,
    /// The lines that were left out since the last one that was passed on.
    left_out: u64,
}

impl<W: Write> Passing<'_, W> {
    fn line(&mut self, line: &[u8]) {
        for piece in marked(self.mark, line) {
            // The allowance is for what is written: the marked line with its characters written
            // out, and the notice before it.
            let notice = self.notice();
            let allowed = self
                .allowance
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take((notice.len() + piece.len()) as u64, Instant::now());
            if !allowed {
                self.left_out += 1;
                continue;
            }
            self.left_out = 0;
            self.write(&notice);
            self.write(&piece);
        }
    }

    /// The line that says how many lines were left out, or nothing if none was.
    fn notice(&self) -> String {
        if self.left_out == 0 {
            return String::new();
        }
        format!(
            "{}preck-process: {} lines of this process's output were left out: it wrote more \
             than is passed on\n",
            self.mark, self.left_out
        )
    }

    fn write(&mut self, text: &str) {
        // In one write, so that no other line comes between the mark and the text. An error is
        // that nobody reads the first process's output; the child's pipe is read all the same.
        let _ = self.to.write_all(text.as_bytes());
    }
}

/// `line` with the mark before it and a newline after it, with nothing in it that is more than
/// text; in several such lines if it would be longer than [`LONGEST_MARKED_LINE`].
fn marked(mark: &str, line: &[u8]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut marked = mark.to_owned();
    let mut written = String::new();
    for character in String::from_utf8_lossy(line).chars() {
        written.clear();
        match character {
            // The line and paragraph separators, which many programs show as the end of a
            // line, and the characters that change the direction of what follows them.
            '\u{2028}' |
            '\u{2029}' |
            '\u{61c}' |
            '\u{200e}' |
            '\u{200f}' |
            '\u{202a}'..='\u{202e}' |
            '\u{2066}'..='\u{2069}' => {
                let _ = write!(written, "\\u{{{:x}}}", u32::from(character));
            },
            _ if character != '\t' && character.is_control() => {
                let _ = write!(written, "\\x{:02x}", u32::from(character));
            },
            _ => written.push(character),
        }
        if marked.len() + written.len() + 1 > LONGEST_MARKED_LINE {
            marked.push('\n');
            lines.push(std::mem::replace(&mut marked, mark.to_owned()));
        }
        marked.push_str(&written);
    }
    marked.push('\n');
    lines.push(marked);
    lines
}

/// How many bytes a child may still write.
struct Allowance {
    left: u64,
    most: u64,
    per_second: u64,
    counted_to: Instant,
}

impl Allowance {
    fn new(most: u64, per_second: u64, now: Instant) -> Allowance {
        Allowance {
            left: most,
            most,
            per_second,
            counted_to: now,
        }
    }

    /// Whether `bytes` may be written at `now`; if so, they are taken.
    fn take(&mut self, bytes: u64, now: Instant) -> bool {
        let passed = now.saturating_duration_since(self.counted_to);
        let gained = (passed.as_micros() * u128::from(self.per_second) / 1_000_000) as u64;
        // Time that has not yet made a byte is not counted, so that it is not lost.
        if gained > 0 {
            self.left = self.left.saturating_add(gained).min(self.most);
            self.counted_to = now;
        }
        match self.left.checked_sub(bytes) {
            Some(left) => {
                self.left = left;
                true
            },
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn passed_on(input: &[u8], most: u64) -> String {
        let mut written = Vec::new();
        let allowance = Mutex::new(Allowance::new(most, 0, Instant::now()));
        pass_on("[content 7] ", input, &mut written, &allowance, None);
        String::from_utf8(written).expect("what is passed on is text")
    }

    #[test]
    fn each_line_is_marked_and_the_last_needs_no_newline() {
        assert_eq!(
            passed_on(b"one\r\ntwo\n\nthree", u64::MAX),
            "[content 7] one\n[content 7] two\n[content 7] \n[content 7] three\n"
        );
    }

    #[test]
    fn control_characters_are_written_out() {
        assert_eq!(
            passed_on(
                b"a\x1b[2J\rpreck-broker: x\ty\x7f \xc2\x9b \xff\n",
                u64::MAX
            ),
            "[content 7] a\\x1b[2J\\x0dpreck-broker: x\ty\\x7f \\x9b \u{fffd}\n"
        );
    }

    #[test]
    fn line_separators_and_direction_controls_are_written_out() {
        assert_eq!(
            passed_on(
                "a\u{2028}preck-broker: x\u{202e}y\u{2029}\u{2066}\u{200f}\n".as_bytes(),
                u64::MAX
            ),
            "[content 7] a\\u{2028}preck-broker: x\\u{202e}y\\u{2029}\\u{2066}\\u{200f}\n"
        );
    }

    /// What is written, one entry for each write.
    #[derive(Default)]
    struct Writes(Vec<Vec<u8>>);

    impl Write for Writes {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.push(bytes.to_vec());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn no_line_that_is_passed_on_is_longer_than_one_write_to_a_pipe() {
        // 16 KiB each of what is written longer than it came: a control character, a byte
        // that is not UTF-8, and a control character of two bytes.
        for unit in [&b"\x01"[..], b"\xff", b"\xc2\x9b"] {
            let input = unit.repeat(16 * 1024 / unit.len());
            let mut writes = Writes::default();
            let allowance = Mutex::new(Allowance::new(u64::MAX, 0, Instant::now()));
            pass_on("[content 7] ", &input[..], &mut writes, &allowance, None);
            assert!(writes.0.len() > 1);
            for write in &writes.0 {
                assert!(write.len() <= 4096, "{unit:?}: {}", write.len());
                assert!(write.starts_with(b"[content 7] "), "{unit:?}");
                assert_eq!(
                    write.iter().position(|&b| b == b'\n'),
                    Some(write.len() - 1)
                );
            }
        }
    }

    #[test]
    fn a_long_line_is_passed_on_in_marked_pieces() {
        // The limit falls inside the two bytes of `é`, which stay together.
        let longest = longest_kept("[content 7] ");
        let input = format!("{}é{}", "a".repeat(longest - 1), "b".repeat(10));
        let out = passed_on(input.as_bytes(), u64::MAX);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2, "{}", out.len());
        assert_eq!(
            lines[0],
            format!("[content 7] {}é", "a".repeat(longest - 1))
        );
        assert_eq!(lines[1], format!("[content 7] {}", "b".repeat(10)));
    }

    #[test]
    fn a_line_without_an_end_does_not_grow_without_limit() {
        // Bytes that only continue a character: there is no place to cut before one.
        let out = passed_on(&vec![0x80; 3 * LONGEST_MARKED_LINE], u64::MAX);
        assert!(out.lines().count() >= 2);
    }

    #[test]
    fn what_is_over_the_allowance_is_left_out_and_counted() {
        // Room for two lines of 16 bytes each, with the mark and the newline.
        assert_eq!(
            passed_on(b"aaa\nbbb\nccc\nddd\n", 32),
            "[content 7] aaa\n[content 7] bbb\n[content 7] preck-process: 2 lines of this \
             process's output were left out: it wrote more than is passed on\n"
        );
    }

    /// The length of the longest notice that the tests below can cause.
    const NOTICE: usize = 128;

    #[test]
    fn what_is_written_out_counts_against_the_allowance() {
        // A control character is written as four bytes, a byte that is not UTF-8 as three.
        for byte in [0x01, 0xff] {
            let most = 100_000;
            let out = passed_on(&vec![byte; 40 * LONGEST_MARKED_LINE], most);
            assert!(out.len() <= most as usize + NOTICE, "{byte}: {}", out.len());
        }
    }

    /// Empty lines, one piece every few milliseconds.
    struct Slowly(u32);

    impl Read for Slowly {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Ok(0);
            }
            self.0 -= 1;
            thread::sleep(Duration::from_millis(5));
            buffer.fill(b'\n');
            Ok(buffer.len())
        }
    }

    #[test]
    fn the_notices_count_against_the_allowance() {
        let (most, per_second) = (2_000, 20_000);
        let mut written = Vec::new();
        let start = Instant::now();
        let allowance = Mutex::new(Allowance::new(most, per_second, start));
        pass_on("[content 7] ", Slowly(100), &mut written, &allowance, None);
        let gained = start.elapsed().as_secs_f64() * per_second as f64;
        let out = String::from_utf8(written).unwrap();
        assert!(out.contains("were left out"));
        assert!(
            out.len() <= most as usize + gained as usize + NOTICE,
            "{} bytes, {gained} gained",
            out.len()
        );
    }

    #[test]
    fn draining_waits_for_a_pipe_that_is_still_open() {
        let (pipe, end) = io::pipe().unwrap();
        let allowance = Arc::new(Mutex::new(Allowance::new(u64::MAX, 0, Instant::now())));
        let (ends, _ended) = channel();
        read_on_a_thread("[content 7] ", pipe, io::sink(), &allowance, ends, None).unwrap();

        let limit = Duration::from_millis(100);
        let start = Instant::now();
        drain_child_output(limit);
        assert!(start.elapsed() >= limit);

        // And no longer than until the pipe has ended.
        drop(end);
        let start = Instant::now();
        drain_child_output(Duration::from_secs(60));
        assert!(start.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn the_watch_sees_every_line_and_then_the_end() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let watched = Watched {
            watch: Box::new(move |line| {
                record.lock().unwrap().push(line.map(<[u8]>::to_vec));
                false
            }),
            #[cfg(target_os = "linux")]
            child: None,
            ending: false,
        };
        // Also a line that is left out of what is passed on.
        let allowance = Mutex::new(Allowance::new(0, 0, Instant::now()));
        pass_on(
            "[content 7] ",
            &b"one\r\ntwo\n"[..],
            io::sink(),
            &allowance,
            Some(watched),
        );
        assert_eq!(
            *seen.lock().unwrap(),
            [Some(b"one".to_vec()), Some(b"two".to_vec()), None]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_that_says_it_is_ending_and_does_not_is_ended() {
        use std::os::unix::process::ExitStatusExt;

        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .expect("a child");
        let mut watched = Watched {
            watch: Box::new(|_| true),
            child: pidfd(child.id()),
            ending: false,
        };
        let started = Instant::now();
        watched.see(Some(b"ending"));
        let status = child.wait().expect("its end");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
        let took = started.elapsed();
        assert!(
            took >= END_LIMIT && took < Duration::from_secs(30),
            "{took:?}"
        );
    }

    #[test]
    fn the_allowance_comes_back_with_time() {
        let start = Instant::now();
        let mut allowance = Allowance::new(100, 10, start);
        assert!(allowance.take(100, start));
        assert!(!allowance.take(1, start));
        assert!(!allowance.take(11, start + Duration::from_secs(1)));
        assert!(allowance.take(10, start + Duration::from_secs(1)));
        // Never more than the most.
        assert!(!allowance.take(101, start + Duration::from_secs(1000)));
    }
}
