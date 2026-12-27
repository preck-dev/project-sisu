// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every handle that another process holds, for the tests that compare those of a content
//! process with a written list (issues #944 and #945).
//!
//! The four questions of `ntdll.dll` that are asked here are not in Windows' documented
//! interface, so they are looked up by name. They are for this test only.

use std::ffi::{CStr, c_void};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::sync::mpsc;
use std::time::Duration;
use std::{io, mem, ptr, slice, thread};

use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessIdOfThread};

/// `ProcessHandleInformation`, `ObjectBasicInformation`, `ObjectNameInformation`,
/// `ObjectTypeInformation` and `ObjectTypesInformation`.
const THE_HANDLES_OF_A_PROCESS: u32 = 51;
const THE_BASICS_OF_A_HANDLE: u32 = 0;
const THE_NAME_OF_AN_OBJECT: u32 = 1;
const THE_TYPE_OF_AN_OBJECT: u32 = 2;
const EVERY_TYPE_OF_OBJECT: u32 = 3;

/// `FilePipeLocalInformation`, whose answer of ten words holds the state of the pipe and which
/// end of it was asked: `FILE_PIPE_CLOSING_STATE` is that of an end whose other end is closed,
/// and `FILE_PIPE_CLIENT_END` that of the end that was opened.
const WHAT_A_PIPE_IS: u32 = 24;
const CLOSING: u32 = 4;
const CLIENT_END: u32 = 0;
const SERVER_END: u32 = 1;

/// The bits of a section's `AllocationAttributes` that say that a file (`SEC_FILE`) or a
/// program (`SEC_IMAGE`) is behind it.
const BACKED_BY_A_FILE: u32 = 0x0080_0000 | 0x0100_0000;

/// The name that a [`Held`] has here if Windows gives none because it is the opened end of a
/// pipe whose other end is closed. Nothing new can come through it, and it cannot be
/// connected again.
const A_DEAD_PIPE: &str = "(a pipe whose other end is closed)";

/// The answer "the buffer is too short" (`STATUS_INFO_LENGTH_MISMATCH`).
const TOO_SHORT: i32 = 0xC000_0004_u32 as i32;

type QueryProcess = unsafe extern "system" fn(RawHandle, u32, *mut c_void, u32, *mut u32) -> i32;
type QueryObject = unsafe extern "system" fn(RawHandle, u32, *mut c_void, u32, *mut u32) -> i32;
type QueryFile =
    unsafe extern "system" fn(RawHandle, *mut [usize; 2], *mut c_void, u32, u32) -> i32;
type QuerySection =
    unsafe extern "system" fn(RawHandle, u32, *mut c_void, usize, *mut usize) -> i32;

/// Which end of a named pipe a handle is of. `ipc-channel` receives at the end that made the
/// pipe and sends at the end that opened it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeEnd {
    /// The end that was opened: the sending end of a channel.
    Client,
    /// The end that made the pipe: the receiving end of a channel.
    Server,
}

/// One handle of the other process.
pub struct Held {
    /// The type of the object, as Windows names it.
    pub kind: String,
    /// The name of the object: empty if it has none, and a word in brackets if it cannot be
    /// asked. For a thread, whether it is one of the process's own.
    pub name: String,
    pub access: u32,
    /// The handles of the first process which are of the same object, by numbers that they or
    /// their copies have in the process that asks.
    /// Empty also for a handle that cannot be copied, of which this cannot be asked.
    pub shared_with: Vec<usize>,
    /// For a file that is an end of a pipe, which end; `None` for anything else, and where the
    /// question is not answered.
    #[allow(dead_code)]
    pub pipe_end: Option<PipeEnd>,
    /// For a section, whether it is memory only, with no file and no program behind it; `None`
    /// for anything else, and where the question is not answered.
    #[allow(dead_code)]
    pub memory_only: Option<bool>,
}

/// An entry of the answer to [`THE_HANDLES_OF_A_PROCESS`].
#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    value: usize,
    handle_count: usize,
    pointer_count: usize,
    access: u32,
    type_index: u32,
    attributes: u32,
    reserved: u32,
}

/// The text that Windows writes as a length, a capacity and a pointer (`UNICODE_STRING`).
#[repr(C)]
struct Text {
    length: u16,
    capacity: u16,
    buffer: *const u16,
}

impl Text {
    fn read(&self) -> String {
        if self.buffer.is_null() {
            return String::new();
        }
        // SAFETY: Windows wrote a text of `length` bytes at `buffer`, inside the answer that
        // holds this structure.
        #[allow(unsafe_code)]
        let units = unsafe { slice::from_raw_parts(self.buffer, usize::from(self.length) / 2) };
        String::from_utf16_lossy(units)
    }
}

type CompareObjects = unsafe extern "system" fn(RawHandle, RawHandle) -> i32;

/// A function of a library that is loaded in every process. The library's name ends in a zero.
fn of_a_library(library: &str, name: &CStr) -> unsafe extern "system" fn() -> isize {
    assert!(library.ends_with('\0'));
    let library: Vec<u16> = library.encode_utf16().collect();
    // SAFETY: the names end in a zero, and the library is loaded in every process.
    #[allow(unsafe_code)]
    unsafe {
        GetProcAddress(GetModuleHandleW(library.as_ptr()), name.as_ptr().cast())
            .expect("a function of a library of Windows")
    }
}

/// The handles of `process`, as Windows lists them.
fn entries(process: RawHandle, query_process: QueryProcess) -> io::Result<Vec<Entry>> {
    let answer = ask(|buffer, size, needed| {
        // SAFETY: `process` is a process handle and `buffer` is writable for `size` bytes.
        #[allow(unsafe_code)]
        unsafe {
            query_process(process, THE_HANDLES_OF_A_PROCESS, buffer, size, needed)
        }
    })?;
    // SAFETY: the answer is a count, a word that is not used, and that many entries.
    #[allow(unsafe_code)]
    let entries = unsafe {
        let base = answer.as_ptr().cast::<usize>();
        slice::from_raw_parts(base.add(2).cast::<Entry>(), *base)
    };
    Ok(entries.to_vec())
}

/// Ask until the buffer is long enough. Words of 64 bits, so that it is aligned for the
/// structures that come.
fn ask(question: impl Fn(*mut c_void, u32, *mut u32) -> i32) -> io::Result<Vec<u64>> {
    let mut size = 4096usize;
    loop {
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let mut needed = 0;
        let status = question(buffer.as_mut_ptr().cast(), size as u32, &mut needed);
        if status >= 0 {
            return Ok(buffer);
        }
        if status != TOO_SHORT || size > 1 << 24 {
            return Err(io::Error::other(format!("status {status:#x}")));
        }
        size = (needed as usize).max(size) * 2;
    }
}

/// The types of objects that this Windows has, each with its number.
fn types(query: QueryObject) -> io::Result<Vec<(u32, String)>> {
    let answer = ask(|buffer, size, needed| {
        // SAFETY: `buffer` is writable for `size` bytes.
        #[allow(unsafe_code)]
        unsafe {
            query(ptr::null_mut(), EVERY_TYPE_OF_OBJECT, buffer, size, needed)
        }
    })?;
    let base = answer.as_ptr().cast::<u8>();
    // SAFETY: the answer is a count and, from the next multiple of eight, that many entries of
    // 0x68 bytes, each followed by its name and padded to a multiple of eight. The number of an
    // entry's type is its byte at 0x5A.
    #[allow(unsafe_code)]
    unsafe {
        let count = *base.cast::<u32>();
        let mut at = 8;
        let mut found = Vec::new();
        for _ in 0..count {
            let entry = base.add(at);
            let name = &*entry.cast::<Text>();
            found.push((u32::from(*entry.add(0x5A)), name.read()));
            at += (0x68 + usize::from(name.capacity)).next_multiple_of(8);
        }
        Ok(found)
    }
}

/// The type of the object of `handle`, a handle of this process, and the access that the
/// handle has.
fn type_and_access_of(handle: RawHandle, query: QueryObject) -> io::Result<(String, u32)> {
    // `PUBLIC_OBJECT_BASIC_INFORMATION`: 14 words of 32 bits, of which the second is the
    // access. Windows answers only a buffer of just that size.
    let mut basics = [0u32; 14];
    // SAFETY: `basics` is writable and of the size that is given.
    #[allow(unsafe_code)]
    let status = unsafe {
        query(
            handle,
            THE_BASICS_OF_A_HANDLE,
            basics.as_mut_ptr().cast(),
            mem::size_of_val(&basics) as u32,
            ptr::null_mut(),
        )
    };
    if status < 0 {
        return Err(io::Error::other(format!("status {status:#x}")));
    }
    let answer = ask(|buffer, size, needed| {
        // SAFETY: `buffer` is writable for `size` bytes.
        #[allow(unsafe_code)]
        unsafe {
            query(handle, THE_TYPE_OF_AN_OBJECT, buffer, size, needed)
        }
    })?;
    // SAFETY: the answer begins with a `UNICODE_STRING`, the name of the type.
    #[allow(unsafe_code)]
    let kind = unsafe { (*answer.as_ptr().cast::<Text>()).read() };
    Ok((kind, basics[1]))
}

/// The name of the object of `handle`, a handle of this process, and, where it `is_a_file`,
/// which end of a pipe it is. A question about a file can wait for ever for a read of the file
/// that somebody else is waiting on, so they are asked on a thread of its own, which is left
/// behind if it does not answer.
fn name_of(
    handle: OwnedHandle,
    is_a_file: bool,
    query: QueryObject,
    query_file: QueryFile,
) -> (String, Option<PipeEnd>) {
    let (sender, answer) = mpsc::channel();
    thread::spawn(move || {
        let pipe = is_a_file
            .then(|| pipe_of(handle.as_raw_handle(), query_file))
            .flatten();
        let answered = ask(|buffer, size, needed| {
            // SAFETY: `buffer` is writable for `size` bytes.
            #[allow(unsafe_code)]
            unsafe {
                query(
                    handle.as_raw_handle(),
                    THE_NAME_OF_AN_OBJECT,
                    buffer,
                    size,
                    needed,
                )
            }
        });
        let name = match answered {
            // SAFETY: the answer begins with a `UNICODE_STRING`.
            #[allow(unsafe_code)]
            Ok(buffer) => unsafe { (*buffer.as_ptr().cast::<Text>()).read() },
            Err(_) if pipe == Some((CLOSING, CLIENT_END)) => A_DEAD_PIPE.to_owned(),
            Err(_) => "(cannot be asked)".to_owned(),
        };
        let end = pipe.and_then(|(_, end)| match end {
            CLIENT_END => Some(PipeEnd::Client),
            SERVER_END => Some(PipeEnd::Server),
            _ => None,
        });
        let _ = sender.send((name, end));
    });
    answer
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_else(|_| ("(no answer)".to_owned(), None))
}

/// The state of the pipe of `handle` and which end of it `handle` is. The question fails for a
/// handle of anything that is no pipe.
fn pipe_of(handle: RawHandle, query_file: QueryFile) -> Option<(u32, u32)> {
    let mut status_block = [0usize; 2];
    let mut pipe = [0u32; 10];
    // SAFETY: the two buffers are writable and of the sizes that this question asks for.
    #[allow(unsafe_code)]
    let status = unsafe {
        query_file(
            handle,
            &mut status_block,
            pipe.as_mut_ptr().cast(),
            mem::size_of_val(&pipe) as u32,
            WHAT_A_PIPE_IS,
        )
    };
    (status >= 0).then_some((pipe[8], pipe[9]))
}

/// Whether the section of `handle` is memory only. The question needs the right to ask about
/// the section (`SECTION_QUERY`).
fn is_memory_only(handle: RawHandle, query_section: QuerySection) -> Option<bool> {
    // `SECTION_BASIC_INFORMATION`: an address, the attributes and the size, each in a word of
    // 64 bits.
    let mut answer = [0u64; 3];
    let mut length = 0;
    // SAFETY: `answer` is writable and of the size that this question asks for.
    #[allow(unsafe_code)]
    let status = unsafe {
        query_section(
            handle,
            0,
            answer.as_mut_ptr().cast(),
            mem::size_of_val(&answer),
            &mut length,
        )
    };
    (status >= 0).then(|| answer[1] as u32 & BACKED_BY_A_FILE == 0)
}

/// A handle of this process to the object of the handle `value` of `process`, if it can be
/// copied.
fn copy_of(process: RawHandle, value: usize) -> Option<OwnedHandle> {
    let mut copy = ptr::null_mut();
    // SAFETY: a plain call; `copy` is where the new handle is written.
    #[allow(unsafe_code)]
    let copied = unsafe {
        DuplicateHandle(
            process,
            value as RawHandle,
            GetCurrentProcess(),
            &mut copy,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    (copied != 0).then(|| {
        // SAFETY: the call succeeded, so it made this handle for this process.
        #[allow(unsafe_code)]
        let copy = unsafe { OwnedHandle::from_raw_handle(copy) };
        copy
    })
}

/// What became of an entry of the list of handles when it was to be copied.
enum Listed<T> {
    Copied(T),
    /// It is still listed, and cannot be copied.
    NotToBeCopied,
    /// It was closed after the list was made.
    Closed,
}

/// Copy the handle of `entry` with `copy`. The process runs while it is looked at, and can close
/// a handle between the listing and the copy. So where the copy fails, the handles are listed
/// again with `list_again`: a handle whose number is gone, or is now of another type or access,
/// was closed. One that is still listed as it was is tried once more.
fn copy_if_still_listed<T>(
    entry: Entry,
    mut copy: impl FnMut() -> Option<T>,
    list_again: impl FnOnce() -> io::Result<Vec<Entry>>,
) -> io::Result<Listed<T>> {
    if let Some(copied) = copy() {
        return Ok(Listed::Copied(copied));
    }
    let still_listed = list_again()?.iter().any(|now| {
        now.value == entry.value && now.type_index == entry.type_index && now.access == entry.access
    });
    if !still_listed {
        return Ok(Listed::Closed);
    }
    Ok(copy().map_or(Listed::NotToBeCopied, Listed::Copied))
}

/// Every handle that `process`, whose number is `pid`, holds, where the process that asks is the
/// one that started it. The handle `process` needs the rights to ask about it and to duplicate
/// its handles.
#[allow(dead_code)]
pub fn held_by(process: RawHandle, pid: u32) -> io::Result<Vec<Held>> {
    held(process, pid, None)
}

/// As [`held_by`], where another process, `first`, started `process`: [`Held::shared_with`] is
/// then about the handles of `first`. `first` needs the same rights as `process`.
#[allow(dead_code)]
pub fn held_by_compared_with(
    process: RawHandle,
    pid: u32,
    first: RawHandle,
) -> io::Result<Vec<Held>> {
    held(process, pid, Some(first))
}

fn held(process: RawHandle, pid: u32, first: Option<RawHandle>) -> io::Result<Vec<Held>> {
    // SAFETY: the four functions have these signatures.
    #[allow(unsafe_code)]
    let (query_process, query_object, query_file, query_section) = unsafe {
        (
            mem::transmute::<unsafe extern "system" fn() -> isize, QueryProcess>(of_a_library(
                "ntdll.dll\0",
                c"NtQueryInformationProcess",
            )),
            mem::transmute::<unsafe extern "system" fn() -> isize, QueryObject>(of_a_library(
                "ntdll.dll\0",
                c"NtQueryObject",
            )),
            mem::transmute::<unsafe extern "system" fn() -> isize, QueryFile>(of_a_library(
                "ntdll.dll\0",
                c"NtQueryInformationFile",
            )),
            mem::transmute::<unsafe extern "system" fn() -> isize, QuerySection>(of_a_library(
                "ntdll.dll\0",
                c"NtQuerySection",
            )),
        )
    };
    let types = types(query_object)?;
    // SAFETY: the function has this signature.
    #[allow(unsafe_code)]
    let same_object = unsafe {
        mem::transmute::<unsafe extern "system" fn() -> isize, CompareObjects>(of_a_library(
            "kernelbase.dll\0",
            c"CompareObjectHandles",
        ))
    };
    // What the first process holds, as handles of this process, listed or copied before any
    // handle of the other one is copied here. The copies live until this function ends.
    let mut copies = Vec::new();
    let own: Vec<usize> = match first {
        None => {
            // SAFETY: a plain call.
            #[allow(unsafe_code)]
            let this_process = unsafe { GetCurrentProcess() };
            entries(this_process, query_process)?
                .iter()
                .map(|entry| entry.value)
                .collect()
        },
        Some(first) => {
            for entry in entries(first, query_process)? {
                copies.extend(copy_of(first, entry.value));
            }
            copies
                .iter()
                .map(|copy: &OwnedHandle| copy.as_raw_handle() as usize)
                .collect()
        },
    };

    let questions = Questions {
        object: query_object,
        file: query_file,
        section: query_section,
        same_object,
    };
    let mut held = Vec::new();
    for entry in entries(process, query_process)? {
        let copy = match copy_if_still_listed(
            entry,
            || copy_of(process, entry.value),
            || entries(process, query_process),
        )? {
            Listed::Copied(copy) => Some(copy),
            Listed::NotToBeCopied => None,
            Listed::Closed => continue,
        };
        held.push(held_of(entry, copy, pid, &own, &types, &questions)?);
    }
    Ok(held)
}

/// What [`held_of`] asks Windows with.
struct Questions {
    object: QueryObject,
    file: QueryFile,
    section: QuerySection,
    same_object: CompareObjects,
}

/// What there is to say of one handle. Where there is a `copy`, all of it is read from the
/// copy, and nothing from the `entry` of the list: the process can have closed the handle after
/// the list was made and have the same number for another object now, so that the entry and
/// the copy are of two objects (issue #1718). Without a copy there is only what the entry says.
fn held_of(
    entry: Entry,
    copy: Option<OwnedHandle>,
    pid: u32,
    own: &[usize],
    types: &[(u32, String)],
    questions: &Questions,
) -> io::Result<Held> {
    let Some(copy) = copy else {
        let kind = types
            .iter()
            .find(|(index, _)| *index == entry.type_index)
            .map_or_else(
                || format!("(type {})", entry.type_index),
                |(_, name)| name.clone(),
            );
        return Ok(Held {
            kind,
            name: "(cannot be copied)".to_owned(),
            access: entry.access,
            shared_with: Vec::new(),
            pipe_end: None,
            memory_only: None,
        });
    };
    let (kind, access) = type_and_access_of(copy.as_raw_handle(), questions.object)?;
    let mut shared_with = Vec::new();
    let mut pipe_end = None;
    let mut memory_only = None;
    // A number of the list that the copy has now was closed since the list was made.
    for &mine in own {
        // SAFETY: the call compares two handles; a number that is no handle any more gives
        // "not the same".
        #[allow(unsafe_code)]
        let same = mine != copy.as_raw_handle() as usize &&
            unsafe { (questions.same_object)(mine as RawHandle, copy.as_raw_handle()) } != 0;
        if same {
            shared_with.push(mine);
        }
    }
    if kind == "Section" {
        memory_only = is_memory_only(copy.as_raw_handle(), questions.section);
    }
    let name = if kind == "Thread" {
        // SAFETY: the handle is that of a thread.
        #[allow(unsafe_code)]
        let of = unsafe { GetProcessIdOfThread(copy.as_raw_handle()) };
        if of == pid {
            "of its own".to_owned()
        } else {
            "of another process".to_owned()
        }
    } else {
        let (name, end) = name_of(copy, kind == "File", questions.object, questions.file);
        pipe_end = end;
        name
    };
    Ok(Held {
        kind,
        name,
        access,
        shared_with,
        pipe_end,
        memory_only,
    })
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::mem;
    use std::os::windows::io::OwnedHandle;

    use super::{
        CompareObjects, Entry, Listed, QueryFile, QueryObject, QuerySection, Questions,
        copy_if_still_listed, held_of, of_a_library, types,
    };

    fn entry(value: usize, type_index: u32, access: u32) -> Entry {
        Entry {
            value,
            handle_count: 1,
            pointer_count: 1,
            access,
            type_index,
            attributes: 0,
            reserved: 0,
        }
    }

    /// What is made of a handle whose copies succeed or fail as `copies` says, one after the
    /// other, where the second list of handles is `now`.
    fn outcome(copies: &[bool], now: &[Entry]) -> Listed<()> {
        let mut copies = copies.iter();
        copy_if_still_listed(
            entry(8, 37, 0x12019f),
            || {
                copies
                    .next()
                    .expect("no further copy is tried")
                    .then_some(())
            },
            || Ok(now.to_vec()),
        )
        .expect("the handles are listed")
    }

    #[test]
    fn a_handle_that_was_closed_after_the_listing_is_left_out() {
        // Its number is gone, or is that of a handle of another type or with another access.
        for now in [
            vec![],
            vec![entry(12, 37, 0x12019f)],
            vec![entry(8, 16, 0x12019f)],
            vec![entry(8, 37, 0x100020)],
        ] {
            assert!(matches!(outcome(&[false], &now), Listed::Closed));
        }
    }

    #[test]
    fn a_handle_that_is_still_listed_is_tried_once_more_and_counts() {
        let now = [entry(8, 37, 0x12019f)];
        assert!(matches!(
            outcome(&[false, false], &now),
            Listed::NotToBeCopied
        ));
        assert!(matches!(outcome(&[false, true], &now), Listed::Copied(())));
        assert!(matches!(outcome(&[true], &[]), Listed::Copied(())));
    }

    #[test]
    fn a_copy_of_another_object_than_the_entry_is_described_by_itself() {
        // SAFETY: the four functions have these signatures.
        #[allow(unsafe_code)]
        let questions = unsafe {
            Questions {
                object: mem::transmute::<unsafe extern "system" fn() -> isize, QueryObject>(
                    of_a_library("ntdll.dll\0", c"NtQueryObject"),
                ),
                file: mem::transmute::<unsafe extern "system" fn() -> isize, QueryFile>(
                    of_a_library("ntdll.dll\0", c"NtQueryInformationFile"),
                ),
                section: mem::transmute::<unsafe extern "system" fn() -> isize, QuerySection>(
                    of_a_library("ntdll.dll\0", c"NtQuerySection"),
                ),
                same_object: mem::transmute::<unsafe extern "system" fn() -> isize, CompareObjects>(
                    of_a_library("kernelbase.dll\0", c"CompareObjectHandles"),
                ),
            }
        };
        let types = types(questions.object).expect("the types of objects");
        let (packet, _) = types
            .iter()
            .find(|(_, name)| name == "WaitCompletionPacket")
            .expect("a type of Windows");
        // The list said that the number was a packet's; by the time of the copy it was that
        // of a file, this program, opened to be read.
        let listed = entry(8, *packet, 0xf0001);
        let program = std::env::current_exe().expect("this program");
        let file = OwnedHandle::from(File::open(&program).expect("this program opens"));

        let held = held_of(listed, Some(file), 0, &[], &types, &questions).expect("a handle");
        let file_name = program.file_name().expect("a name").to_string_lossy();
        assert_eq!(held.kind, "File");
        assert_eq!(held.access, 0x12_0089);
        assert!(held.name.ends_with(&*file_name), "{}", held.name);

        // With no copy there is only the entry.
        let held = held_of(listed, None, 0, &[], &types, &questions).expect("a handle");
        assert_eq!(held.kind, "WaitCompletionPacket");
        assert_eq!(held.access, 0xf0001);
        assert_eq!(held.name, "(cannot be copied)");
    }
}
