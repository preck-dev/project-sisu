// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The written list of the handles of a content process, and the comparison with it. Two tests
//! hold handles against it: `tests/windows_lockdown.rs` those of the probe's child (issue #944),
//! and `preck-headless smoke --sandbox` those of servoshell's content processes (issue #945).
//! The module that includes this one includes `windows_handles.rs` beside it.

use super::windows_handles::{Held, PipeEnd};

/// What the name of every channel of `ipc-channel` begins with.
const A_CHANNEL: &str = r"\Device\NamedPipe\rust-ipc-";

/// The written list (issue #944, item 10 of the work list): what a content process may hold a
/// handle of when it has entered and started. An entry is a type of object, the name of the
/// object as [`as_written`] writes it, and the highest access that the handle may have (issue
/// #1566); a name that ends in `*` is what a name begins with. A handle that no entry covers,
/// or with a right that its entry does not give, fails the test, and so a new one is looked at
/// before it is written here.
///
/// The values are the access that each handle had on Windows 11, Server 2022 and Server 2025
/// (issue #1566). Five entries were in none of those logs: the directory of the session's names,
/// the mutant and the semaphore with `WilStaging` in their names, and the two keys under
/// `_Classes`. Theirs is chosen and not measured: to look and to read for the directory and the
/// keys, to wait and to change the state for the mutant and the semaphore.
///
/// There is no process, no thread and no token among them.
const THE_HANDLES_OF_A_CONTENT_PROCESS: &[(&str, &str, u32)] = &[
    // What the program's start-up and Windows' own libraries make, with no name.
    ("Event", "", 0x1f_0003),
    ("IoCompletion", "", 0x1f_0003),
    ("IRTimer", "", 0x1f_0003),
    ("TpWorkerFactory", "", 0xf_00ff),
    ("WaitCompletionPacket", "", 0x1),
    ("SchedulerSharedData", "", 0x1),
    // The connection to Windows' own server process, and what reports events to Windows'
    // tracing. Neither can be asked for a name from outside.
    ("ALPC Port", "", 0x1f_0001),
    ("EtwRegistration", "(cannot be copied)", 0x804),
    // Where Windows keeps the libraries that are loaded already, and the names of the session.
    ("Directory", r"\KnownDlls", 0x3),
    ("Directory", r"\Sessions\N\BaseNamedObjects", 0x3),
    (
        "Mutant",
        r"\Sessions\N\BaseNamedObjects\SMN:N:N:WilStaging_N",
        0x10_0001,
    ),
    (
        "Semaphore",
        r"\Sessions\N\BaseNamedObjects\SMN:N:N:WilStaging_N_p*",
        0x10_0003,
    ),
    // Keys of the registry that were opened before the token could refuse it.
    ("Key", r"\REGISTRY\MACHINE", 0x2_0039),
    (
        "Key",
        r"\REGISTRY\MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options",
        0x9,
    ),
    ("Key", r"\REGISTRY\MACHINE\SOFTWARE\Microsoft\Ole", 0x2_0019),
    (
        "Key",
        r"\REGISTRY\MACHINE\SYSTEM\ControlSetN\Control\Nls\Sorting\Versions",
        0x2_0019,
    ),
    (
        "Key",
        r"\REGISTRY\MACHINE\SYSTEM\ControlSetN\Control\Session Manager",
        0x1,
    ),
    (
        "Key",
        r"\REGISTRY\USER\S-N-N-N-N-N-N-N_Classes\Local Settings",
        0x2_0019,
    ),
    (
        "Key",
        r"\REGISTRY\USER\S-N-N-N-N-N-N-N_Classes\Local Settings\Software\Microsoft",
        0x2_0019,
    ),
    // The random numbers of the system.
    ("File", r"\Device\CNG", 0x10_0001),
    // Windows Server 2022 alone: semaphores with no name, and the device of the part of
    // Windows' kernel that does its cryptography for programs.
    ("Semaphore", "", 0x10_0003),
    ("File", r"\Device\KsecDD", 0x10_0003),
    // The control pipe and the channels of the launcher.
    ("File", r"\Device\NamedPipe\rust-ipc-*", 0x12_019f),
    // The folder that the process was started in, which every process holds.
    ("File", "(the working directory)", 0x10_0020),
];

/// What a child may hold that the first process holds too: the object itself, and not one like
/// it: the two directories, which are Windows' own and which every process opens. A child's
/// standard output and standard error are pipes that the launcher makes for it (issue #936). No
/// pipe of the launcher is among what may be shared: each end of a pipe is an object of its own,
/// and the launcher keeps none of the ends that it puts into the child. Everything else on the
/// list above has to be the child's own: an entry there is a type and a name, which an object of
/// the first process can have as well.
const SHARED_WITH_THE_FIRST_PROCESS: &[(&str, &str)] = &[
    ("Directory", r"\KnownDlls"),
    ("Directory", r"\Sessions\N\BaseNamedObjects"),
];

/// Standard output and standard error, which are pipes of the child's own: the question for
/// their names is not answered. Such an answer says nothing about the file, so these are
/// counted, and a child holds no more than the two, and the pipe for its crash trace where
/// [`THE_PIPE_FOR_THE_CRASH_TRACE`] is listed.
const FILES_THAT_CANNOT_BE_NAMED: usize = 2;

/// The highest access of such a file.
const THE_ACCESS_OF_A_FILE_THAT_CANNOT_BE_NAMED: u32 = 0x12_0196;

/// The pipe for a child's crash trace (issue #2797), which the window's process gives each child
/// (`preck-shell`) and no other program here does. Windows does not answer for its name either.
/// A list that holds this entry lets one more such file through (issue #2946).
#[allow(dead_code)]
pub const THE_PIPE_FOR_THE_CRASH_TRACE: (&str, &str, u32) = (
    "File",
    "(the pipe for the crash trace)",
    THE_ACCESS_OF_A_FILE_THAT_CANNOT_BE_NAMED,
);

/// The two directories of Windows that are on the list. A child holds no more than one handle
/// of each: a second one would be of the same object, and pass as the first does.
const DIRECTORIES_HELD_ONCE: [&str; 2] = [r"\KnownDlls", r"\Sessions\N\BaseNamedObjects"];

/// A name as the written list has it: each run of digits as `N`, and the folder that this
/// process is in, which a child is started in, in words.
fn as_written(name: &str) -> String {
    let here = std::env::current_dir().expect("the working directory");
    let here = here.to_string_lossy();
    // Without the drive: the name of a file begins with the device that it is on.
    let here = here.split_once(':').map_or(&*here, |(_, path)| path);
    if name.starts_with(r"\Device\HarddiskVolume") && name.ends_with(here) {
        return "(the working directory)".to_owned();
    }
    let mut written = String::new();
    let mut in_a_number = false;
    for character in name.chars() {
        if !character.is_ascii_digit() {
            written.push(character);
        } else if !in_a_number {
            written.push('N');
        }
        in_a_number = character.is_ascii_digit();
    }
    written
}

/// Whether the entry of the written list covers a name.
fn covers(entry: &str, name: &str) -> bool {
    entry
        .strip_suffix('*')
        .map_or(name == entry, |beginning| name.starts_with(beginning))
}

/// Why `handle`, which the process `other` holds too, may not be shared with it; `None` if it
/// may. A channel is shared by its sending end only, and shared memory is memory only (issue
/// #1566).
fn not_to_be_shared(
    handle: &Held,
    name: &str,
    other: &str,
    more_shared: &[(&str, &str)],
) -> Option<String> {
    let on = |(kind, entry): &(&str, &str)| handle.kind == *kind && covers(entry, name);
    if !SHARED_WITH_THE_FIRST_PROCESS
        .iter()
        .chain(more_shared)
        .any(on)
    {
        Some(format!("is an object of {other}"))
    } else if handle.kind == "File" &&
        handle.name.starts_with(A_CHANNEL) &&
        handle.pipe_end != Some(PipeEnd::Client)
    {
        Some(format!(
            "is shared with {other} and is not the sending end of a channel"
        ))
    } else if handle.kind == "Section" && handle.memory_only != Some(true) {
        Some(format!("is shared with {other} and is not memory only"))
    } else {
        None
    }
}

/// What of `held`, the handles of one content process with [`Held::shared_with`] about those of
/// the process `other`, may not be shared with it, in words that begin with `under`.
pub fn wrongly_shared(
    under: &str,
    held: &[Held],
    other: &str,
    more_shared: &[(&str, &str)],
) -> Vec<String> {
    held.iter()
        .filter(|handle| !handle.shared_with.is_empty())
        .filter_map(|handle| {
            let name = as_written(&handle.name);
            not_to_be_shared(handle, &name, other, more_shared).map(|why| {
                format!(
                    "{under}: {} {name:?} (access {:#x}) {why}",
                    handle.kind, handle.access
                )
            })
        })
        .collect()
}

/// What `look` lists; where something in it may not be shared with `other`, also what it lists
/// when it is asked once more, after the first. A channel end that was on its way to the process
/// while the two were listed is gone from `other` by then, and a handle that stays shared is
/// still reported. The last listing says what is shared; [`not_on_the_list_of_each`] holds
/// everything else of the first one against the list too.
#[allow(dead_code)]
pub fn looked_at_again_if_wrongly_shared<E>(
    other: &str,
    more_shared: &[(&str, &str)],
    mut look: impl FnMut() -> Result<Vec<Held>, E>,
) -> Result<Vec<Vec<Held>>, E> {
    let held = look()?;
    if wrongly_shared("", &held, other, more_shared).is_empty() {
        Ok(vec![held])
    } else {
        Ok(vec![held, look()?])
    }
}

/// [`not_on_the_list`] of the listings of one process that [`looked_at_again_if_wrongly_shared`]
/// made: every finding of each, except that what is wrongly shared counts in the last one only.
#[allow(dead_code)]
pub fn not_on_the_list_of_each(
    under: &str,
    listings: &[Vec<Held>],
    more: &[(&str, &str, u32)],
    more_shared: &[(&str, &str)],
) -> Vec<String> {
    let Some((last, earlier)) = listings.split_last() else {
        return Vec::new();
    };
    let mut not_listed: Vec<String> = earlier
        .iter()
        .flat_map(|held| not_as_listed(under, held, more))
        .collect();
    not_listed.extend(not_on_the_list(under, last, more, more_shared));
    not_listed
}

/// What of `held`, the handles of one content process, is not as the written list has it, in
/// words that begin with `under`; nothing, if everything is listed. `more` is what this process
/// may hold besides what is on the list, and `more_shared` what it may share with the first
/// process besides the two directories.
pub fn not_on_the_list(
    under: &str,
    held: &[Held],
    more: &[(&str, &str, u32)],
    more_shared: &[(&str, &str)],
) -> Vec<String> {
    let mut not_listed = wrongly_shared(under, held, "the first process", more_shared);
    not_listed.extend(not_as_listed(under, held, more));
    not_listed
}

/// What [`not_on_the_list`] says of `held` apart from what is shared.
fn not_as_listed(under: &str, held: &[Held], more: &[(&str, &str, u32)]) -> Vec<String> {
    let mut not_listed = Vec::new();
    for directory in DIRECTORIES_HELD_ONCE {
        let handles = held
            .iter()
            .filter(|handle| handle.kind == "Directory" && as_written(&handle.name) == directory)
            .count();
        if handles > 1 {
            not_listed.push(format!(
                "{under}: {handles} handles of the directory {directory:?}, and not one"
            ));
        }
    }
    let mut not_named = 0;
    for handle in held {
        let name = as_written(&handle.name);
        // The highest access of all the entries that cover the handle, taken together.
        let listed = THE_HANDLES_OF_A_CONTENT_PROCESS
            .iter()
            .chain(more)
            .filter(|(kind, entry, _)| handle.kind == *kind && covers(entry, &name))
            .map(|(_, _, access)| *access)
            .reduce(|one, other| one | other);
        let highest =
            if handle.kind == "File" && ["(cannot be asked)", "(no answer)"].contains(&&*name) {
                not_named += 1;
                Some(THE_ACCESS_OF_A_FILE_THAT_CANNOT_BE_NAMED)
            } else {
                listed
            };
        let why = match highest {
            None => "is not on the list",
            Some(highest) if handle.access & !highest != 0 => "has more access than the list gives",
            // Shared or not: a section of a file or a program that is open already is one
            // that the token may refuse (issue #1566).
            Some(_) if handle.kind == "Section" && handle.memory_only != Some(true) => {
                "is not memory only"
            },
            Some(_) => continue,
        };
        not_listed.push(format!(
            "{under}: {} {name:?} (access {:#x}) {why}",
            handle.kind, handle.access
        ));
    }
    let may_be_unnamed =
        FILES_THAT_CANNOT_BE_NAMED + usize::from(more.contains(&THE_PIPE_FOR_THE_CRASH_TRACE));
    if not_named > may_be_unnamed {
        not_listed.push(format!(
            "{under}: {not_named} files that cannot be named, and not {may_be_unnamed}"
        ));
    }
    not_listed
}
