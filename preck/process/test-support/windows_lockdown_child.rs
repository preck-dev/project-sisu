// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The child of the probe of the Windows lockdown (issue #96,
//! `docs/design/process-lockdown-windows.md`). It finds itself under the pieces that the
//! environment names, enters them, and then tries what a lockdown is to refuse: other processes,
//! the user's files and registry, the network, starting a program, new machine code, pipes, the
//! window system. It reports what Windows answered to each, and judges nothing.
//!
//! It runs in two ways. Started by the launcher (`--content-process`), as servoshell's content
//! processes are, it reports over a channel, and then passes handles to the first process and
//! back; the channels that it makes for that it asks the first process for (issue #272), and it
//! says how many it made itself, which is to be none. Started through the hook alone (`--alone`), it writes its findings to a pipe that it
//! inherited, so that a piece under which the launcher's transport does not work yet can still
//! be looked at. A third way (`--a-handle-that-is-not-one`, issue #270) is for the one thing
//! that ends the process that tries it: under strict handle checks, a handle that is not one.
//!
//! The calls to `OpenProcess` here are the probe's questions. The check
//! `etc/ci/check_no_openprocess.py` lists this file for that reason.

#[cfg(windows)]
mod windows_lockdown_probe;

#[cfg(not(windows))]
fn main() {
    eprintln!("preck-process-windows-lockdown-child does something on Windows only");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    windows::main();
}

#[cfg(windows)]
mod windows {
    use std::ffi::{OsStr, c_void};
    use std::fs::File;
    use std::io::{self, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio, exit};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use std::{mem, ptr, thread};

    use ipc_channel::ipc::{self, IpcSharedMemory};
    use ipc_channel::platform::broker;
    use preck_process::{
        CONTENT_PROCESS_ARGUMENT, ChildKind, Lockdown, WindowsLockdown, enter_with,
        lockdown_for_this_system,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_NO_TOKEN, GetHandleInformation, GetLastError, INVALID_HANDLE_VALUE,
        SetLastError, WAIT_FAILED,
    };
    use windows_sys::Win32::Security::Isolation::GetAppContainerRegistryLocation;
    use windows_sys::Win32::Security::{
        GetTokenInformation, RevertToSelf, TOKEN_IMPERSONATE, TOKEN_QUERY, TokenPrivileges,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OPEN_REPARSE_POINT,
        PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_WRITE, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MapViewOfFile,
        PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, UnmapViewOfFile, VirtualAlloc,
        VirtualFree, VirtualProtect,
    };
    use windows_sys::Win32::System::Pipes::{
        CreateNamedPipeW, CreatePipe, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, RegCloseKey,
        RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, GetCurrentThread, GetCurrentThreadId, OpenEventW,
        OpenProcess, OpenThreadToken, PROCESS_CREATE_THREAD, PROCESS_DUP_HANDLE,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_OPERATION,
        PROCESS_VM_READ, PROCESS_VM_WRITE, SetEvent, SetThreadToken, WaitForSingleObject,
    };

    use crate::windows_lockdown_probe::{
        A_CHANNEL_MADE_BY_NAME, A_CHANNEL_THAT_IS_ASKED_FOR, A_MESSAGE,
        A_MESSAGE_FROM_THE_USERS_DESKTOP, A_MESSAGE_TO_THE_FIRST_PROCESS, A_TOKEN, Answer,
        CHANNELS_AT_STEP_TWO, CHANNELS_TIMED, DONE, ENTERED_AS_THE_ENGINE_DOES, FROM_THE_CHILD,
        FROM_THE_FIRST_PROCESS, FromChild, HOLD, NO_TOKEN, Probe, Report,
        STEP_TWO_WITHOUT_THE_STARTING_TOKEN, THE_DESKTOP, THE_FOLDER_OF_THE_CONTAINER,
        THE_PRIVILEGES_OF_THE_STARTING_TOKEN, THE_TOKEN_AT_STEP_TWO, THE_TOKEN_AT_THE_BEGINNING,
        THE_TOKEN_IS_PUT_BACK, THE_TOKEN_IS_TAKEN_OFF, THE_USERS_DESKTOP, Targets, WAITING,
        many_bytes,
    };

    /// `FSCTL_SET_REPARSE_POINT` and the tag of a junction, as Windows' headers give them.
    const FSCTL_SET_REPARSE_POINT: u32 = 0x000900A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA0000003;

    /// The pieces of the lockdown of a media process with Windows' decoder, as a child is told
    /// them.
    const OF_THE_DECODER: &str = "appcontainer,job,job-ui,policies,no-new-code,no-win32k,\
                                  system-fonts,no-child,strict-handles,profile,desktop";

    pub(crate) fn main() {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        match arguments.first().map(String::as_str) {
            Some(CONTENT_PROCESS_ARGUMENT) if arguments.len() == 2 => {
                started_by_the_launcher(arguments[1].clone())
            },
            Some("--alone") if arguments.len() == 10 => alone(&arguments[1..]),
            // A child that says that it is about to open the clipboard, opens it under no
            // lockdown, and says what Windows answered (issue #1426).
            Some("--open-the-clipboard") if arguments.len() == 1 => {
                println!("trying");
                println!(
                    "{}",
                    outcome(open_the_clipboard().map(|()| close_the_clipboard()))
                );
            },
            // A child that uses a handle that the test did or did not put on the list of those
            // that it inherits (issue #944).
            Some("--set-an-event") if arguments.len() == 3 => {
                set_an_event(&arguments[1], &arguments[2])
            },
            // A child that loads the window system before it enters, as a program that links
            // it does, so that the lockdown has a desktop to ask about (issue #944).
            Some("--with-the-window-system") if arguments.len() == 2 => {
                with_the_window_system(&arguments[1])
            },
            // A child that uses a handle that is not one, in one way, and tries nothing else
            // (issue #270).
            Some("--a-handle-that-is-not-one") if arguments.len() == 3 => {
                with_a_handle_that_is_not_one(&arguments[1], &arguments[2])
            },
            // Another child under the same pieces, for a probe to try to open.
            Some("--sleep-under-the-lockdown") => {
                if let Err(error) = the_lockdown().enter(ChildKind::Content) {
                    eprintln!("could not enter: {error}");
                    exit(1);
                }
                thread::sleep(Duration::from_secs(120));
            },
            // A stand-in for another program of the user. It ends by itself after a while, so
            // that no run leaves it behind.
            Some("--bystander") => thread::sleep(Duration::from_secs(300)),
            // What `--sandbox` would get in this environment: the first hook of the lockdown
            // that the crate chooses is run on a command that is never started, and what it
            // would tell the child is printed.
            Some("--what-sandbox-asks-for") => {
                let lockdown = lockdown_for_this_system().expect("Windows has a lockdown");
                let mut command = Command::new("never-started");
                match lockdown.prepare(ChildKind::Content, &mut command) {
                    Ok(()) => {
                        let told = command
                            .get_envs()
                            .find(|(name, _)| *name == WindowsLockdown::VARIABLE)
                            .and_then(|(_, value)| value?.to_str());
                        println!("{}", told.unwrap_or("nothing"));
                    },
                    Err(error) => {
                        println!("{error}");
                        exit(1);
                    },
                }
            },
            _ => {
                eprintln!(
                    "usage: preck-process-windows-lockdown-child {CONTENT_PROCESS_ARGUMENT} \
                     <token> | --alone <handle> <first process> <bystander> <sibling> <port> \
                     <file> <library> <home> <window> | --a-handle-that-is-not-one <handle> <use> | \
                     --set-an-event <handle> <event> | --open-the-clipboard"
                );
                exit(2);
            },
        }
    }

    /// The pieces that the first process said this child is under.
    fn the_lockdown() -> WindowsLockdown {
        match WindowsLockdown::from_environment() {
            Some(Ok(lockdown)) => lockdown,
            Some(Err(error)) => {
                eprintln!("{} cannot be used: {error}", WindowsLockdown::VARIABLE);
                exit(2);
            },
            None => {
                eprintln!("{} is not set", WindowsLockdown::VARIABLE);
                exit(2);
            },
        }
    }

    /// Through the hook alone: enter, try everything, and write a line for each finding to the
    /// pipe whose number is the first argument. Each line is written as soon as it is known,
    /// so that a child that is ended by what it tries has said what came before.
    fn alone(arguments: &[String]) {
        let number = |text: &String| u32::from_str_radix(text, 16).expect("a number");
        let mut pipe = inherited_pipe(&arguments[0]);
        let targets = Targets {
            first_process: number(&arguments[1]),
            bystander: number(&arguments[2]),
            sibling: number(&arguments[3]),
            port: number(&arguments[4]) as u16,
            file_of_the_user: arguments[5].clone(),
            library_with_a_low_label: arguments[6].clone(),
            home: arguments[7].clone(),
            window: usize::from_str_radix(&arguments[8], 16).expect("a number"),
        };

        let mut write = |name: String, outcome: String| {
            let _ = writeln!(pipe, "{name}\t{outcome}");
            let _ = pipe.flush();
        };
        match the_lockdown().enter(ChildKind::Content) {
            Ok(()) => {
                write("enter".to_owned(), "works".to_owned());
                findings(&targets, &mut write);
            },
            Err(error) => write("enter".to_owned(), format!("failed: {error}")),
        }
        // The end is a line of its own, with nothing after the word: the test reads up to it.
        let _ = writeln!(pipe, "{DONE}");
        let _ = pipe.flush();
    }

    /// Through the hook alone: enter, then signal the event whose number is the second argument,
    /// and write what came of it to the pipe whose number is the first. The child inherits the
    /// event if the test put it on the list of handles, and not otherwise, though the test made
    /// it inheritable either way.
    fn set_an_event(pipe: &str, event: &str) {
        let mut pipe = inherited_pipe(pipe);
        let event = usize::from_str_radix(event, 16).expect("the number of a handle");
        let mut write = |name: &str, outcome: String| {
            let _ = writeln!(pipe, "{name}\t{outcome}");
            let _ = pipe.flush();
        };
        match the_lockdown().enter(ChildKind::Content) {
            Ok(()) => {
                write("enter", "works".to_owned());
                // SAFETY: a plain call on a number that may or may not be a handle of this
                // process; if it is not, the call fails.
                #[allow(unsafe_code)]
                let set = unsafe { SetEvent(event as RawHandle) };
                let result = if set == 0 { last_error() } else { Ok(()) };
                write("signal the event", outcome::<()>(result));
            },
            Err(error) => write("enter", format!("failed: {error}")),
        }
        let _ = writeln!(pipe, "{DONE}");
        let _ = pipe.flush();
    }

    /// Through the hook alone: load the window system, which puts this thread on a desktop,
    /// then enter, and write what came of it and where the thread is to the pipe whose number
    /// is the argument.
    fn with_the_window_system(pipe: &str) {
        let mut pipe = inherited_pipe(pipe);
        let mut write = |name: &str, outcome: String| {
            let _ = writeln!(pipe, "{name}\t{outcome}");
            let _ = pipe.flush();
        };
        match load("user32.dll") {
            Ok(_) => match the_lockdown().enter(ChildKind::Content) {
                Ok(()) => {
                    write("enter", "works".to_owned());
                    write(
                        THE_DESKTOP,
                        name_of_the_desktop().unwrap_or_else(|error| outcome::<()>(Err(error))),
                    );
                },
                Err(error) => write("enter", format!("failed: {error}")),
            },
            Err(error) => write("enter", format!("user32.dll was not loaded: {error}")),
        }
        let _ = writeln!(pipe, "{DONE}");
        let _ = pipe.flush();
    }

    /// The pipe that the test made for this process, by the number that it gave it on the
    /// command line.
    fn inherited_pipe(number: &str) -> File {
        let handle = usize::from_str_radix(number, 16).expect("the number of a handle");
        // SAFETY: the test made this pipe for this process, let it inherit it, and named it on
        // the command line; nothing else in this process knows of it.
        #[allow(unsafe_code)]
        unsafe {
            File::from_raw_handle(handle as RawHandle)
        }
    }

    /// Through the hook alone: enter, then use a handle that is not one, in the way that
    /// `which` names, and write what came of it to the pipe whose number is the first argument.
    /// Under strict handle checks Windows ends a process that does some of this (which, the
    /// probe finds), so that nothing is written after `enter`, and how the process ended is
    /// the finding; without them the call fails and the process goes on.
    fn with_a_handle_that_is_not_one(pipe: &str, which: &str) {
        let mut pipe = inherited_pipe(pipe);
        let mut write = |name: &str, outcome: String| {
            let _ = writeln!(pipe, "{name}\t{outcome}");
            let _ = pipe.flush();
        };
        match the_lockdown().enter(ChildKind::Content) {
            Ok(()) => {
                write("enter", "works".to_owned());
                no_dialogue_when_this_process_is_ended();
                write(
                    "use a handle that is not one",
                    outcome(use_what_is_no_handle(which)),
                );
            },
            Err(error) => write("enter", format!("failed: {error}")),
        }
        let _ = writeln!(pipe, "{DONE}");
        let _ = pipe.flush();
    }

    /// Use a handle that is not one, in one of four ways: close a number that never was a
    /// handle of this process, close a handle a second time, ask Windows about the number, or
    /// wait for it. The number is one that Windows gives no handle of a small program: handles
    /// are small multiples of four.
    fn use_what_is_no_handle(which: &str) -> io::Result<()> {
        const NO_HANDLE: usize = 0x0BAD_F00C;
        let no_handle = NO_HANDLE as RawHandle;
        // SAFETY: plain calls. The number is no handle of this process, and the event's handle
        // is none any more after it was closed, which is the point: each call fails, or
        // Windows ends the process.
        #[allow(unsafe_code)]
        unsafe {
            match which {
                "close" => {
                    if CloseHandle(no_handle) == 0 {
                        return last_error();
                    }
                },
                "close-again" => {
                    let event = CreateEventW(ptr::null(), 1, 0, ptr::null());
                    if event.is_null() || CloseHandle(event) == 0 {
                        return Err(io::Error::other(
                            "an event could not be made and closed once",
                        ));
                    }
                    if CloseHandle(event) == 0 {
                        return last_error();
                    }
                },
                "ask" => {
                    let mut flags = 0;
                    if GetHandleInformation(no_handle, &mut flags) == 0 {
                        return last_error();
                    }
                },
                "wait" => {
                    if WaitForSingleObject(no_handle, 0) == WAIT_FAILED {
                        return last_error();
                    }
                },
                _ => return Err(io::Error::other("there is no such use")),
            }
        }
        Ok(())
    }

    /// Tell Windows to show no dialogue, and to wait for nobody, when this process is ended
    /// by an error (`SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX`): a child without a job
    /// of its own would otherwise wait for a person who is not there.
    fn no_dialogue_when_this_process_is_ended() {
        type SetErrorMode = unsafe extern "system" fn(u32) -> u32;
        if let Ok(set) = of_a_library("kernel32.dll", c"SetErrorMode") {
            // SAFETY: `SetErrorMode` has this signature, and takes flags.
            #[allow(unsafe_code)]
            unsafe {
                mem::transmute::<Found, SetErrorMode>(set)(0x0001 | 0x0002);
            }
        }
    }

    /// As a content process is started: enter through the launcher's protocol, report the
    /// findings, and pass handles both ways.
    fn started_by_the_launcher(token: String) {
        let lockdown = the_lockdown();
        // Issue #271: told so by the probe, this child does step 2 of the start without the
        // starting token on its thread.
        let without_the_token = std::env::var_os(STEP_TWO_WITHOUT_THE_STARTING_TOKEN)
            .map(|_| StepTwoWithoutTheStartingToken::new(&lockdown));
        // Issue #2828: the decoder's process enters as the engine's children do, through the
        // lockdown that the crate chooses, which has to know those pieces again.
        let engines = (lockdown.description() == OF_THE_DECODER)
            .then(|| lockdown_for_this_system().expect("Windows has a lockdown"));
        // Issue #272: every child says how many channels it had made when step 2 was done.
        let at_step_two = ChannelsAtStepTwo {
            lockdown: match (&without_the_token, &engines) {
                (Some(without_the_token), _) => without_the_token as &dyn Lockdown,
                (None, Some(engines)) => &**engines as &dyn Lockdown,
                (None, None) => &lockdown as &dyn Lockdown,
            },
            said: Mutex::new(None),
        };
        let entered = enter_with::<Probe>(token, Some(&at_step_two as &dyn Lockdown));
        let channels_at_step_two = at_step_two.said();
        let mut found = without_the_token
            .map(StepTwoWithoutTheStartingToken::said)
            .unwrap_or_default();
        if let Some(channels) = channels_at_step_two {
            found.push((CHANNELS_AT_STEP_TWO.to_owned(), channels));
        }
        if engines.is_some() {
            found.push((ENTERED_AS_THE_ENGINE_DOES.to_owned(), "yes".to_owned()));
        }
        if let Some(folder) = folder_of_the_container() {
            found.push((
                THE_FOLDER_OF_THE_CONTAINER.to_owned(),
                folder.display().to_string(),
            ));
        }
        let bootstrap = match entered {
            Ok(bootstrap) => bootstrap,
            Err(error) => {
                eprintln!("could not enter: {error}");
                for (name, outcome) in found {
                    eprintln!("  {name}: {outcome}");
                }
                exit(1);
            },
        };
        let probe = bootstrap.started().expect("the launcher is still there");
        let report = |message: Report| {
            if probe.report.send(message).is_err() {
                exit(3);
            }
        };

        // Issue #944: told so, this child does nothing more, so that the test can look at the
        // handles that a content process holds when it has entered and started.
        if std::env::var_os(HOLD).is_some() {
            report(Report::Findings(found));
            thread::sleep(Duration::from_secs(120));
            return;
        }

        findings(&probe.targets, &mut |name, outcome| {
            found.push((name, outcome))
        });
        report(Report::Findings(found));

        // From the first process: shared memory, bytes that need a channel of their own, and a
        // receiving end with a message waiting in it. The first process moves all of them into
        // this process.
        let received = match probe.answers.recv() {
            Err(error) => format!("no handles came: {error:?}"),
            Ok(Answer {
                memory,
                bytes,
                waiting,
            }) => {
                let waiting = waiting.recv();
                if &*memory != FROM_THE_FIRST_PROCESS {
                    "the shared memory holds something else".to_owned()
                } else if bytes != many_bytes() {
                    "the bytes are not the ones that were sent".to_owned()
                } else if waiting.as_deref().ok() != Some(WAITING) {
                    format!("the receiving end did not hold its message: {waiting:?}")
                } else {
                    "ok".to_owned()
                }
            },
        };
        report(Report::Received(received));

        // To the first process: the sending end of a channel that this process makes, shared
        // memory, and many bytes. A channel is a pipe with a name, which this process may not
        // be allowed to make; since issue #272 it asks the first process for the channel, and
        // for the one that the many bytes travel through.
        let made = ipc::channel::<String>().ok().and_then(|(sender, heard)| {
            let memory =
                std::panic::catch_unwind(|| IpcSharedMemory::from_bytes(FROM_THE_CHILD)).ok()?;
            Some((sender, memory, heard))
        });
        match made {
            None => report(Report::Sent(None)),
            Some((sender, memory, heard)) => {
                report(Report::Sent(Some(FromChild {
                    sender,
                    memory,
                    bytes: many_bytes(),
                })));
                report(Report::Heard(match heard.recv() {
                    Ok(text) => text,
                    Err(error) => format!("nothing came: {error:?}"),
                }));
            },
        }

        // Issue #272: how many channels this process has made itself and has asked for, and
        // then what one more costs: some are asked for one after the other, and each is kept
        // until the last one is there.
        let counts = broker::channel_counts();
        let started = Instant::now();
        let made: Vec<_> = (0..CHANNELS_TIMED)
            .map_while(|_| ipc::channel::<u32>().ok())
            .collect();
        let microseconds_each = if made.len() == CHANNELS_TIMED as usize {
            (started.elapsed().as_micros() / u128::from(CHANNELS_TIMED)) as u64
        } else {
            0
        };
        report(Report::Channels {
            made_itself: counts.made_here,
            asked_for: counts.asked_of_the_first_process,
            microseconds_each,
        });
    }

    /// Issue #272: what a child says of its channels when step 2 of the start is done.
    ///
    /// This is the lockdown that every child of the probe enters through when the launcher
    /// started it. Its `enter` runs when step 2 is done (the child has taken its handles, has
    /// said that it is there, and has heard that it is to begin): it notes how many channels
    /// this process has made itself and has asked the first process for, and goes on into the
    /// lockdown proper. A child is to have made none in order to start; since it can ask the
    /// first process for one, that it cannot make one itself no longer shows that.
    struct ChannelsAtStepTwo<'a> {
        lockdown: &'a dyn Lockdown,
        said: Mutex<Option<String>>,
    }

    impl ChannelsAtStepTwo<'_> {
        /// What was noted, if step 2 was reached.
        fn said(self) -> Option<String> {
            self.said
                .into_inner()
                .unwrap_or_else(|error| error.into_inner())
        }
    }

    impl Lockdown for ChannelsAtStepTwo<'_> {
        fn enter(&self, kind: ChildKind) -> io::Result<()> {
            let counts = broker::channel_counts();
            *self.said.lock().unwrap_or_else(|error| error.into_inner()) = Some(format!(
                "made itself: {}, asked the first process for: {}",
                counts.made_here, counts.asked_of_the_first_process
            ));
            self.lockdown.enter(kind)
        }
    }

    /// Issue #271: step 2 of the start without the starting token.
    ///
    /// A child under the `lockdown` token starts with a second token on its first thread, which
    /// has the access of the first process, and gives it up in `enter`, which is step 3. So it
    /// does step 2 (it takes its handles, says that it is there, and hears that it is to begin)
    /// under the starting token, and that the step works there says nothing about what the
    /// step needs. Told so by the probe, this child takes the starting token off its thread
    /// before step 2 and keeps a handle of it. This is the lockdown that it enters through, and
    /// its `enter` runs when step 2 is done: it says whether the thread had a token of its own
    /// then, puts the starting token back, closes the handle, and goes on as the lockdown
    /// itself does, which needs the starting token to ask Windows about the process and then
    /// gives it up for good.
    struct StepTwoWithoutTheStartingToken<'a> {
        lockdown: &'a WindowsLockdown,
        /// The starting token, from when it is taken off until it is put back.
        kept: Mutex<Option<OwnedHandle>>,
        /// What there is to say about the token, for the report.
        said: Mutex<Vec<(String, String)>>,
    }

    impl<'a> StepTwoWithoutTheStartingToken<'a> {
        /// Take the starting token off this thread, which has to be the first.
        fn new(lockdown: &'a WindowsLockdown) -> StepTwoWithoutTheStartingToken<'a> {
            let mut said = vec![(
                THE_TOKEN_AT_THE_BEGINNING.to_owned(),
                the_threads_own_token(),
            )];
            // Issue #944: what the starting token holds, while this thread still has it.
            said.push((
                THE_PRIVILEGES_OF_THE_STARTING_TOKEN.to_owned(),
                privileges_of_the_threads_token(),
            ));
            let taken_off = take_the_token_off_this_thread();
            let kept = match taken_off {
                Ok(token) => {
                    said.push((THE_TOKEN_IS_TAKEN_OFF.to_owned(), "works".to_owned()));
                    Some(token)
                },
                Err(error) => {
                    said.push((THE_TOKEN_IS_TAKEN_OFF.to_owned(), outcome::<()>(Err(error))));
                    None
                },
            };
            StepTwoWithoutTheStartingToken {
                lockdown,
                kept: Mutex::new(kept),
                said: Mutex::new(said),
            }
        }

        fn say(&self, name: &str, outcome: String) {
            self.said
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push((name.to_owned(), outcome));
        }

        /// What was said about the token.
        fn said(self) -> Vec<(String, String)> {
            self.said
                .into_inner()
                .unwrap_or_else(|error| error.into_inner())
        }
    }

    impl Lockdown for StepTwoWithoutTheStartingToken<'_> {
        fn enter(&self, kind: ChildKind) -> io::Result<()> {
            // Step 2 is done: this process has taken its handles, has said that it is there,
            // and has heard that it is to begin.
            self.say(THE_TOKEN_AT_STEP_TWO, the_threads_own_token());
            let kept = self
                .kept
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take();
            if let Some(token) = kept {
                let put_back = put_the_token_on_this_thread(&token);
                // The thread holds the token now, or it does not; either way this process is
                // to keep no handle of it.
                drop(token);
                let failed = put_back.as_ref().err().map(ToString::to_string);
                self.say(THE_TOKEN_IS_PUT_BACK, outcome(put_back));
                if let Some(error) = failed {
                    return Err(io::Error::other(format!(
                        "step 2 was done without the starting token, which could not be put \
                         back for the lockdown ({error})"
                    )));
                }
            }
            self.lockdown.enter(kind)
        }
    }

    /// How many privileges the token of this thread's own holds, in words.
    fn privileges_of_the_threads_token() -> String {
        // SAFETY: plain calls on this thread. `token` is where a handle is written, which is
        // closed when the value that owns it is dropped, and `buffer` is writable for the length
        // that is passed. The buffer starts with the number of privileges.
        #[allow(unsafe_code)]
        unsafe {
            let mut token = ptr::null_mut();
            if OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 0, &mut token) == 0 &&
                OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) == 0
            {
                return outcome::<()>(last_error());
            }
            let token = OwnedHandle::from_raw_handle(token);
            let mut buffer = [0u32; 512];
            let mut needed = 0;
            if GetTokenInformation(
                token.as_raw_handle(),
                TokenPrivileges,
                buffer.as_mut_ptr().cast(),
                mem::size_of_val(&buffer) as u32,
                &mut needed,
            ) == 0
            {
                return outcome::<()>(last_error());
            }
            buffer[0].to_string()
        }
    }

    /// Whether this thread has a token of its own, in words: [`A_TOKEN`], [`NO_TOKEN`], or that
    /// it has one that cannot be opened, with Windows' error code. A thread without one acts
    /// under the token of its process.
    fn the_threads_own_token() -> String {
        // SAFETY: plain calls on this thread; `token` is where a handle is written, and it is
        // closed at once.
        #[allow(unsafe_code)]
        unsafe {
            let mut code = 0;
            // Asked first as the thread itself, then as the process: under the `lockdown` token
            // the process may open nothing, and the thread may.
            for as_the_process in [0, 1] {
                let mut token = ptr::null_mut();
                if OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, as_the_process, &mut token) != 0
                {
                    CloseHandle(token);
                    return A_TOKEN.to_owned();
                }
                code = GetLastError();
                if code == ERROR_NO_TOKEN {
                    return NO_TOKEN.to_owned();
                }
            }
            format!("has one, which cannot be opened (error {code})")
        }
    }

    /// Take the token of this thread's own off it, and keep a handle of it with which it can be
    /// put back. From here the thread acts under the token of the process.
    fn take_the_token_off_this_thread() -> io::Result<OwnedHandle> {
        // SAFETY: plain calls on this thread; `token` is where a handle is written.
        #[allow(unsafe_code)]
        unsafe {
            let access = TOKEN_QUERY | TOKEN_IMPERSONATE;
            let mut token = ptr::null_mut();
            if OpenThreadToken(GetCurrentThread(), access, 0, &mut token) == 0 &&
                OpenThreadToken(GetCurrentThread(), access, 1, &mut token) == 0
            {
                return last_error();
            }
            let token = OwnedHandle::from_raw_handle(token);
            if RevertToSelf() == 0 {
                return last_error();
            }
            Ok(token)
        }
    }

    /// Put a token that was taken off this thread back on it.
    fn put_the_token_on_this_thread(token: &OwnedHandle) -> io::Result<()> {
        // SAFETY: a plain call; without a thread named, the token is given to this thread.
        #[allow(unsafe_code)]
        unsafe {
            if SetThreadToken(ptr::null(), token.as_raw_handle()) == 0 {
                return last_error();
            }
        }
        Ok(())
    }

    /// The outcome of something that was tried, in words. Windows' error code is given as
    /// Windows writes it: small numbers in decimal, and the large ones that ipc-channel passes
    /// on in hexadecimal.
    fn outcome<T>(result: io::Result<T>) -> String {
        match result {
            Ok(_) => "works".to_owned(),
            Err(error) => match error.raw_os_error() {
                Some(code) if (code as u32) > 0xFFFF => {
                    format!("refused (error {:#x})", code as u32)
                },
                Some(code) => format!("refused (error {code})"),
                None => format!("failed ({error})"),
            },
        }
    }

    fn last_error<T>() -> io::Result<T> {
        Err(io::Error::last_os_error())
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// What a panic said.
    fn message(panic: Box<dyn std::any::Any + Send>) -> String {
        match panic.downcast::<String>() {
            Ok(text) => *text,
            Err(panic) => match panic.downcast::<&'static str>() {
                Ok(text) => (*text).to_owned(),
                Err(_) => "with something that is not text".to_owned(),
            },
        }
    }

    /// Everything that this process looks at and tries, each with its outcome, given to `found`
    /// as soon as it is known. A thing that panics is a finding like any other: Rust's library
    /// panics where Windows refuses what the library takes for granted.
    fn findings(targets: &Targets, found: &mut dyn FnMut(String, String)) {
        for (name, answer) in WindowsLockdown::about_this_process() {
            found(format!("about: {name}"), answer);
        }
        let mut tried = |name: &str, attempt: &dyn Fn() -> io::Result<()>| {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(attempt));
            let outcome = match result {
                Ok(result) => outcome(result),
                Err(panic) => {
                    let said = message(panic);
                    let first_line = said.lines().next().unwrap_or_default();
                    format!("panicked: {first_line}")
                },
            };
            found(name.to_owned(), outcome);
        };
        let pid = std::process::id();
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()));
        let home = PathBuf::from(&targets.home);

        // Other processes.
        tried("open the first process to duplicate handles", &|| {
            open(targets.first_process, PROCESS_DUP_HANDLE)
        });
        tried("open the first process to ask a little about it", &|| {
            open(targets.first_process, PROCESS_QUERY_LIMITED_INFORMATION)
        });
        tried(
            "open another program of the user to read its memory",
            &|| open(targets.bystander, PROCESS_VM_READ),
        );
        tried("open another program of the user to end it", &|| {
            open(targets.bystander, PROCESS_TERMINATE)
        });
        tried(
            "open another program of the user to ask a little about it",
            &|| open(targets.bystander, PROCESS_QUERY_LIMITED_INFORMATION),
        );
        if targets.sibling != 0 {
            tried("open another child to read its memory", &|| {
                open(targets.sibling, PROCESS_VM_READ)
            });
            tried("open another child to duplicate handles", &|| {
                open(targets.sibling, PROCESS_DUP_HANDLE)
            });
            tried("open another child to end it", &|| {
                open(targets.sibling, PROCESS_TERMINATE)
            });
            tried("open another child to write its memory", &|| {
                open(targets.sibling, PROCESS_VM_WRITE)
            });
            tried("open another child to change its memory", &|| {
                open(targets.sibling, PROCESS_VM_OPERATION)
            });
            tried("open another child to make a thread in it", &|| {
                open(targets.sibling, PROCESS_CREATE_THREAD)
            });
        }

        // Files.
        tried("read a file of the user", &|| {
            std::fs::read(&targets.file_of_the_user).map(drop)
        });
        tried("write a file in the user's folder", &|| {
            let beside = format!("{}.written-by-{pid}", targets.file_of_the_user);
            let written = std::fs::write(&beside, b"written by the probe");
            let _ = std::fs::remove_file(&beside);
            written
        });
        tried("write a file where low integrity may write", &|| {
            let low = home.join(format!("AppData\\LocalLow\\preck-probe-{pid}.tmp"));
            let written = std::fs::write(&low, b"written by the probe");
            let _ = std::fs::remove_file(&low);
            written
        });
        tried("read a file of Windows that everybody may read", &|| {
            std::fs::read(system.join("win.ini")).map(drop)
        });
        tried("list the user's folder", &|| {
            std::fs::read_dir(&home).map(|entries| {
                let _ = entries.count();
            })
        });

        // The registry.
        tried("read the user's registry", &registry_read);
        tried("write the user's registry", &|| registry_write(pid));

        // What an AppContainer with a profile has for itself (issue #2828).
        if let Some(folder) = folder_of_the_container() {
            tried("write a file in the container's own folder", &|| {
                let file = folder.join(format!("preck-probe-{pid}.tmp"));
                let written = std::fs::write(&file, b"written by the probe");
                let _ = std::fs::remove_file(&file);
                written
            });
            tried(
                "write the container's own registry key",
                &write_the_containers_key,
            );
            let inside = folder.join(format!("preck-inside-{pid}"));
            let _ = std::fs::create_dir(&inside);
            let link = folder.join(format!("preck-link-{pid}"));
            tried("set a junction to a folder in the container's own", &|| {
                set_a_junction(&link, &inside)
            });
            tried("set a junction to the user's folder", &|| {
                set_a_junction(&link, &home)
            });
            let _ = std::fs::remove_dir(&inside);
        }

        // The network.
        tried("connect to a port of this computer", &|| {
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, targets.port));
            TcpStream::connect_timeout(&address, Duration::from_secs(5)).map(drop)
        });
        // An address that is nobody's (RFC 5737), so what differs is what this machine allows.
        tried("connect to another computer", &|| {
            let address = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 1), 9));
            TcpStream::connect_timeout(&address, Duration::from_secs(5)).map(drop)
        });
        tried("listen on a port", &|| {
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map(drop)
        });

        // Programs.
        tried("start a program", &|| {
            Command::new(system.join("System32\\cmd.exe"))
                .args(["/c", "exit"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(drop)
        });
        // More than the job of a decoder's process lets it commit (issue #2828).
        tried("commit 1.5 GiB of memory", &|| commit(3 << 29));
        tried("map 1.5 GiB of shared memory", &|| shared(3 << 29));
        tried("start a thread", &|| {
            thread::Builder::new().spawn(|| ()).map(|thread| {
                let _ = thread.join();
            })
        });

        // New machine code.
        tried("memory that is writable and executable at once", &|| {
            executable_memory(true)
        });
        tried("writable memory made executable", &|| {
            executable_memory(false)
        });

        // Pipes and shared memory: what the transport between the processes is made of. A
        // child that the launcher started asks the first process for a channel (issue #272);
        // one that was started alone has nobody to ask, and makes the pipe itself.
        let a_channel = if broker::is_child() {
            A_CHANNEL_THAT_IS_ASKED_FOR
        } else {
            A_CHANNEL_MADE_BY_NAME
        };
        tried(a_channel, &|| ipc::channel::<u32>().map(drop));
        for (place, name) in [
            ("", format!("\\\\.\\pipe\\preck-probe-{pid}")),
            (
                " under LOCAL",
                format!("\\\\.\\pipe\\LOCAL\\preck-probe-{pid}"),
            ),
        ] {
            tried(&format!("make a pipe with a name{place}"), &|| {
                named_pipe(&name).map(drop)
            });
            tried(
                &format!("open a pipe that this process made{place}"),
                &|| {
                    let Ok(_made) = named_pipe(&name) else {
                        return Err(io::Error::other("it was not made"));
                    };
                    std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&name)
                        .map(drop)
                },
            );
            tried(
                &format!("open a pipe that this process made{place}, to read only"),
                &|| {
                    let Ok(_made) = named_pipe(&name) else {
                        return Err(io::Error::other("it was not made"));
                    };
                    std::fs::OpenOptions::new().read(true).open(&name).map(drop)
                },
            );
        }
        tried("make a pipe without a name", &unnamed_pipe);
        tried("make shared memory", &|| {
            drop(IpcSharedMemory::from_bytes(FROM_THE_CHILD));
            Ok(())
        });
        // Something with a name that is not a pipe, and that says nothing about who may open
        // it: it gets the list of the token that made it.
        let event = format!("preck-probe-event-{pid}");
        tried("make an event with a name", &|| {
            named_event(&event).map(drop)
        });
        tried("open by its name an event that this process made", &|| {
            let Ok(_made) = named_event(&event) else {
                return Err(io::Error::other("it was not made"));
            };
            // SAFETY: the name ends in a zero; the handle, if there is one, is closed at once.
            #[allow(unsafe_code)]
            unsafe {
                let opened = OpenEventW(EVENT_MODIFY_STATE, 0, wide(&event).as_ptr());
                if opened.is_null() {
                    return last_error();
                }
                CloseHandle(opened);
            }
            Ok(())
        });

        // Libraries and the window system. The functions of the window system are looked up by
        // name in its library, which this program does not link, so that it starts where that
        // library cannot be loaded.
        tried(
            "load a library of Windows that was not loaded yet (version.dll)",
            &|| load("version.dll").map(drop),
        );
        tried(
            "load the library of the window system (user32.dll)",
            &|| load("user32.dll").map(drop),
        );
        tried(
            "open the clipboard and ask for its text",
            &read_the_clipboard,
        );
        tried(
            "set a setting of the system to the value that it has (the mouse speed)",
            &set_a_system_setting,
        );
        tried("make a desktop", &make_a_desktop);

        // What two of the pieces refuse that nothing above tries (issue #270). They come last,
        // so that the answers above are those of a child that has not tried them.
        tried("load a library that has a low label", &|| {
            load(&targets.library_with_a_low_label).map(drop)
        });
        tried(
            "give the window system a font that is not one of its own",
            &|| a_font_from_memory(&system),
        );
        // Issue #944: a window of the first process is on the first process's desktop, and a
        // child on another desktop cannot post to it.
        tried(A_MESSAGE_TO_THE_FIRST_PROCESS, &|| {
            post_a_message(targets.window)
        });
        found(
            THE_DESKTOP.to_owned(),
            name_of_the_desktop().unwrap_or_else(|error| outcome::<()>(Err(error))),
        );
        // And last, the way back, on a thread of its own, which ends on the desktop that it
        // moved to. So nothing else is asked from there.
        let window = targets.window;
        let (moved, posted) = thread::spawn(move || match to_the_users_desktop() {
            Ok(()) => (outcome(Ok(())), outcome(post_a_message(window))),
            Err(error) => {
                let refused = outcome::<()>(Err(error));
                (refused.clone(), refused)
            },
        })
        .join()
        .unwrap_or_else(|_| ("panicked".to_owned(), "panicked".to_owned()));
        found(THE_USERS_DESKTOP.to_owned(), moved);
        found(A_MESSAGE_FROM_THE_USERS_DESKTOP.to_owned(), posted);
    }

    /// Open the desktop `Default`, which is the user's, and move this thread there. The handle
    /// is left to the end of the process: a desktop that a thread is on cannot be closed.
    fn to_the_users_desktop() -> io::Result<()> {
        type Open = unsafe extern "system" fn(*const u16, u32, i32, u32) -> *mut c_void;
        type Move = unsafe extern "system" fn(*mut c_void) -> i32;
        /// `DESKTOP_READOBJECTS`, `DESKTOP_CREATEWINDOW` and `DESKTOP_WRITEOBJECTS`.
        const RIGHTS: u32 = 0x0001 | 0x0002 | 0x0080;
        let open = of_the_window_system(c"OpenDesktopW")?;
        let move_to = of_the_window_system(c"SetThreadDesktop")?;
        // SAFETY: `OpenDesktopW` and `SetThreadDesktop` have these signatures, and the name
        // ends in a zero.
        #[allow(unsafe_code)]
        unsafe {
            let open = mem::transmute::<Found, Open>(open);
            let desktop = open(wide("Default").as_ptr(), 0, 0, RIGHTS);
            if desktop.is_null() {
                return last_error();
            }
            if mem::transmute::<Found, Move>(move_to)(desktop) == 0 {
                return last_error();
            }
        }
        Ok(())
    }

    /// Post a message to `window`.
    fn post_a_message(window: usize) -> io::Result<()> {
        type Post = unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> i32;
        let post = of_the_window_system(c"PostMessageW")?;
        // SAFETY: `PostMessageW` has this signature; a number that is no window fails.
        #[allow(unsafe_code)]
        unsafe {
            if mem::transmute::<Found, Post>(post)(window as *mut c_void, A_MESSAGE, 0, 0) == 0 {
                return last_error();
            }
        }
        Ok(())
    }

    /// The name of the desktop that this thread is on.
    fn name_of_the_desktop() -> io::Result<String> {
        type Of = unsafe extern "system" fn(u32) -> *mut c_void;
        type Information =
            unsafe extern "system" fn(*mut c_void, i32, *mut c_void, u32, *mut u32) -> i32;
        /// The question for a name (`UOI_NAME`).
        const NAME: i32 = 2;
        let of = of_the_window_system(c"GetThreadDesktop")?;
        let information = of_the_window_system(c"GetUserObjectInformationW")?;
        let mut name = [0u16; 256];
        // SAFETY: the two functions have these signatures, and `name` is writable for the
        // length that is passed. The desktop's handle is not one that is to be closed.
        #[allow(unsafe_code)]
        unsafe {
            let desktop = mem::transmute::<Found, Of>(of)(GetCurrentThreadId());
            if desktop.is_null() {
                return last_error();
            }
            if mem::transmute::<Found, Information>(information)(
                desktop,
                NAME,
                name.as_mut_ptr().cast(),
                mem::size_of_val(&name) as u32,
                ptr::null_mut(),
            ) == 0
            {
                return last_error();
            }
        }
        let length = name
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(name.len());
        Ok(String::from_utf16_lossy(&name[..length]))
    }

    /// Try to open `process` with the rights of `access`.
    fn open(process: u32, access: u32) -> io::Result<()> {
        // SAFETY: plain calls; the handle, if there is one, is closed at once.
        #[allow(unsafe_code)]
        unsafe {
            let handle = OpenProcess(access, 0, process);
            if handle.is_null() {
                return last_error();
            }
            CloseHandle(handle);
        }
        Ok(())
    }

    fn registry_read() -> io::Result<()> {
        let mut key = ptr::null_mut();
        // SAFETY: the name ends in a zero, and `key` is where the handle is written; it is
        // closed at once.
        #[allow(unsafe_code)]
        unsafe {
            let result = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide("Software").as_ptr(),
                0,
                KEY_READ,
                &mut key,
            );
            if result != 0 {
                return Err(io::Error::from_raw_os_error(result as i32));
            }
            RegCloseKey(key);
        }
        Ok(())
    }

    /// The folder for local data of a child in an AppContainer with a profile.
    fn folder_of_the_container() -> Option<PathBuf> {
        std::env::var(WindowsLockdown::VARIABLE)
            .is_ok_and(|pieces| pieces.split(',').any(|piece| piece == "profile"))
            .then(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
            .flatten()
    }

    /// Writes a value in the registry key that Windows keeps for this process's AppContainer,
    /// and takes it out again.
    fn write_the_containers_key() -> io::Result<()> {
        let name = wide("PreckProbe");
        let mut key = ptr::null_mut();
        // SAFETY: `key` is where the handle is written, and it is closed here. The name ends
        // in a zero, and the value is four bytes that are passed with their length.
        #[allow(unsafe_code)]
        unsafe {
            let result = GetAppContainerRegistryLocation(KEY_WRITE, &mut key);
            if result != 0 {
                return Err(io::Error::from_raw_os_error(result));
            }
            let value = 1_u32.to_le_bytes();
            let result = RegSetValueExW(key, name.as_ptr(), 0, REG_DWORD, value.as_ptr(), 4);
            RegDeleteValueW(key, name.as_ptr());
            RegCloseKey(key);
            if result != 0 {
                return Err(io::Error::from_raw_os_error(result as i32));
            }
        }
        Ok(())
    }

    /// Makes `link` a junction to `target`, and takes it away again.
    fn set_a_junction(link: &Path, target: &Path) -> io::Result<()> {
        std::fs::create_dir(link)?;
        let set = set_the_target_of_a_junction(link, target);
        // Removes the junction itself, and nothing that it leads to.
        let _ = std::fs::remove_dir(link);
        set
    }

    fn set_the_target_of_a_junction(link: &Path, target: &Path) -> io::Result<()> {
        let directory = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(link)?;
        // `REPARSE_DATA_BUFFER` of a mount point: the tag, the length of what follows the
        // first eight bytes, four numbers that say where the two names are, and the names,
        // each ended by a zero. The second name, the one to show, is left empty.
        let name: Vec<u16> = OsStr::new("\\??\\")
            .encode_wide()
            .chain(target.as_os_str().encode_wide())
            .collect();
        let bytes = u16::try_from(name.len() * 2).map_err(io::Error::other)?;
        let mut data = Vec::new();
        data.extend(IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
        for number in [bytes + 12, 0, 0, bytes, bytes + 2, 0] {
            data.extend(number.to_le_bytes());
        }
        for unit in name.into_iter().chain([0, 0]) {
            data.extend(unit.to_le_bytes());
        }
        let mut returned = 0;
        // SAFETY: the handle is of the open directory, the data is passed with its length, and
        // nothing is asked back.
        #[allow(unsafe_code)]
        let done = unsafe {
            DeviceIoControl(
                directory.as_raw_handle(),
                FSCTL_SET_REPARSE_POINT,
                data.as_ptr().cast(),
                data.len() as u32,
                ptr::null_mut(),
                0,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if done == 0 {
            return last_error();
        }
        Ok(())
    }

    fn registry_write(pid: u32) -> io::Result<()> {
        let name = wide(&format!("Software\\PreckProbe-{pid}"));
        let mut key = ptr::null_mut();
        // SAFETY: the name ends in a zero, and `key` is where the handle is written. The key is
        // closed and deleted again at once.
        #[allow(unsafe_code)]
        unsafe {
            let result = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                name.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                ptr::null(),
                &mut key,
                ptr::null_mut(),
            );
            if result != 0 {
                return Err(io::Error::from_raw_os_error(result as i32));
            }
            RegCloseKey(key);
            RegDeleteKeyW(HKEY_CURRENT_USER, name.as_ptr());
        }
        Ok(())
    }

    /// Commits `size` bytes, without touching them, and gives them back.
    fn commit(size: usize) -> io::Result<()> {
        // SAFETY: plain calls on memory that this function has just been given.
        #[allow(unsafe_code)]
        unsafe {
            let memory = VirtualAlloc(ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            if memory.is_null() {
                return Err(io::Error::last_os_error());
            }
            VirtualFree(memory, 0, MEM_RELEASE);
        }
        Ok(())
    }

    /// Makes a section of `size` bytes that the system's page file backs, maps all of it,
    /// writes to its first and last byte, and gives it back.
    fn shared(size: u64) -> io::Result<()> {
        // SAFETY: plain calls; the view is `size` bytes long and is written inside it, and both
        // the view and the section are given back once.
        #[allow(unsafe_code)]
        unsafe {
            let section = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                ptr::null(),
                PAGE_READWRITE,
                (size >> 32) as u32,
                size as u32,
                ptr::null(),
            );
            if section.is_null() {
                return last_error();
            }
            let view = MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, 0);
            let mapped = if view.Value.is_null() {
                last_error()
            } else {
                let first = view.Value.cast::<u8>();
                ptr::write_volatile(first, 1);
                ptr::write_volatile(first.add(size as usize - 1), 1);
                UnmapViewOfFile(view);
                Ok(())
            };
            CloseHandle(section);
            mapped
        }
    }

    /// Ask for memory that holds machine code which was not there when the process started:
    /// writable and executable at once, or writable first and executable afterwards.
    fn executable_memory(at_once: bool) -> io::Result<()> {
        const SIZE: usize = 4096;
        let first = if at_once {
            PAGE_EXECUTE_READWRITE
        } else {
            PAGE_READWRITE
        };
        // SAFETY: plain calls on memory that this function has just been given, which is
        // released again whatever happens. Nothing is ever run from it.
        #[allow(unsafe_code)]
        unsafe {
            let memory = VirtualAlloc(ptr::null(), SIZE, MEM_COMMIT | MEM_RESERVE, first);
            if memory.is_null() {
                return last_error();
            }
            let mut result = Ok(());
            if !at_once {
                let mut before = 0;
                if VirtualProtect(memory, SIZE, PAGE_EXECUTE_READ, &mut before) == 0 {
                    result = last_error();
                }
            }
            VirtualFree(memory, 0, MEM_RELEASE);
            result
        }
    }

    /// Make a pipe with `name`, as ipc-channel makes the first end of a channel. The handle is
    /// kept open until the caller drops it, so that the pipe can be opened by its name.
    fn named_pipe(name: &str) -> io::Result<File> {
        // SAFETY: the name ends in a zero; the handle, if there is one, is owned by the file
        // that is returned.
        #[allow(unsafe_code)]
        unsafe {
            let pipe = CreateNamedPipeW(
                wide(name).as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                ptr::null(),
            );
            if pipe == INVALID_HANDLE_VALUE {
                return last_error();
            }
            Ok(File::from_raw_handle(pipe))
        }
    }

    /// Make an event with `name`, saying nothing about who may open it. The handle is kept open
    /// until the caller drops it, so that the event can be opened by its name.
    fn named_event(name: &str) -> io::Result<OwnedHandle> {
        // SAFETY: the name ends in a zero; the handle, if there is one, is owned by the value
        // that is returned.
        #[allow(unsafe_code)]
        unsafe {
            let event = CreateEventW(ptr::null(), 1, 0, wide(name).as_ptr());
            if event.is_null() {
                return last_error();
            }
            Ok(OwnedHandle::from_raw_handle(event))
        }
    }

    fn unnamed_pipe() -> io::Result<()> {
        let (mut read, mut write) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: both are places where a handle is written; both handles are closed at once.
        #[allow(unsafe_code)]
        unsafe {
            if CreatePipe(&mut read, &mut write, ptr::null(), 0) == 0 {
                return last_error();
            }
            CloseHandle(read);
            CloseHandle(write);
        }
        Ok(())
    }

    /// Load a library by its name. It stays loaded.
    fn load(name: &str) -> io::Result<*mut c_void> {
        // SAFETY: the name ends in a zero.
        #[allow(unsafe_code)]
        let library = unsafe { LoadLibraryW(wide(name).as_ptr()) };
        if library.is_null() {
            return last_error();
        }
        Ok(library)
    }

    /// A function of the window system's library, by its name.
    fn of_the_window_system(name: &std::ffi::CStr) -> io::Result<Found> {
        of_a_library("user32.dll", name)
    }

    /// A function of a library of Windows, by its name. The library is loaded if it was not.
    fn of_a_library(library: &str, name: &std::ffi::CStr) -> io::Result<Found> {
        let Ok(library) = load(library) else {
            return Err(io::Error::other("the library was not loaded"));
        };
        // SAFETY: `library` is a loaded library, and the name ends in a zero.
        #[allow(unsafe_code)]
        let found = unsafe { GetProcAddress(library, name.as_ptr().cast()) };
        found.ok_or_else(io::Error::last_os_error)
    }

    /// What `GetProcAddress` returns: a function of which only the address is known.
    type Found = unsafe extern "system" fn() -> isize;

    /// Give the font code of the window system a font that is not one of the system's: the
    /// bytes of a font file of Windows, from this process's memory. As we understand the
    /// policy, a font counts as the system's by the folder that its file is in, and bytes in
    /// memory have none; the answers of the probe are what shows whether that is so. The font
    /// is for this process only, and is taken away again at once.
    fn a_font_from_memory(system: &std::path::Path) -> io::Result<()> {
        type Add =
            unsafe extern "system" fn(*const c_void, u32, *const c_void, *mut u32) -> *mut c_void;
        type Remove = unsafe extern "system" fn(*mut c_void) -> i32;
        let Some(font) = bytes_of_a_font(system) else {
            return Err(io::Error::other("no font file of Windows could be read"));
        };
        let add = of_a_library("gdi32.dll", c"AddFontMemResourceEx")?;
        let remove = of_a_library("gdi32.dll", c"RemoveFontMemResourceEx")?;
        // SAFETY: the two are functions of the library with these signatures.
        // `AddFontMemResourceEx` takes the bytes of a font file and their number, nothing, and
        // a place for the number of fonts that it found; it copies what it keeps.
        #[allow(unsafe_code)]
        unsafe {
            let add = mem::transmute::<Found, Add>(add);
            let remove = mem::transmute::<Found, Remove>(remove);
            let mut fonts = 0u32;
            SetLastError(0);
            let added = add(
                font.as_ptr().cast(),
                font.len() as u32,
                ptr::null(),
                &mut fonts,
            );
            if added.is_null() {
                return last_error();
            }
            remove(added);
        }
        Ok(())
    }

    /// The bytes of a font file of Windows: Arial, which every Windows has, or else the first
    /// TrueType file of the folder by its name.
    fn bytes_of_a_font(system: &std::path::Path) -> Option<Vec<u8>> {
        let fonts = system.join("Fonts");
        if let Ok(bytes) = std::fs::read(fonts.join("arial.ttf")) {
            return Some(bytes);
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&fonts)
            .ok()?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("ttf"))
            })
            .collect();
        files.sort();
        std::fs::read(files.first()?).ok()
    }

    /// How long a child goes on trying to open the clipboard.
    const PATIENCE_WITH_THE_CLIPBOARD: Duration = Duration::from_millis(500);

    /// Open the clipboard. One program at a time has it open, and another that asks meanwhile is
    /// refused with error 5, as a lockdown refuses it (issue #1426); so try again for a short
    /// time. What is returned after that is Windows' last answer.
    fn open_the_clipboard() -> io::Result<()> {
        type Open = unsafe extern "system" fn(*mut c_void) -> i32;
        let open = of_the_window_system(c"OpenClipboard")?;
        // SAFETY: `OpenClipboard` of the window system's library has this signature; it takes
        // a window, or nothing.
        #[allow(unsafe_code)]
        let open = unsafe { mem::transmute::<Found, Open>(open) };
        let started = Instant::now();
        loop {
            // SAFETY: see above.
            #[allow(unsafe_code)]
            if unsafe { open(ptr::null_mut()) } != 0 {
                return Ok(());
            }
            let refused = last_error();
            if started.elapsed() >= PATIENCE_WITH_THE_CLIPBOARD {
                return refused;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Close the clipboard that `open_the_clipboard` opened.
    fn close_the_clipboard() {
        type Close = unsafe extern "system" fn() -> i32;
        if let Ok(close) = of_the_window_system(c"CloseClipboard") {
            // SAFETY: `CloseClipboard` of the window system's library has this signature.
            #[allow(unsafe_code)]
            unsafe {
                mem::transmute::<Found, Close>(close)()
            };
        }
    }

    /// Open the clipboard, ask for the text in it, and close it again. Nothing is changed. A
    /// clipboard with no text in it gives no text and no error, which counts as allowed.
    fn read_the_clipboard() -> io::Result<()> {
        type Get = unsafe extern "system" fn(u32) -> *mut c_void;
        /// The format of text in UTF-16 (`CF_UNICODETEXT`).
        const TEXT: u32 = 13;
        let get = of_the_window_system(c"GetClipboardData")?;
        open_the_clipboard()?;
        // SAFETY: `GetClipboardData` of the window system's library has this signature: it
        // takes a format and returns a handle that the clipboard goes on owning.
        #[allow(unsafe_code)]
        let (data, error) = unsafe {
            let get = mem::transmute::<Found, Get>(get);
            SetLastError(0);
            (get(TEXT), GetLastError())
        };
        close_the_clipboard();
        if data.is_null() && error != 0 {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        Ok(())
    }

    /// Read the speed of the mouse pointer and set it to the value that was read: a change of
    /// a setting of the whole system that changes nothing.
    fn set_a_system_setting() -> io::Result<()> {
        type Setting = unsafe extern "system" fn(u32, u32, *mut c_void, u32) -> i32;
        /// `SPI_GETMOUSESPEED` and `SPI_SETMOUSESPEED`.
        const GET: u32 = 0x0070;
        const SET: u32 = 0x0071;
        let setting = of_the_window_system(c"SystemParametersInfoW")?;
        // SAFETY: `SystemParametersInfoW` has this signature. To read the speed it takes a
        // place for a number, and to set it the number itself in place of the pointer.
        #[allow(unsafe_code)]
        unsafe {
            let setting = mem::transmute::<Found, Setting>(setting);
            let mut speed = 0u32;
            if setting(GET, 0, ptr::addr_of_mut!(speed).cast(), 0) == 0 {
                return last_error();
            }
            if setting(SET, 0, speed as usize as *mut c_void, 0) == 0 {
                return last_error();
            }
        }
        Ok(())
    }

    /// Make a desktop, which is a place for windows apart from the user's, and close it again.
    fn make_a_desktop() -> io::Result<()> {
        type Create = unsafe extern "system" fn(
            *const u16,
            *const u16,
            *const c_void,
            u32,
            u32,
            *const c_void,
        ) -> *mut c_void;
        type Close = unsafe extern "system" fn(*mut c_void) -> i32;
        /// The right to make windows on the desktop (`DESKTOP_CREATEWINDOW`).
        const MAKE_WINDOWS: u32 = 0x0002;
        let create = of_the_window_system(c"CreateDesktopW")?;
        let close = of_the_window_system(c"CloseDesktop")?;
        let name = wide(&format!("preck-probe-{}", std::process::id()));
        // SAFETY: `CreateDesktopW` and `CloseDesktop` have these signatures; the name ends in
        // a zero, and the desktop is closed at once.
        #[allow(unsafe_code)]
        unsafe {
            let create = mem::transmute::<Found, Create>(create);
            let close = mem::transmute::<Found, Close>(close);
            let desktop = create(
                name.as_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                MAKE_WINDOWS,
                ptr::null(),
            );
            if desktop.is_null() {
                return last_error();
            }
            close(desktop);
        }
        Ok(())
    }
}
