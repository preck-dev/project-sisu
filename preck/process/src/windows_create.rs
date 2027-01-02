// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Making a process on Windows with what Rust's `Command` cannot pass
//! (`docs/design/process-lockdown-windows.md`, section 3).
//!
//! On Windows most of what confines a process is an argument of the call that makes it: the
//! token that it runs under, the exact list of handles that it inherits, whether it is an
//! AppContainer, and the mitigation policies that it cannot take off again. Rust's `Command`
//! passes none of them in a stable release, so a lockdown that needs one of them makes the
//! process here, with `CreateProcessW` or `CreateProcessAsUserW` and a list of attributes.
//!
//! Every process made here
//!
//! * is made **suspended**: not one instruction of it runs until the lockdown has looked at it
//!   from outside and resumed its first thread;
//! * inherits **only the handles that are listed**, and no others, whatever else in the first
//!   process happens to be inheritable at that moment;
//! * has **no console**, and no standard input but the pipe of its sound, if it has one. A
//!   console is shared with the program that started the browser, and a process that holds it can
//!   put keystrokes into it. Standard output and standard error are the pipes that the launcher
//!   made for this child (issue #936), never handles of the first process's own.

use std::any::Any;
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{
    AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle, RawHandle,
};
use std::os::windows::process::ExitStatusExt;
use std::process::{Command, ExitStatus};
use std::{io, mem, ptr};

use windows_sys::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_INSUFFICIENT_BUFFER, GetLastError, HANDLE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::{SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, CreateProcessW,
    DETACHED_PROCESS, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetCurrentProcess, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
    PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
    STARTUPINFOEXW, STARTUPINFOW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};

use crate::command_line::{command_line, command_line_as_written};

/// The value of the attribute that keeps a process from making child processes
/// (`PROCESS_CREATION_CHILD_PROCESS_RESTRICTED`).
const NO_CHILD_PROCESSES: u32 = 0x01;

/// The value of the attribute that takes an AppContainer out of the group "all application
/// packages", which makes it a less privileged AppContainer
/// (`PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT`).
const NOT_ALL_APPLICATION_PACKAGES: u32 = 0x01;

/// What a process is to be made with, beyond its command.
pub(crate) struct Creation<'a> {
    /// The token that the process runs under. `None` is the token of this process, or, with
    /// `app_container`, the one that Windows makes of it.
    pub(crate) token: Option<BorrowedHandle<'a>>,
    /// The handles that the process inherits. Each must be inheritable when `create` is called.
    pub(crate) inherit: &'a [RawHandle],
    /// The child's standard output and standard error. `None`: it has neither.
    pub(crate) output: Option<[RawHandle; 2]>,
    /// The child's standard input. `None`: it has none.
    pub(crate) input: Option<RawHandle>,
    /// The identifier of the AppContainer that the process is to run in.
    pub(crate) app_container: Option<*mut c_void>,
    /// With `app_container`: a less privileged AppContainer.
    pub(crate) less_privileged: bool,
    /// With `app_container`: the capabilities that the container has.
    pub(crate) capabilities: &'a [SID_AND_ATTRIBUTES],
    /// The mitigation policies, as the two numbers of `PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY`.
    pub(crate) mitigations: [u64; 2],
    /// The process may not make child processes (a property of its token).
    pub(crate) no_child_processes: bool,
    /// The name of the desktop that the process is made on. `None` is the desktop of this
    /// process.
    pub(crate) desktop: Option<&'a str>,
}

impl<'a> Creation<'a> {
    /// A process with no lockdown: the token and the desktop of this process, no AppContainer
    /// and no policies, the handles in `inherit`, the two ends in `output` and `input`.
    pub(crate) fn unconfined(
        inherit: &'a [RawHandle],
        output: Option<[RawHandle; 2]>,
        input: Option<RawHandle>,
    ) -> Self {
        Creation {
            token: None,
            inherit,
            output,
            input,
            app_container: None,
            less_privileged: false,
            capabilities: &[],
            mitigations: [0, 0],
            no_child_processes: false,
            desktop: None,
        }
    }
}

/// A process that was made here: its handle, the handle of its first thread, and its number.
#[derive(Debug)]
pub(crate) struct MadeProcess {
    process: OwnedHandle,
    first_thread: OwnedHandle,
    pid: u32,
    /// What the lockdown made for this process and takes back when the launcher lets go of it.
    /// It is dropped after the handles above.
    kept: Vec<Box<dyn Any + Send + Sync>>,
}

impl MadeProcess {
    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    /// Keep `what` for as long as this value lives, and drop it with it.
    pub(crate) fn keep(&mut self, what: Box<dyn Any + Send + Sync>) {
        self.kept.push(what);
    }

    pub(crate) fn first_thread(&self) -> RawHandle {
        self.first_thread.as_raw_handle()
    }

    /// How the process ended, if it has ended. This does not wait.
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.wait_for(0)
    }

    pub(crate) fn wait(&mut self) -> io::Result<ExitStatus> {
        self.wait_for(INFINITE)?
            .ok_or_else(|| io::Error::other("a wait without a limit ended without the process"))
    }

    pub(crate) fn kill(&mut self) -> io::Result<()> {
        // SAFETY: the handle is a process handle that this value owns.
        #[allow(unsafe_code)]
        let ended = unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
        if ended == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn wait_for(&mut self, milliseconds: u32) -> io::Result<Option<ExitStatus>> {
        // SAFETY: the handle is a process handle that this value owns, and `code` is where the
        // exit code is written.
        #[allow(unsafe_code)]
        unsafe {
            match WaitForSingleObject(self.process.as_raw_handle(), milliseconds) {
                WAIT_OBJECT_0 => {},
                WAIT_TIMEOUT => return Ok(None),
                _ => return Err(io::Error::last_os_error()),
            }
            let mut code = 0;
            if GetExitCodeProcess(self.process.as_raw_handle(), &mut code) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(ExitStatus::from_raw(code)))
        }
    }
}

impl AsRawHandle for MadeProcess {
    fn as_raw_handle(&self) -> RawHandle {
        self.process.as_raw_handle()
    }
}

impl AsHandle for MadeProcess {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.process.as_handle()
    }
}

/// Make the process that `command` describes, suspended, with what `creation` says, in the job
/// that ends it when this process does ([`crate::lifetime::job`]).
///
/// Of `command`, its program (taken as the path that it is, with no search), its arguments, the
/// variables set on it and its directory are used. The new process gets those variables and none
/// of this process's own (issue #570). What it says about standard input,
/// output and error is not: see the module's documentation.
pub(crate) fn create(command: &Command, creation: &Creation<'_>) -> io::Result<MadeProcess> {
    // In the job from the start: this process may end before it does anything more with the
    // child, and a suspended child that is in no job then stays for good (issue #1584).
    if let Some(job) = crate::lifetime::job() {
        match create_in(command, creation, Some(job)) {
            Ok(made) => return Ok(made),
            // A system that does not let this process's job hold another still starts its
            // children, as before; `lifetime::after_spawn` says what becomes of them.
            Err(error) => log::warn!("A child could not be made in the job object: {error}"),
        }
    }
    create_in(command, creation, None)
}

fn create_in(
    command: &Command,
    creation: &Creation<'_>,
    job: Option<HANDLE>,
) -> io::Result<MadeProcess> {
    let program = wide(command.get_program())?;
    let arguments: Vec<Vec<u16>> = command
        .get_args()
        .map(|argument| argument.encode_wide().collect())
        .collect();
    // The line without the zero at the end of `program`.
    let mut line = command_line(&program[..program.len() - 1], &arguments)?;
    let environment = environment(command)?;
    let directory = command
        .get_current_dir()
        .map(|directory| wide(directory.as_os_str()))
        .transpose()?;

    // The child's ends of the pipes for its standard output and standard error: a copy of each
    // that the child may inherit, which is closed again when this returns.
    let [output, error] = creation.output.map_or([None, None], |ends| ends.map(Some));
    let output = output.map(inheritable_copy).transpose()?;
    let error = error.map(inheritable_copy).transpose()?;
    let input = creation.input.map(inheritable_copy).transpose()?;
    let mut handles: Vec<HANDLE> = creation.inherit.to_vec();
    handles.extend(
        output
            .iter()
            .chain(&error)
            .chain(&input)
            .map(AsRawHandle::as_raw_handle),
    );

    let capabilities = creation
        .app_container
        .map(|identifier| SECURITY_CAPABILITIES {
            AppContainerSid: identifier,
            Capabilities: if creation.capabilities.is_empty() {
                ptr::null_mut()
            } else {
                creation.capabilities.as_ptr().cast_mut()
            },
            CapabilityCount: creation.capabilities.len() as u32,
            Reserved: 0,
        });
    let no_child_processes = NO_CHILD_PROCESSES;
    let not_all_packages = NOT_ALL_APPLICATION_PACKAGES;

    let mut attributes = Attributes::new(6)?;
    if let Some(job) = &job {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_JOB_LIST,
            ptr::from_ref(job).cast(),
            mem::size_of::<HANDLE>(),
        )?;
    }
    if !handles.is_empty() {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            handles.as_ptr().cast(),
            mem::size_of_val(handles.as_slice()),
        )?;
    }
    if creation.mitigations != [0, 0] {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
            creation.mitigations.as_ptr().cast(),
            mem::size_of_val(&creation.mitigations),
        )?;
    }
    if let Some(capabilities) = &capabilities {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            ptr::from_ref(capabilities).cast(),
            mem::size_of::<SECURITY_CAPABILITIES>(),
        )?;
        if creation.less_privileged {
            attributes.set(
                PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
                ptr::from_ref(&not_all_packages).cast(),
                mem::size_of::<u32>(),
            )?;
        }
    }
    if creation.no_child_processes {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
            ptr::from_ref(&no_child_processes).cast(),
            mem::size_of::<u32>(),
        )?;
    }

    // SAFETY: the structure is plain numbers and pointers, and all zero is a valid value of it.
    #[allow(unsafe_code)]
    let mut startup: STARTUPINFOEXW = unsafe { mem::zeroed() };
    startup.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = input
        .as_ref()
        .map_or(ptr::null_mut(), AsRawHandle::as_raw_handle);
    startup.StartupInfo.hStdOutput = output
        .as_ref()
        .map_or(ptr::null_mut(), AsRawHandle::as_raw_handle);
    startup.StartupInfo.hStdError = error
        .as_ref()
        .map_or(ptr::null_mut(), AsRawHandle::as_raw_handle);
    startup.lpAttributeList = attributes.list();
    // The name has to be writable, as the structure wants it, and to live until the call below
    // has returned.
    let mut desktop = creation
        .desktop
        .map(|name| wide(OsStr::new(name)))
        .transpose()?;
    if let Some(desktop) = &mut desktop {
        startup.StartupInfo.lpDesktop = desktop.as_mut_ptr();
    }

    let flags = CREATE_SUSPENDED |
        CREATE_UNICODE_ENVIRONMENT |
        DETACHED_PROCESS |
        EXTENDED_STARTUPINFO_PRESENT;
    let inherit_handles = i32::from(!handles.is_empty());
    let directory_pointer = directory
        .as_ref()
        .map_or(ptr::null(), |directory| directory.as_ptr());
    // SAFETY: the structure is plain numbers and pointers; the call fills it in.
    #[allow(unsafe_code)]
    let mut made: PROCESS_INFORMATION = unsafe { mem::zeroed() };

    // SAFETY: every pointer is to memory that lives until the call has returned: the program's
    // name, the command line (writable, as the call wants it), the environment and the
    // directory end in a zero; `startup` is the extended structure that the flag announces, and
    // its list of attributes and everything that the list points to (the handles, the
    // policies, the capabilities) are alive in this function. The token, if there is one, is
    // borrowed for the length of the call.
    #[allow(unsafe_code)]
    let created = unsafe {
        match creation.token {
            Some(token) => CreateProcessAsUserW(
                token.as_raw_handle(),
                program.as_ptr(),
                line.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                inherit_handles,
                flags,
                environment.as_ptr().cast(),
                directory_pointer,
                ptr::addr_of!(startup.StartupInfo),
                &mut made,
            ),
            None => CreateProcessW(
                program.as_ptr(),
                line.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                inherit_handles,
                flags,
                environment.as_ptr().cast(),
                directory_pointer,
                ptr::addr_of!(startup.StartupInfo),
                &mut made,
            ),
        }
    };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so both are handles that Windows has just made for this
    // process and that nothing else owns.
    #[allow(unsafe_code)]
    let (process, first_thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(made.hProcess),
            OwnedHandle::from_raw_handle(made.hThread),
        )
    };
    Ok(MadeProcess {
        process,
        first_thread,
        pid: made.dwProcessId,
        kept: Vec::new(),
    })
}

/// Start `program` as it is, running, with this process's environment and directory, and with
/// no inheritance at all (`bInheritHandles` is false). Returns the handle of the process.
pub(crate) fn start_inheriting_nothing(
    program: &OsStr,
    arguments: &[&OsStr],
) -> io::Result<OwnedHandle> {
    let program = wide(program)?;
    let arguments: Vec<Vec<u16>> = arguments
        .iter()
        .map(|argument| argument.encode_wide().collect())
        .collect();
    let line = command_line(&program[..program.len() - 1], &arguments)?;
    run_inheriting_nothing(&program, line)
}

/// [`start_inheriting_nothing`] with the arguments as they are written
/// ([`command_line_as_written`]).
pub(crate) fn start_inheriting_nothing_as_written(
    program: &OsStr,
    arguments: &OsStr,
) -> io::Result<OwnedHandle> {
    let program = wide(program)?;
    let arguments: Vec<u16> = arguments.encode_wide().collect();
    let line = command_line_as_written(&program[..program.len() - 1], &arguments)?;
    run_inheriting_nothing(&program, line)
}

/// `program` ends in a zero, as does `line`.
fn run_inheriting_nothing(program: &[u16], mut line: Vec<u16>) -> io::Result<OwnedHandle> {
    // SAFETY: both structures are plain numbers and pointers, and all zero is a valid value.
    #[allow(unsafe_code)]
    let (mut startup, mut made): (STARTUPINFOW, PROCESS_INFORMATION) =
        unsafe { (mem::zeroed(), mem::zeroed()) };
    startup.cb = mem::size_of::<STARTUPINFOW>() as u32;
    // SAFETY: the program's name and the command line (writable, as the call wants it) end in a
    // zero and live until the call has returned, as do the two structures.
    #[allow(unsafe_code)]
    let created = unsafe {
        CreateProcessW(
            program.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            0,
            ptr::null(),
            ptr::null(),
            &startup,
            &mut made,
        )
    };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so both are handles that Windows has just made for this
    // process and that nothing else owns.
    #[allow(unsafe_code)]
    let (process, _first_thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(made.hProcess),
            OwnedHandle::from_raw_handle(made.hThread),
        )
    };
    Ok(process)
}

/// A list of attributes for the making of a process, and the memory that it lives in.
struct Attributes {
    /// The memory of the list. Words, so that it is aligned for anything that Windows keeps
    /// in it.
    memory: Vec<usize>,
}

impl Attributes {
    /// A list with room for `count` attributes.
    fn new(count: u32) -> io::Result<Attributes> {
        let mut size = 0;
        // SAFETY: with no list, the call only writes the size that a list needs.
        #[allow(unsafe_code)]
        unsafe {
            InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &mut size);
            if GetLastError() != ERROR_INSUFFICIENT_BUFFER {
                return Err(io::Error::last_os_error());
            }
        }
        let mut memory = vec![0usize; size.div_ceil(mem::size_of::<usize>())];
        // SAFETY: `memory` is at least `size` bytes, writable and aligned.
        #[allow(unsafe_code)]
        let initialised = unsafe {
            InitializeProcThreadAttributeList(memory.as_mut_ptr().cast(), count, 0, &mut size)
        };
        if initialised == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Attributes { memory })
    }

    fn list(&mut self) -> *mut c_void {
        self.memory.as_mut_ptr().cast()
    }

    /// Set one attribute. The list keeps the pointer and not a copy, so what `value` points to
    /// must outlive the list; every caller passes something that lives as long as its
    /// function, which is where the list lives too.
    fn set(&mut self, attribute: u32, value: *const c_void, size: usize) -> io::Result<()> {
        // SAFETY: the list was initialised with room for every attribute that `create` sets,
        // and `value` points to `size` readable bytes.
        #[allow(unsafe_code)]
        let set = unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                attribute as usize,
                value,
                size,
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was initialised in `new` and is not used after this.
        #[allow(unsafe_code)]
        unsafe {
            DeleteProcThreadAttributeList(self.list());
        }
    }
}

/// `text` as Windows takes it: UTF-16 with a zero at the end. A zero inside is an error.
fn wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = text.encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a zero inside a name",
        ));
    }
    wide.push(0);
    Ok(wide)
}

/// The environment of the new process, as one block: the variables that are set on `command`,
/// each as `name=value` and a zero, sorted by name without regard to case as Windows asks, and
/// one more zero at the end. Nothing is taken from this process's environment: `Command` does
/// not say whether it was to be cleared, so a child that is made here gets what was put on the
/// command and nothing by default.
fn environment(command: &Command) -> io::Result<Vec<u16>> {
    let mut variables: Vec<(&OsStr, &OsStr)> = command
        .get_envs()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect();
    variables.sort_by_key(|(name, _)| name.to_ascii_uppercase());

    let mut block = Vec::new();
    for (name, value) in &variables {
        let before = block.len();
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        if block[before..].contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a zero inside an environment variable",
            ));
        }
        block.push(0);
    }
    if variables.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

/// A copy of `handle` that a child may inherit.
pub(crate) fn inheritable_copy(handle: RawHandle) -> io::Result<OwnedHandle> {
    let mut copy = ptr::null_mut();
    // SAFETY: a plain call. `handle` is open for the length of this call, and `DuplicateHandle`
    // writes the new handle to `copy`.
    #[allow(unsafe_code)]
    let duplicated = unsafe {
        let this_process = GetCurrentProcess();
        DuplicateHandle(
            this_process,
            handle,
            this_process,
            &mut copy,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        )
    };
    if duplicated == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `copy` is a new handle that nothing else owns.
    #[allow(unsafe_code)]
    let copy = unsafe { OwnedHandle::from_raw_handle(copy) };
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::process::Command;

    use super::environment;
    use crate::environment::set_from;

    /// The block that Windows would be given for the first process's variables in `variables`,
    /// one `name=value` each.
    fn block_for(variables: &[(&str, &str)]) -> Vec<String> {
        let mut command = Command::new("never-started");
        set_from(
            &mut command,
            variables
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value))),
            false,
            crate::Confinement::LockedDown,
        );
        let block = environment(&command).expect("a block");
        let text = String::from_utf16(&block).expect("the block is text");
        assert!(text.ends_with("\0\0"), "{text:?}");
        text.split('\0')
            .filter(|variable| !variable.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Issue #570. The whole block is compared, so a variable of this test's own process that
    /// came into it (as each did before) fails the test as much as a secret does.
    #[test]
    fn the_block_holds_the_listed_variables_and_nothing_else() {
        let block = block_for(&[
            ("windir", r"C:\Windows"),
            ("http_proxy", "http://someone:made-up-secret@127.0.0.1:9"),
            ("HTTPS_PROXY", "http://someone:made-up-secret@127.0.0.1:9"),
            ("PRECK_A_NAME_NOBODY_KNOWS", "made-up-secret"),
            ("USERPROFILE", r"C:\Users\someone"),
            ("SystemRoot", r"C:\Windows"),
        ]);
        assert_eq!(block, [r"SystemRoot=C:\Windows", r"windir=C:\Windows"]);
    }
}
