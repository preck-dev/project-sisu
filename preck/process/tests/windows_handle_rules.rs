// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules of the written list of a content process's handles (issue #1566), each on handles
//! that are made up here, and the two questions that they rest on, on real pipes and sections.

#![cfg(windows)]

#[path = "../test-support/windows_handle_list.rs"]
mod windows_handle_list;
#[path = "../test-support/windows_handles.rs"]
mod windows_handles;

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr;

use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Memory::{CreateFileMappingW, PAGE_READONLY, PAGE_READWRITE};
use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::windows_handle_list::{
    THE_PIPE_FOR_THE_CRASH_TRACE, looked_at_again_if_wrongly_shared, not_on_the_list,
    not_on_the_list_of_each, wrongly_shared,
};
use crate::windows_handles::{Held, PipeEnd, held_by};

const CHANNEL: &str = r"\Device\NamedPipe\rust-ipc-1234";

const SHARED: &[(&str, &str)] = &[("File", r"\Device\NamedPipe\rust-ipc-*"), ("Section", "")];

fn handle(kind: &str, name: &str, access: u32) -> Held {
    Held {
        kind: kind.to_owned(),
        name: name.to_owned(),
        access,
        shared_with: Vec::new(),
        pipe_end: None,
        memory_only: None,
    }
}

fn shared(mut handle: Held) -> Held {
    handle.shared_with.push(4);
    handle
}

fn end_of_a_channel(end: Option<PipeEnd>) -> Held {
    let mut handle = shared(handle("File", CHANNEL, 0x12019f));
    handle.pipe_end = end;
    handle
}

fn section(memory_only: Option<bool>) -> Held {
    let mut handle = shared(handle("Section", "", 0xf001f));
    handle.memory_only = memory_only;
    handle
}

fn refused(held: Held) -> usize {
    wrongly_shared("test", &[held], "another", SHARED).len()
}

#[test]
fn a_channel_is_shared_by_its_sending_end_only() {
    assert_eq!(refused(end_of_a_channel(Some(PipeEnd::Client))), 0);
    assert_eq!(refused(end_of_a_channel(Some(PipeEnd::Server))), 1);
    assert_eq!(refused(end_of_a_channel(None)), 1);
    // The same through the comparison with the list.
    let held = [end_of_a_channel(Some(PipeEnd::Server))];
    assert_eq!(not_on_the_list("test", &held, &[], SHARED).len(), 1);
}

#[test]
fn what_looks_wrongly_shared_is_listed_once_more() {
    // How often a list is asked for, and what counts, when the listings give these in turn.
    let looked = |mut listings: Vec<Vec<Held>>| {
        let mut asked = 0;
        let held = looked_at_again_if_wrongly_shared("another", SHARED, || {
            asked += 1;
            Ok::<_, ()>(listings.remove(0))
        })
        .expect("a listing");
        (
            asked,
            not_on_the_list_of_each("test", &held, &[], SHARED).len(),
        )
    };
    let receiving = || vec![end_of_a_channel(Some(PipeEnd::Server))];
    let sending = || vec![end_of_a_channel(Some(PipeEnd::Client))];
    assert_eq!(looked(vec![sending()]), (1, 0));
    // An end that was on its way, and one that stays.
    assert_eq!(looked(vec![receiving(), sending()]), (2, 0));
    assert_eq!(looked(vec![receiving(), receiving()]), (2, 1));
    // Anything else that was wrong in the first listing counts, also when it is gone.
    let with_a_thing = vec![
        end_of_a_channel(Some(PipeEnd::Server)),
        handle("Thing", "", 0),
    ];
    assert_eq!(looked(vec![with_a_thing, sending()]), (2, 1));
}

#[test]
fn a_section_of_its_own_is_memory_only_too() {
    let problems = |memory_only| {
        let mut own = handle("Section", "", 0xf_0007);
        own.memory_only = memory_only;
        not_on_the_list("test", &[own], &[("Section", "", 0xf_0007)], &[]).len()
    };
    assert_eq!(problems(Some(true)), 0);
    assert_eq!(problems(Some(false)), 1);
    assert_eq!(problems(None), 1);
}

#[test]
fn the_objects_of_wil_staging_have_no_right_over_who_may_use_them() {
    const NAME: &str = r"\Sessions\1\BaseNamedObjects\SM0:1:2:WilStaging_3";
    for (kind, name, most) in [
        ("Mutant", NAME.to_owned(), 0x10_0001),
        ("Semaphore", format!("{NAME}_p0"), 0x10_0003),
    ] {
        let problems =
            |access| not_on_the_list("test", &[handle(kind, &name, access)], &[], &[]).len();
        assert_eq!(problems(most), 0, "{kind}");
        // Every right of the type, and each right over the object by itself.
        for access in [most | 0xf_0000, 0x1_0000, 0x2_0000, 0x4_0000, 0x8_0000] {
            assert_eq!(problems(access), 1, "{kind} {access:#x}");
        }
    }
}

#[test]
fn shared_memory_that_is_shared_is_memory_only() {
    assert_eq!(refused(section(Some(true))), 0);
    assert_eq!(refused(section(Some(false))), 1);
    assert_eq!(refused(section(None)), 1);
}

#[test]
fn a_handle_has_no_right_that_its_entry_does_not_give() {
    let more = &[("Thing", "", 0x3)];
    let problems =
        |access| not_on_the_list("test", &[handle("Thing", "", access)], more, &[]).len();
    assert_eq!(problems(0x1), 0);
    assert_eq!(problems(0x3), 0);
    assert_eq!(problems(0x7), 1);
    assert_eq!(problems(0x4), 1);
}

#[test]
fn a_third_file_without_a_name_is_the_pipe_for_the_trace_only_where_that_is_listed() {
    let held = || -> Vec<Held> {
        (0..3)
            .map(|_| handle("File", "(cannot be asked)", 0x12_0196))
            .collect()
    };
    assert_eq!(not_on_the_list("", &held(), &[], &[]).len(), 1);
    let with_the_trace = [THE_PIPE_FOR_THE_CRASH_TRACE];
    assert_eq!(not_on_the_list("", &held(), &with_the_trace, &[]).len(), 0);
    let mut four = held();
    four.push(handle("File", "(cannot be asked)", 0x12_0196));
    assert_eq!(not_on_the_list("", &four, &with_the_trace, &[]).len(), 1);
}

#[test]
fn a_handle_that_no_entry_covers_is_refused_whatever_its_access() {
    let held = [handle("Thing", "", 0)];
    assert_eq!(not_on_the_list("test", &held, &[], &[]).len(), 1);
    let more = &[("Thing", "", u32::MAX)];
    assert_eq!(not_on_the_list("test", &held, more, &[]).len(), 0);
}

fn owned(handle: RawHandle) -> OwnedHandle {
    assert!(
        !handle.is_null() && handle != INVALID_HANDLE_VALUE,
        "{}",
        std::io::Error::last_os_error()
    );
    // SAFETY: the handle was made for this caller.
    #[allow(unsafe_code)]
    unsafe {
        OwnedHandle::from_raw_handle(handle)
    }
}

fn section_of(file: RawHandle, protection: u32) -> OwnedHandle {
    // SAFETY: a plain call; the pointers may be null.
    #[allow(unsafe_code)]
    owned(unsafe { CreateFileMappingW(file, ptr::null(), protection, 0, 4096, ptr::null()) })
}

#[test]
fn the_two_ends_of_a_pipe_and_the_two_kinds_of_section_are_told_apart() {
    let name: Vec<u16> = format!(r"\\.\pipe\preck-handle-rules-{}", std::process::id())
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: the name ends in a zero; the pointers may be null.
    #[allow(unsafe_code)]
    let server = owned(unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE,
            1,
            4096,
            4096,
            0,
            ptr::null(),
        )
    });
    // SAFETY: as above.
    #[allow(unsafe_code)]
    let client = owned(unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    });
    let file = tempfile::tempfile().expect("a file");
    file.set_len(4096).expect("the file can be made longer");
    let memory = section_of(INVALID_HANDLE_VALUE, PAGE_READWRITE);
    let of_a_file = section_of(file.as_raw_handle(), PAGE_READONLY);

    // SAFETY: a plain call.
    #[allow(unsafe_code)]
    let this_process = unsafe { GetCurrentProcess() };
    let held = held_by(this_process, std::process::id()).expect("its own handles");
    // The list of this process's own handles has each of them more than once (the handle and
    // the copies made to compare), so look by type and name.
    let of_the_pipe: Vec<_> = held
        .iter()
        .filter(|held| held.name.contains("preck-handle-rules-"))
        .map(|held| held.pipe_end)
        .collect();
    assert!(
        of_the_pipe.contains(&Some(PipeEnd::Server)) &&
            of_the_pipe.contains(&Some(PipeEnd::Client)),
        "the ends of the pipe: {of_the_pipe:?}"
    );
    let sections: Vec<_> = held
        .iter()
        .filter(|held| held.kind == "Section" && held.name.is_empty())
        .map(|held| held.memory_only)
        .collect();
    assert!(
        sections.contains(&Some(true)) && sections.contains(&Some(false)),
        "the sections with no name: {sections:?}"
    );
    drop((server, client, memory, of_a_file));
}
