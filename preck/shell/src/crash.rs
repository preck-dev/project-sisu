// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A crash leaves a small text file in the profile (issue #2797; `docs/shell.md`, "When the
//! browser crashes"). Nothing here sends anything.
//!
//! The window's process writes the file of its own crash, from the handler. A child process may
//! not write files under its lockdown: its handler says the same lines on its error output, for
//! the log, and on a pipe that is for nothing else. The first process reads that pipe
//! (`preck_process::watch_child_traces`) and writes the file. Nothing is taken from the error
//! output, which also carries panic messages and the log. A child that a page has taken over can
//! write anything to the pipe, so only a number and places that read as places are taken from it.
//!
//! The file holds the version, the system, the kind of process and of crash, and where in the
//! program each frame is (`preck-shell+0x1a2b`). `etc/crash_names.py` finds the names. No
//! name of a function is looked up here, which would open the program's file and write the
//! folders of the source.
//!
//! What a handler does takes no lock of ours. On Linux it does not allocate either; on Windows
//! the file is written with `std::fs`, which does.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use preck_process::{ChildKind, TraceWatch};

/// The folder of the traces, in the profile.
pub const FOLDER: &str = "crashes";

/// The most traces that are kept.
pub const MOST_FILES: usize = 5;

/// The most frames of a trace.
const MOST_FRAMES: usize = 64;

/// The most bytes of the text that names a frame by its place.
const PLACE_CAPACITY: usize = 300;

/// What a line of a child's trace begins with.
const MARK: &str = "preck-crash ";

/// How long after the last private window has closed nothing is written: its processes are
/// still ending.
const AFTER_PRIVATE: Duration = Duration::from_secs(30);

/// The name of the file of the `number`th newest trace, from 1.
pub fn file_name(number: usize) -> String {
    format!("crash-{number}.txt")
}

/// Which process a handler is installed in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Process {
    /// The one with the window, which writes its own file.
    Window,
    /// A child of it, which only says its trace.
    Child,
}

static IS_CHILD: AtomicBool = AtomicBool::new(false);

/// In a child that the first process watches: the pipe for its trace.
static TRACE_PIPE: OnceLock<File> = OnceLock::new();

/// Where this run's traces go. Never set in a child, nor in a run that keeps no profile.
static FILES: OnceLock<Files> = OnceLock::new();

/// One line of [`Files`] for each trace that may be kept, made before any crash.
struct Files {
    #[cfg(target_os = "linux")]
    folder: std::ffi::CString,
    #[cfg(target_os = "linux")]
    names: [std::ffi::CString; MOST_FILES],
    #[cfg(not(target_os = "linux"))]
    folder: PathBuf,
    #[cfg(not(target_os = "linux"))]
    names: [PathBuf; MOST_FILES],
    /// The first lines of every file.
    head: String,
    /// The thread that runs the window: its panic ends the program.
    main: ThreadId,
}

static PRIVATE_OPEN: AtomicBool = AtomicBool::new(false);

/// Until when, in milliseconds after [`START`], nothing is written.
static QUIET_UNTIL: AtomicU64 = AtomicU64::new(0);

static START: OnceLock<Instant> = OnceLock::new();

/// Said by the window whenever a window is opened or closed. While a private window is open,
/// and for a little longer, no trace is written: which process was its, and what the window's
/// own process held, is not told apart.
pub fn private_windows(open: usize) {
    let was_open = PRIVATE_OPEN.swap(open > 0, Ordering::SeqCst);
    if was_open && open == 0 {
        let until = START.get_or_init(Instant::now).elapsed() + AFTER_PRIVATE;
        QUIET_UNTIL.store(until.as_millis() as u64, Ordering::SeqCst);
    }
}

pub(crate) fn quiet() -> bool {
    PRIVATE_OPEN.load(Ordering::SeqCst) ||
        START.get().is_some_and(|start| {
            (start.elapsed().as_millis() as u64) < QUIET_UNTIL.load(Ordering::SeqCst)
        })
}

/// Keep traces in the profile `profile` from here on: those of this process, whose handler
/// [`install`] set, and those of the children that are started from now.
pub fn keep_in(profile: &Path) {
    let folder = profile.join(FOLDER);
    let names: [PathBuf; MOST_FILES] = std::array::from_fn(|at| folder.join(file_name(at + 1)));
    #[cfg(target_os = "linux")]
    let (folder, names) = {
        use std::os::unix::ffi::OsStrExt;
        let text = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
        let (Ok(folder), Ok(a), Ok(b), Ok(c), Ok(d), Ok(e)) = (
            text(&folder),
            text(&names[0]),
            text(&names[1]),
            text(&names[2]),
            text(&names[3]),
            text(&names[4]),
        ) else {
            return;
        };
        (folder, [a, b, c, d, e])
    };
    START.get_or_init(Instant::now);
    #[cfg(target_os = "linux")]
    remember_program();
    let head = format!(
        "version: {}\nsystem: {} {}\n",
        crate::version::version(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let files = Files {
        folder,
        names,
        head,
        main: std::thread::current().id(),
    };
    if FILES.set(files).is_err() {
        return;
    }
    // `install` has said this already, but not in a test that only keeps traces.
    preck_process::watch_child_traces(watch);
    watch_panics();
}

/// Removes the traces of the profile `profile`: "Clear browsing data".
pub fn remove(profile: &Path) {
    let folder = profile.join(FOLDER);
    for number in 1..=MOST_FILES {
        if let Err(error) = std::fs::remove_file(folder.join(file_name(number))) &&
            error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("preck-shell: a crash report could not be removed: {error}");
        }
    }
    // Only if it is empty.
    let _ = std::fs::remove_dir(folder);
}

/// A line of text in a buffer on the stack. What does not fit is left off.
struct Line {
    bytes: [u8; PLACE_CAPACITY + 32],
    used: usize,
}

impl Line {
    fn new() -> Line {
        Line {
            bytes: [0; PLACE_CAPACITY + 32],
            used: 0,
        }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.used]
    }
}

impl std::fmt::Write for Line {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let taken = text.len().min(self.bytes.len() - self.used);
        self.bytes[self.used..self.used + taken].copy_from_slice(&text.as_bytes()[..taken]);
        self.used += taken;
        Ok(())
    }
}

/// `arguments` and a newline, as one line.
fn line(arguments: std::fmt::Arguments<'_>) -> Line {
    let mut line = Line::new();
    let _ = line.write_fmt(arguments);
    let _ = line.write_str("\n");
    line
}

/// What crashed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Signal(u32),
    Exception(u32),
    Panic,
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Kind::Signal(number) => write!(f, "signal {number}"),
            Kind::Exception(code) => write!(f, "exception 0x{code:08x}"),
            Kind::Panic => f.write_str("panic"),
        }
    }
}

#[cfg(target_os = "linux")]
mod file {
    use std::os::fd::AsRawFd;

    use super::{Files, Line};

    pub(super) struct TraceFile(libc::c_int);

    /// The newest trace's file, empty: each older one takes the next name, and the oldest goes.
    pub(super) fn open(files: &Files) -> Option<TraceFile> {
        // SAFETY: every name ends in a zero. The calls take no lock and do not allocate.
        let descriptor = unsafe {
            libc::mkdir(files.folder.as_ptr(), 0o700);
            for at in (1..files.names.len()).rev() {
                libc::rename(files.names[at - 1].as_ptr(), files.names[at].as_ptr());
            }
            libc::open(
                files.names[0].as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        (descriptor >= 0).then_some(TraceFile(descriptor))
    }

    impl TraceFile {
        pub(super) fn write(&mut self, text: &[u8]) {
            write(self.0, text);
        }
    }

    impl Drop for TraceFile {
        fn drop(&mut self) {
            // SAFETY: the descriptor is this value's.
            unsafe { libc::close(self.0) };
        }
    }

    fn write(descriptor: libc::c_int, text: &[u8]) {
        // SAFETY: `text` is as long as is said. A failed or short write is left as it is.
        unsafe { libc::write(descriptor, text.as_ptr().cast(), text.len()) };
    }

    pub(super) fn say(line: &Line) {
        // The pipe first: the error output can be slow.
        if let Some(pipe) = super::TRACE_PIPE.get() {
            write(pipe.as_raw_fd(), line.as_bytes());
        }
        write(libc::STDERR_FILENO, line.as_bytes());
    }
}

#[cfg(not(target_os = "linux"))]
mod file {
    use std::io::Write;

    use super::{Files, Line};

    pub(super) struct TraceFile(std::fs::File);

    /// The newest trace's file, empty: each older one takes the next name, and the oldest goes.
    pub(super) fn open(files: &Files) -> Option<TraceFile> {
        let _ = std::fs::create_dir(&files.folder);
        for at in (1..files.names.len()).rev() {
            let _ = std::fs::rename(&files.names[at - 1], &files.names[at]);
        }
        std::fs::File::create(&files.names[0]).ok().map(TraceFile)
    }

    impl TraceFile {
        pub(super) fn write(&mut self, text: &[u8]) {
            let _ = self.0.write_all(text);
        }
    }

    /// Says a line to the first process, which takes no lock of the standard library.
    pub(super) fn say(line: &Line) {
        if let Some(mut pipe) = super::TRACE_PIPE.get() {
            let _ = pipe.write_all(line.as_bytes());
        }
    }

    /// Writes a line to the error output. Another thread can hold that for as long as it
    /// likes, so this comes after everything that the trace needs (issue #2946).
    pub(super) fn log(line: &Line) {
        let _ = std::io::stderr().write_all(line.as_bytes());
    }
}

/// A new file for a trace of `kind` in `process`, with all but its places written.
fn new_file(process: &str, kind: Kind) -> Option<file::TraceFile> {
    let files = FILES.get()?;
    if quiet() {
        return None;
    }
    let mut out = file::open(files)?;
    out.write(files.head.as_bytes());
    out.write(line(format_args!("process: {process}")).as_bytes());
    out.write(line(format_args!("kind: {kind}")).as_bytes());
    out.write(b"places:\n");
    Some(out)
}

/// The frames of this thread's stack, from the one at `fault` on, or all of them if none is.
fn frames(fault: usize, into: &mut [usize; MOST_FRAMES]) -> &[usize] {
    let mut count = 0;
    let mut found = false;
    // SAFETY: only one thread walks a stack for a trace at a time in a handler, which is the
    // last thing that the process does.
    unsafe {
        backtrace::trace_unsynchronized(|frame| {
            let address = frame.ip().addr();
            if !found && address == fault && fault != 0 {
                found = true;
                count = 0;
            }
            // A stack ends in a frame at 0, which says nothing.
            if count < into.len() && address != 0 {
                into[count] = address;
                count += 1;
            }
            // Go on past a full list while the fault has not come yet.
            count < into.len() || (!found && fault != 0)
        });
    }
    &into[..count]
}

/// Set by a test, to have the handler wait for ever once it has said its trace.
#[cfg(test)]
static HANG: AtomicBool = AtomicBool::new(false);

/// `file+0x1234` for the frame at `address`, or `?+0x0`.
fn frame_name(address: usize, buffer: &mut [u8; PLACE_CAPACITY]) -> &str {
    place(std::ptr::without_provenance_mut(address), buffer)
        .and_then(|place| std::str::from_utf8(place).ok())
        .unwrap_or("?+0x0")
}

/// Writes what is said of a crash in this process: its lines on the error output, in a child
/// also on the pipe for its trace, and in the window's process the file. Called from a handler.
fn trace(kind: Kind, fault: usize) {
    let child = IS_CHILD.load(Ordering::SeqCst);
    let first = line(format_args!("{MARK}{kind}"));
    // First, so that the first process counts the time from here.
    file::say(&first);
    let mut out = if child {
        None
    } else {
        new_file("window", kind)
    };
    let mut stack = [0; MOST_FRAMES];
    let stack = frames(fault, &mut stack);
    for (number, &address) in stack.iter().enumerate() {
        let mut buffer = [0; PLACE_CAPACITY];
        let place = frame_name(address, &mut buffer);
        file::say(&line(format_args!("{MARK}at {place}")));
        if let Some(out) = &mut out {
            out.write(line(format_args!("{number:4}: {place}")).as_bytes());
        }
    }
    let end = line(format_args!("{MARK}end"));
    file::say(&end);
    // On Linux `say` has written the error output too.
    #[cfg(not(target_os = "linux"))]
    {
        file::log(&first);
        for &address in stack {
            let mut buffer = [0; PLACE_CAPACITY];
            let place = frame_name(address, &mut buffer);
            file::log(&line(format_args!("{MARK}at {place}")));
        }
        file::log(&end);
    }
    #[cfg(test)]
    while HANG.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_secs(1));
    }
}

// A panic of the window's own thread ends the program without a signal.

/// The frames of the last panic of the window's thread.
static PANIC: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn watch_panics() {
    let former = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        former(info);
        if FILES
            .get()
            .is_some_and(|files| files.main == std::thread::current().id())
        {
            let mut stack = [0; MOST_FRAMES];
            let mut panic = PANIC.lock().unwrap_or_else(PoisonError::into_inner);
            *panic = frames(0, &mut stack).to_vec();
        }
    }));
}

/// Writes the trace of the panic that is ending the program: `main` calls this when one comes
/// out of the whole run. A panic that something caught before is not a crash.
pub fn ended_by_panic() {
    let stack = PANIC.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut out) = new_file("window", Kind::Panic) else {
        return;
    };
    for (number, &address) in stack.iter().enumerate() {
        let mut buffer = [0; PLACE_CAPACITY];
        if let Some(place) = place(std::ptr::without_provenance_mut(address), &mut buffer)
            .and_then(|place| std::str::from_utf8(place).ok())
        {
            out.write(line(format_args!("{number:4}: {place}")).as_bytes());
        }
    }
}

// What the first process reads from a child.

/// A child's trace as it comes.
#[derive(Default)]
struct Said {
    kind: Option<Kind>,
    places: Vec<String>,
    written: bool,
}

impl Said {
    /// Takes a line of the child's trace pipe, `None` at its end. Answers the trace once it is
    /// whole.
    fn take(&mut self, said: Option<&[u8]>) -> Option<(Kind, &[String])> {
        let text = match said {
            Some(said) => std::str::from_utf8(said).ok()?.strip_prefix(MARK)?,
            None => "end",
        };
        if self.written {
            return None;
        }
        if text == "end" {
            let kind = self.kind?;
            self.written = true;
            return Some((kind, &self.places));
        }
        match self.kind {
            None => self.kind = kind_of(text),
            Some(_) if self.places.len() < MOST_FRAMES => {
                if let Some(place) = text.strip_prefix("at ").and_then(checked_place) {
                    self.places.push(place);
                }
            },
            Some(_) => {},
        }
        None
    }
}

fn kind_of(text: &str) -> Option<Kind> {
    if let Some(number) = text.strip_prefix("signal ") {
        number.parse().ok().filter(|&n| n < 65).map(Kind::Signal)
    } else {
        let code = text.strip_prefix("exception 0x")?;
        u32::from_str_radix(code, 16).ok().map(Kind::Exception)
    }
}

/// `text` as a place, written anew: a number in a file that this process knows, or in `?`. So no
/// other text of a child reaches the file.
fn checked_place(text: &str) -> Option<String> {
    let (name, offset) = text.rsplit_once("+0x")?;
    let offset = u64::from_str_radix(offset, 16).ok()?;
    let name = if known_file(name) { name } else { "?" };
    Some(format!("{name}+0x{offset:x}"))
}

/// Whether `name` is the file name of the program, or of a library that this process has.
#[cfg(target_os = "linux")]
fn known_file(name: &str) -> bool {
    unsafe extern "C" fn visit(
        info: *mut libc::dl_phdr_info,
        _size: libc::size_t,
        name: *mut c_void,
    ) -> libc::c_int {
        // SAFETY: the loader's record of a loaded file, and the name that was handed to
        // `dl_iterate_phdr`.
        let (info, name) = unsafe { (&*info, *name.cast::<&str>()) };
        // SAFETY: the loader's name of the file, which ends in a zero.
        let path = unsafe { std::ffi::CStr::from_ptr(info.dlpi_name) }.to_bytes();
        let file = path.rsplit(|&byte| byte == b'/').next();
        libc::c_int::from(file == Some(name.as_bytes()))
    }

    if name.is_empty() {
        return false;
    }
    let program = PROGRAM
        .get()
        .is_some_and(|program| program == name.as_bytes());
    let mut name = name;
    // SAFETY: `visit` takes what `dl_iterate_phdr` gives, and `name` lives through the call.
    program || unsafe { libc::dl_iterate_phdr(Some(visit), (&raw mut name).cast()) } != 0
}

#[cfg(windows)]
fn known_file(name: &str) -> bool {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    if name.is_empty() || name.contains(['\\', '/', '\0']) {
        return false;
    }
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: a name that ends in a zero.
    !unsafe { GetModuleHandleW(wide.as_ptr()) }.is_null()
}

#[cfg(not(any(target_os = "linux", windows)))]
fn known_file(_name: &str) -> bool {
    false
}

/// What the first process does with the trace pipe of a child.
fn watch(kind: ChildKind) -> TraceWatch {
    let process = match kind {
        ChildKind::Content => "content",
        ChildKind::Worker => "worker",
        ChildKind::Media => "media",
        ChildKind::Compiler => "compiler",
        _ => "child",
    };
    let mut said = Said::default();
    // One at a time: two files are not given one name.
    static WRITING: Mutex<()> = Mutex::new(());
    Box::new(move |text| {
        if let Some((kind, places)) = said.take(text) {
            let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(mut out) = new_file(process, kind) {
                for (number, place) in places.iter().enumerate() {
                    out.write(line(format_args!("{number:4}: {place}")).as_bytes());
                }
            }
        }
        said.kind.is_some()
    })
}

// Where a frame is.

/// The file name of the program itself, which the loader's list leaves empty.
#[cfg(target_os = "linux")]
static PROGRAM: OnceLock<Vec<u8>> = OnceLock::new();

/// Keep that name, while it can still be asked for.
#[cfg(target_os = "linux")]
fn remember_program() {
    use std::os::unix::ffi::OsStrExt;

    if let Ok(path) = std::env::current_exe() &&
        let Some(name) = path.file_name()
    {
        let _ = PROGRAM.set(name.as_bytes().to_vec());
    }
}

/// `file+0x1234` for `address`: the name of the program or library that it is in, without its
/// folder, and the distance from where that was loaded, written into `buffer`. As servoshell's
/// `backtrace::place`: it opens no file and does not allocate.
#[cfg(target_os = "linux")]
fn place(address: *mut c_void, buffer: &mut [u8; PLACE_CAPACITY]) -> Option<&[u8]> {
    struct Search<'a> {
        address: usize,
        buffer: &'a mut [u8; PLACE_CAPACITY],
        used: usize,
    }

    unsafe extern "C" fn visit(
        info: *mut libc::dl_phdr_info,
        _size: libc::size_t,
        search: *mut c_void,
    ) -> libc::c_int {
        // SAFETY: the loader's record of a loaded file, and the `Search` that was handed to
        // `dl_iterate_phdr`, which nothing else uses meanwhile.
        let (info, search) = unsafe { (&*info, &mut *search.cast::<Search>()) };
        let base = info.dlpi_addr as usize;
        // SAFETY: the file's program headers, as many as the record says.
        let headers =
            unsafe { std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum)) };
        let holds_the_address = headers.iter().any(|header| {
            header.p_type == libc::PT_LOAD &&
                search
                    .address
                    .wrapping_sub(base.wrapping_add(header.p_vaddr as usize)) <
                    header.p_memsz as usize
        });
        if !holds_the_address {
            return 0;
        }
        // SAFETY: the loader's name of the file, which ends in a zero.
        let path = unsafe { std::ffi::CStr::from_ptr(info.dlpi_name) }.to_bytes();
        let file = match path.rsplit(|&byte| byte == b'/').next() {
            Some(file) if !file.is_empty() => file,
            // The program itself.
            _ => PROGRAM.get().map_or(&[][..], Vec::as_slice),
        };
        let offset = search.address.wrapping_sub(base);
        search.used = write_place(search.buffer, file, offset).unwrap_or(0);
        1
    }

    let mut search = Search {
        address: address.addr(),
        buffer,
        used: 0,
    };
    // SAFETY: `visit` takes what `dl_iterate_phdr` gives, does not unwind, and `search` lives
    // until the call returns. Nothing at `address` is read.
    unsafe { libc::dl_iterate_phdr(Some(visit), (&raw mut search).cast()) };
    let Search { buffer, used, .. } = search;
    (used != 0).then(|| &buffer[..used])
}

#[cfg(windows)]
fn place(address: *mut c_void, buffer: &mut [u8; PLACE_CAPACITY]) -> Option<&[u8]> {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };

    let mut module = std::ptr::null_mut();
    // SAFETY: with `FROM_ADDRESS` the second argument is an address, which is not read.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address.cast_const().cast::<u16>(),
            &mut module,
        )
    };
    if found == 0 {
        return None;
    }
    let mut path = [0u16; 1024];
    // SAFETY: `path` has room for as many units as are named.
    let length = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    let file = path[..length as usize]
        .rsplit(|&unit| unit == u16::from(b'\\'))
        .next()?;
    let mut name = Line::new();
    for character in std::char::decode_utf16(file.iter().copied()) {
        let character = character.unwrap_or(std::char::REPLACEMENT_CHARACTER);
        let _ = name.write_char(character);
    }
    // The handle of a module is the address that it is loaded at.
    let offset = address.addr().checked_sub(module.addr())?;
    let used = write_place(buffer, name.as_bytes(), offset)?;
    Some(&buffer[..used])
}

#[cfg(not(any(target_os = "linux", windows)))]
fn place(_address: *mut c_void, _buffer: &mut [u8; PLACE_CAPACITY]) -> Option<&[u8]> {
    None
}

/// Writes `file+0xoffset` into `buffer` and answers its length.
#[cfg(any(target_os = "linux", windows))]
fn write_place(buffer: &mut [u8; PLACE_CAPACITY], file: &[u8], offset: usize) -> Option<usize> {
    use std::io::Write;

    if file.is_empty() {
        return None;
    }
    let mut rest = &mut buffer[..];
    rest.write_all(file).ok()?;
    write!(rest, "+0x{offset:x}").ok()?;
    Some(PLACE_CAPACITY - rest.len())
}

// The handlers.

/// What [`install`] does first on every system that has handlers.
#[cfg(any(target_os = "linux", windows))]
fn set_up(process: Process) {
    IS_CHILD.store(process == Process::Child, Ordering::SeqCst);
    // Before the lockdown and before any crash.
    if process == Process::Child {
        // SAFETY: this is the start of the process, which has started no thread that could
        // read the environment.
        #[allow(unsafe_code)]
        if let Some(pipe) = unsafe { preck_process::take_trace_pipe() } {
            let _ = TRACE_PIPE.set(pipe);
        }
    }
    // Also in a run that keeps no profile, where nothing is written: on Linux the first
    // process is what ends a crashed child whose handler does not come to its end.
    if process == Process::Window {
        preck_process::watch_child_traces(watch);
    }
}

/// Have a crash of this process leave its trace. Called at the start of the process, before a
/// child locks itself down: the handlers change nothing of the lockdown, and under it use only
/// what it lets through. The process ends as it would have without this.
#[cfg(target_os = "linux")]
pub fn install(process: Process) {
    set_up(process);
    linux::install();
}

/// As above.
#[cfg(windows)]
pub fn install(process: Process) {
    set_up(process);
    windows::install();
}

/// As above. Nothing is kept on this system yet.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn install(_process: Process) {}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

    use libc::c_int;

    use super::{IS_CHILD, Kind, remember_program, trace};

    const SIGNALS: [c_int; 6] = [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGABRT,
        libc::SIGTRAP,
    ];

    /// What each of [`SIGNALS`] did before.
    static FORMER: OnceLock<[libc::sigaction; SIGNALS.len()]> = OnceLock::new();

    /// The stack that a trace is written on, mapped before any crash: a thread's signal stack
    /// is a few pages. Null if the system gave none.
    static STACK: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());

    const STACK_SIZE: usize = 512 * 1024;

    pub(super) fn install() {
        remember_program();
        STACK.store(map_stack(), Ordering::SeqCst);
        // SAFETY: `sigaction` with no new action only writes the present one.
        let former = SIGNALS.map(|signal| unsafe {
            let mut former: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut former);
            former
        });
        if FORMER.set(former).is_err() {
            return;
        }
        for signal in SIGNALS {
            // SAFETY: a whole action, whose handler has the signature that `SA_SIGINFO` asks
            // for and does only what may be done in a handler.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handler as *const () as usize;
                action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut action.sa_mask);
                libc::sigaction(signal, &action, std::ptr::null_mut());
            }
        }
    }

    /// [`STACK_SIZE`] bytes above a page that stops what would run past them.
    fn map_stack() -> *mut u8 {
        // SAFETY: a new anonymous mapping, of which only the first page is changed afterwards.
        unsafe {
            let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
            let mapping = libc::mmap(
                std::ptr::null_mut(),
                page + STACK_SIZE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            );
            if mapping == libc::MAP_FAILED || libc::mprotect(mapping, page, libc::PROT_NONE) != 0 {
                return std::ptr::null_mut();
            }
            mapping.cast::<u8>().add(page)
        }
    }

    /// The address of the instruction that the signal stopped.
    fn stopped_at(context: *mut c_void) -> usize {
        let context = context.cast::<libc::ucontext_t>();
        // SAFETY: the `ucontext_t` that the kernel gave the handler.
        #[cfg(target_arch = "x86_64")]
        return unsafe { (*context).uc_mcontext.gregs[libc::REG_RIP as usize] as usize };
        // SAFETY: as above.
        #[cfg(target_arch = "aarch64")]
        return unsafe { (*context).uc_mcontext.pc as usize };
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            let _ = context;
            0
        }
    }

    /// End the process by `SIGALRM` in a second, if writing the trace has not come to its end.
    /// Not for a child: its lockdown refuses this, and the first process ends it.
    fn limit_the_time() {
        // SAFETY: calls that may be made in a handler, with values made here.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_DFL;
            libc::sigaction(libc::SIGALRM, &action, std::ptr::null_mut());
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGALRM);
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
            libc::alarm(1);
        }
    }

    unsafe extern "C" fn handler(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
        static BEEN_HERE_BEFORE: AtomicBool = AtomicBool::new(false);
        static WRITTEN: AtomicBool = AtomicBool::new(false);
        if !BEEN_HERE_BEFORE.swap(true, Ordering::SeqCst) {
            if !IS_CHILD.load(Ordering::SeqCst) {
                limit_the_time();
            }
            let fault = stopped_at(context);
            let write = || trace(Kind::Signal(signal as u32), fault);
            let stack = STACK.load(Ordering::SeqCst);
            if stack.is_null() {
                write();
            } else {
                // SAFETY: `STACK_SIZE` bytes that are mapped for this alone, page aligned, and
                // `BEEN_HERE_BEFORE` lets one thread in, once. `write` does not unwind.
                unsafe { psm::on_stack(stack, STACK_SIZE, write) };
            }
            WRITTEN.store(true, Ordering::SeqCst);
        } else if !WRITTEN.load(Ordering::SeqCst) {
            // Another thread writes the trace: do not end the process under it.
            // SAFETY: may be called in a handler.
            unsafe { libc::sleep(1) };
        }

        // SAFETY: the kernel's record of this signal.
        let code = unsafe { (*info).si_code };
        let runs_again =
            code > 0 && [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE].contains(&signal);
        let former = FORMER
            .get()
            .zip(SIGNALS.iter().position(|&s| s == signal))
            .map(|(former, at)| &former[at]);
        // SAFETY: calls that may be made in a handler, with an action that was the signal's.
        unsafe {
            match former {
                // A fault happens again on return, and what was there before sees it: Rust
                // says of a stack that ran over, and SpiderMonkey has its own.
                Some(former) if runs_again => {
                    libc::sigaction(signal, former, std::ptr::null_mut());
                },
                _ => {
                    let mut action: libc::sigaction = std::mem::zeroed();
                    action.sa_sigaction = libc::SIG_DFL;
                    libc::sigaction(signal, &action, std::ptr::null_mut());
                    libc::raise(signal);
                },
            }
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::thread;
    use std::time::Duration;

    use windows_sys::Win32::System::Diagnostics::Debug::{
        EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER, SetUnhandledExceptionFilter,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

    use super::{Kind, trace};

    /// The longest that writing a trace may take before the process is ended all the same.
    const TIME_LIMIT: Duration = Duration::from_millis(1500);

    /// `EXCEPTION_CONTINUE_SEARCH`: go on as without this filter.
    const CONTINUE_SEARCH: i32 = 0;

    static FORMER: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();

    /// The code of the exception whose trace is being written, and zero otherwise.
    static CODE: AtomicU32 = AtomicU32::new(0);

    static WATCHDOG: OnceLock<thread::Thread> = OnceLock::new();

    unsafe extern "system" fn filter(exception: *const EXCEPTION_POINTERS) -> i32 {
        static BEEN_HERE_BEFORE: AtomicBool = AtomicBool::new(false);
        if !BEEN_HERE_BEFORE.swap(true, Ordering::SeqCst) {
            // SAFETY: the system gives the filter a valid record of the exception.
            let record = unsafe { &*(*exception).ExceptionRecord };
            let code = record.ExceptionCode as u32;
            CODE.store(code, Ordering::SeqCst);
            if let Some(watchdog) = WATCHDOG.get() {
                watchdog.unpark();
            }
            // A second thread that crashes meanwhile is not held here, unlike on Linux: it
            // can end the process under this one, and the trace is then cut short.
            trace(Kind::Exception(code), record.ExceptionAddress.addr());
            CODE.store(0, Ordering::SeqCst);
        }
        match FORMER.get() {
            // SAFETY: the filter that the system would have called, with what it gave us.
            Some(Some(former)) => unsafe { former(exception) },
            _ => CONTINUE_SEARCH,
        }
    }

    pub(super) fn install() {
        // Started now: a thread that starts waits for the loader's lock, which a crashed
        // process may never get.
        let Ok(watchdog) = thread::Builder::new()
            .name("CrashTimeLimit".to_owned())
            .spawn(|| {
                while CODE.load(Ordering::SeqCst) == 0 {
                    thread::park();
                }
                thread::sleep(TIME_LIMIT);
                let code = CODE.load(Ordering::SeqCst);
                if code != 0 {
                    // SAFETY: ends this process, without calling into a library that it loaded.
                    unsafe { TerminateProcess(GetCurrentProcess(), code) };
                }
            })
        else {
            return;
        };
        if WATCHDOG.set(watchdog.thread().clone()).is_err() {
            return;
        }
        // SAFETY: `filter` has the type that the system calls, and lives as long as the program.
        let former = unsafe { SetUnhandledExceptionFilter(Some(filter)) };
        let _ = FORMER.set(former);
    }
}

#[cfg(all(test, any(target_os = "linux", windows)))]
mod tests;
