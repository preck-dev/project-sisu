// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The probe of the Windows lockdown (issue #96, `docs/design/process-lockdown-windows.md`).
//!
//! For each piece of [`WindowsLockdown`], and for the combinations that the design is about, a
//! real child is started under it, twice: through the hook alone, and by the launcher as a
//! content process is. The child tries what a lockdown is to refuse and says what Windows
//! answered. Every answer is printed, one to a line that begins `probe|`, so that the design
//! document can be filled in from the log of a run; what the design relies on is also required.
//!
//! Since issue #270 one of the children is started as `--sandbox` starts a content process, by
//! a launcher that was told nothing about the lockdown. The test requires of it what it
//! requires of the shape of the design, and the policies, each with another answer under the
//! plainest piece.
//!
//! Since issue #272 a child that the launcher started asks the first process for every channel
//! that it makes. The test requires that such a child has a channel under the tokens under
//! which the same child, started alone, is refused one; that it made none itself; and that it
//! had made none at all when step 2 of the start was done.
//!
//! Everything that is not as required is printed on a line that begins `probe-requirement|`,
//! with what it is about, and the test fails at the end if there is such a line.

#![cfg(windows)]

#[path = "../test-support/probe.rs"]
mod launch_probe;
#[path = "../test-support/windows_handle_list.rs"]
mod windows_handle_list;
#[path = "../test-support/windows_handles.rs"]
mod windows_handles;
#[path = "../test-support/windows_lockdown_probe.rs"]
mod windows_lockdown_probe;

use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::ipc::{self, IpcReceiver, IpcSharedMemory};
use preck_process::{
    ChildKind, ChildProcess, Confinement, Inherited, Launcher, Lockdown, SystemDecoderLockdown,
    WindowsLockdown, lockdown_for_this_system, set_child_environment,
};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, OpenClipboard};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, MSGFLT_ALLOW, WS_OVERLAPPED,
};

use crate::windows_handle_list::not_on_the_list;
use crate::windows_lockdown_probe::{
    A_CHANNEL_MADE_BY_NAME, A_CHANNEL_THAT_IS_ASKED_FOR, A_MESSAGE,
    A_MESSAGE_FROM_THE_USERS_DESKTOP, A_MESSAGE_TO_THE_FIRST_PROCESS, A_TOKEN, Answer,
    CHANNELS_ASKED_FOR, CHANNELS_AT_STEP_TWO, CHANNELS_MADE_ITSELF, CHANNELS_TIMED, DONE,
    ENTERED_AS_THE_ENGINE_DOES, FROM_THE_CHILD, FROM_THE_FIRST_PROCESS, FromChild, HEARD, HOLD,
    NO_CHANNELS, NO_TOKEN, Probe, Report, STEP_TWO_WITHOUT_THE_STARTING_TOKEN, THE_DESKTOP,
    THE_FOLDER_OF_THE_CONTAINER, THE_PRIVILEGES_OF_THE_STARTING_TOKEN, THE_TOKEN_AT_STEP_TWO,
    THE_TOKEN_AT_THE_BEGINNING, THE_TOKEN_IS_PUT_BACK, THE_TOKEN_IS_TAKEN_OFF, Targets, WAITING,
    many_bytes,
};

const CHILD: &str = env!("CARGO_BIN_EXE_preck-process-windows-lockdown-child");

/// How long the probe waits for a child to say something.
const PATIENCE: Duration = Duration::from_secs(60);

/// The shape that the design proposes for a content process that still holds SpiderMonkey,
/// which writes machine code as it runs.
const WITH_AN_ENGINE_THAT_WRITES_CODE: &str =
    "lockdown,untrusted,job,job-ui,policies,no-child,strict-handles,desktop";

/// The shape for a content process that holds no SpiderMonkey: the same with the ban on new
/// machine code, without the window system's kernel half, and with the system's fonts only.
const WITHOUT_ONE: &str = concat!(
    "lockdown,untrusted,job,job-ui,policies,no-new-code,no-win32k,system-fonts,no-child,",
    "strict-handles,desktop"
);

/// What a child under `job` says of the innermost job that it is in: the two limits of
/// `put_in_a_job` (`0x8`, a number of processes, and `0x400`, no dialogue when it crashes), and
/// the number. Only a job of the child's own says this: the job that the launcher puts every
/// child in (issue #87) has no such number, or there could be no second child.
const THE_LIMITS_OF_ITS_OWN_JOB: &str = "0x408, processes at most: 1";

/// What a child under `job-ui` says of that job's limits on the window system: all eight.
const EVERY_LIMIT_ON_THE_WINDOW_SYSTEM: &str = "0xff";

/// The names of those two answers.
const LIMITS: &str = "about: limits of the innermost job";
const LIMITS_ON_THE_WINDOW_SYSTEM: &str = "about: limits of the innermost job on the window system";

/// Not a description: the child is started as `--sandbox` starts a content process, with the
/// lockdown that the crate chooses when nobody names one (`lockdown_for_this_system`, which a
/// launcher takes by itself). The test does not say which pieces that is; it requires what
/// the shape of the design refuses, and the policies of the pieces.
const AS_SANDBOX: &str = "--sandbox";

/// The lockdown of a media process with Windows' decoder (issue #2828), as the first process will
/// give it to the launcher. The child takes the lockdown that the crate chooses, as the engine's
/// does.
const FOR_THE_DECODER: &str = "Windows' decoder";

/// The ways in which a child uses a handle that is not one (issue #270): the word that the
/// child is told, the way in words, and whether Windows ends a child that does it under
/// strict handle checks. On the runner's Windows it ends one that asks about such a handle or
/// waits for it, and not one that closes it: closing fails with error 6 with the piece and
/// without it (section 5.10 of the design). The two that do not end the child are run and
/// printed, as a record, and nothing is required of them.
const USES_OF_NO_HANDLE: [(&str, &str, bool); 4] = [
    ("close", "close a handle that never was one", false),
    ("close-again", "close a handle a second time", false),
    ("ask", "ask Windows about a handle that is not one", true),
    ("wait", "wait for a handle that is not one", true),
];

/// What is tried: each token by itself, then each other piece on the plainest token, so that a
/// difference in the answers is that piece's doing, then the two shapes of the design, and
/// last what `--sandbox` is.
const DESCRIPTIONS: [&str; 23] = [
    "low",
    "restricted",
    "restricted,untrusted",
    "lockdown",
    "lockdown,untrusted",
    "appcontainer",
    "lpac",
    "appcontainer,profile",
    "lpac,profile",
    "low,untrusted",
    "low,job",
    "low,job,job-ui",
    "low,policies",
    "low,no-new-code",
    "low,no-win32k",
    "low,microsoft-only",
    "low,system-fonts",
    "low,no-child",
    "low,strict-handles",
    "low,desktop",
    WITH_AN_ENGINE_THAT_WRITES_CODE,
    WITHOUT_ONE,
    AS_SANDBOX,
];

/// Not a description either (issue #271): the `lockdown` token, started by the launcher, and
/// the child is told to do step 2 of the start without the starting token on its thread.
const WITHOUT_THE_STARTING_TOKEN: &str = "lockdown, step 2 without the starting token";

/// The answer that says that a child cannot make a channel itself: `ipc-channel` makes a pipe
/// with a name and opens it by that name, and Windows refuses, with "access is denied" as
/// `ipc-channel` passes it on. A child that was started alone gives it; one that the launcher
/// started asks the first process for its channels (issue #272).
const NO_CHANNEL: &str = "refused (error 0x80070005)";

/// The descriptions under which a child that is started alone cannot make a channel, and under
/// which a child that the launcher started is required to have one all the same (issue #272):
/// every token but the plainest one, with and without the lowest level, and the two shapes of
/// the design.
const A_CHANNEL_IS_REFUSED_ALONE: [&str; 7] = [
    "restricted",
    "restricted,untrusted",
    "lockdown",
    "lockdown,untrusted",
    "low,untrusted",
    WITH_AN_ENGINE_THAT_WRITES_CODE,
    WITHOUT_ONE,
];

/// The lockdown that a description names; for [`AS_SANDBOX`], the one that the crate chooses.
fn lockdown_of(description: &str) -> Arc<dyn Lockdown> {
    if description == AS_SANDBOX {
        lockdown_for_this_system().expect("Windows has a lockdown")
    } else if description == FOR_THE_DECODER {
        Arc::new(SystemDecoderLockdown::new())
    } else if description == WITHOUT_THE_STARTING_TOKEN {
        Arc::new(StepTwoWithoutTheStartingToken(
            WindowsLockdown::from_description("lockdown").expect("a known description"),
        ))
    } else {
        Arc::new(WindowsLockdown::from_description(description).expect("a known description"))
    }
}

/// The `lockdown` token, with one thing more: the child is told, through its environment, to
/// take the starting token off its thread before step 2 of the start and to put it back for
/// `enter` (issue #271; the child's side is in `test-support/windows_lockdown_child.rs`). The
/// first process does to the child what the lockdown does.
struct StepTwoWithoutTheStartingToken(WindowsLockdown);

impl Lockdown for StepTwoWithoutTheStartingToken {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        self.0.prepare(kind, command)?;
        command.env(STEP_TWO_WITHOUT_THE_STARTING_TOKEN, "1");
        Ok(())
    }

    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> io::Result<ChildProcess> {
        self.0.start(kind, command, inherited)
    }

    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()> {
        self.0.adopt(kind, child)
    }
}

/// The findings of one child: a name and an outcome for each thing.
type Findings = Vec<(String, String)>;

fn finding<'a>(findings: &'a Findings, name: &str) -> Option<&'a str> {
    findings
        .iter()
        .find(|(known, _)| known == name)
        .map(|(_, outcome)| outcome.as_str())
}

/// What the children try things on: another program of the user, a file of the user, and a port
/// on which this process listens.
struct Stage {
    bystander: Child,
    file: tempfile::NamedTempFile,
    listener: TcpListener,
    /// A folder that every AppContainer may read and run programs from, with a copy of the
    /// child in it; and what `icacls` said when it was asked to allow that.
    folder: tempfile::TempDir,
    allowed: String,
    /// Whether text was put in the clipboard, for a child to ask for.
    clipboard: String,
    /// A window of this process, for a child to post a message to (issue #944).
    window: usize,
    /// What `icacls` said when it was asked to give the copy of a library of Windows in that
    /// folder a low label; `yes` if it did.
    labelled: String,
}

impl Stage {
    fn new() -> Stage {
        let bystander = Command::new(CHILD)
            .arg("--bystander")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("another program of the user starts");
        // In the user's own folder for temporary files, which the user's programs can read.
        let mut file = tempfile::NamedTempFile::new().expect("a file of the user");
        file.write_all(b"a file of the user")
            .expect("the file can be written");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port to listen on");
        let window = a_window_of_this_process();
        // The two identifiers are "all application packages" and "all restricted application
        // packages"; the second is the one that a less privileged AppContainer has. The copy
        // is made after the folder is opened to them, so that it inherits the two entries.
        let folder = tempfile::tempdir().expect("a folder of the user");
        let allowed = match Command::new("icacls")
            .arg(folder.path())
            .args([
                "/grant",
                "*S-1-15-2-1:(OI)(CI)(RX)",
                "*S-1-15-2-2:(OI)(CI)(RX)",
                "/Q",
            ])
            .output()
        {
            Ok(output) if output.status.success() => "yes".to_owned(),
            Ok(output) => format!(
                "no: icacls ended with {}: {} {}",
                output.status,
                String::from_utf8_lossy(&output.stdout).trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(error) => format!("no: icacls could not be run: {error}"),
        };
        let clipboard = text_in_the_clipboard();
        let mut stage = Stage {
            bystander,
            file,
            listener,
            window,
            folder,
            allowed,
            clipboard,
            labelled: String::new(),
        };
        std::fs::copy(CHILD, stage.copy_of_the_child()).expect("the child can be copied");
        stage.labelled = stage.a_library_with_a_low_label();
        stage
    }

    fn copy_of_the_child(&self) -> String {
        self.folder
            .path()
            .join("preck-process-windows-lockdown-child.exe")
            .display()
            .to_string()
    }

    /// Where the library with a low label is, whether or not it could be made.
    fn library(&self) -> String {
        self.folder
            .path()
            .join("preck-probe-low-label.dll")
            .display()
            .to_string()
    }

    /// Copy a small library of Windows into the folder and give the copy a low label, which is
    /// what a file has that a process at low integrity wrote. The policy "no images with a low
    /// label" is about such files. The answer is `yes`, or what went wrong.
    fn a_library_with_a_low_label(&self) -> String {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()));
        if let Err(error) = std::fs::copy(system.join("System32\\version.dll"), self.library()) {
            return format!("no: the library could not be copied: {error}");
        }
        match Command::new("icacls")
            .arg(self.library())
            .args(["/setintegritylevel", "L", "/Q"])
            .output()
        {
            Ok(output) if output.status.success() => "yes".to_owned(),
            Ok(output) => format!(
                "no: icacls ended with {}: {} {}",
                output.status,
                String::from_utf8_lossy(&output.stdout).trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(error) => format!("no: icacls could not be run: {error}"),
        }
    }

    fn targets(&self, sibling: u32) -> Targets {
        Targets {
            first_process: std::process::id(),
            bystander: self.bystander.id(),
            sibling,
            file_of_the_user: self.file.path().display().to_string(),
            port: self.listener.local_addr().expect("the port").port(),
            library_with_a_low_label: self.library(),
            home: std::env::var("USERPROFILE").expect("the user's own folder"),
            window: self.window,
        }
    }
}

/// A window of this process, on the desktop that this process is on, which takes the message
/// of [`A_MESSAGE`] from a process at a lower integrity level as well: so that what keeps a
/// child from posting it is the desktop or the job, and not the level. It is never taken away,
/// and no message is read; a posted message waits in the queue.
fn a_window_of_this_process() -> usize {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    // SAFETY: the class's name ends in a zero; every other pointer may be null.
    #[allow(unsafe_code)]
    unsafe {
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        assert!(!window.is_null(), "{}", io::Error::last_os_error());
        assert_ne!(
            ChangeWindowMessageFilterEx(window, A_MESSAGE, MSGFLT_ALLOW, std::ptr::null_mut()),
            0,
            "{}",
            io::Error::last_os_error()
        );
        window as usize
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = self.bystander.kill();
        let _ = self.bystander.wait();
    }
}

/// Put a word into the clipboard, for a child to ask for, and say whether that was done. Without
/// text there, a child that may read the clipboard and one that may not both get nothing, with
/// different error codes.
///
/// This is done only on a runner of the automated checks, which says in its environment that it
/// is one. On a person's own machine the clipboard is theirs, and a test does not write over it.
fn text_in_the_clipboard() -> String {
    if std::env::var_os("GITHUB_ACTIONS").is_none() {
        return "no: this is no runner of the automated checks, so the clipboard is left alone"
            .to_owned();
    }
    // `clip` is a program of Windows that puts what it reads into the clipboard.
    let mut clip = match Command::new("clip")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(clip) => clip,
        Err(error) => return format!("no: clip could not be run: {error}"),
    };
    let written = clip
        .stdin
        .take()
        .expect("clip has a standard input")
        .write_all(b"preck-probe");
    match (written, clip.wait()) {
        (Ok(()), Ok(status)) if status.success() => "yes".to_owned(),
        (written, status) => format!("no: {written:?}, {status:?}"),
    }
}

/// Start the probe's child through the hook alone, by the three calls that the launcher makes
/// in the first process. The child inherits `inherit` and nothing else.
fn start_alone(
    lockdown: &dyn Lockdown,
    program: &str,
    arguments: &[String],
    inherit: &[RawHandle],
) -> io::Result<ChildProcess> {
    let mut command = Command::new(program);
    command.args(arguments);
    set_child_environment(&mut command, Confinement::LockedDown);
    lockdown.prepare(ChildKind::Content, &mut command)?;
    let mut child = lockdown.start(
        ChildKind::Content,
        &mut command,
        &Inherited::new(inherit.to_vec()),
    )?;
    if let Err(error) = lockdown.adopt(ChildKind::Content, &child) {
        child.kill();
        return Err(error);
    }
    Ok(child)
}

/// The findings of a child that was started through the hook alone, with another child under
/// the same pieces beside it. The child, which is `program`, writes them to a pipe that it
/// inherits, each as soon as it is known; what a child wrote before it was ended is kept.
fn alone(description: &str, stage: &Stage, program: &str) -> Findings {
    let lockdown = lockdown_of(description);
    let mut sibling = start_alone(
        &*lockdown,
        program,
        &["--sleep-under-the-lockdown".to_owned()],
        &[],
    )
    .ok();
    let targets = stage.targets(sibling.as_ref().map_or(0, ChildProcess::pid));
    let findings = said_by_a_child_alone(
        &*lockdown,
        program,
        "--alone",
        &[
            format!("{:x}", targets.first_process),
            format!("{:x}", targets.bystander),
            format!("{:x}", targets.sibling),
            format!("{:x}", targets.port),
            targets.file_of_the_user.clone(),
            targets.library_with_a_low_label.clone(),
            targets.home.clone(),
            format!("{:x}", targets.window),
        ],
        &[],
    );
    if let Some(sibling) = &mut sibling {
        sibling.kill();
    }
    findings
}

/// The findings of a child that was started through the hook alone, to use a handle that is
/// not one in the way that `which` names (issue #270). Strict handle checks end a process
/// that does that, so it is a child of its own, which tries nothing else.
fn with_a_handle_that_is_not_one(description: &str, which: &str) -> Findings {
    said_by_a_child_alone(
        &*lockdown_of(description),
        CHILD,
        "--a-handle-that-is-not-one",
        &[which.to_owned()],
        &[],
    )
}

/// Start `program` through the hook alone, with `mode`, the number of a pipe that it inherits,
/// and `more` as its arguments, and read what it writes to the pipe, a finding to a line, up
/// to the line that says that it is done; then how it ended. What a child wrote before it
/// ended, or was ended, is kept.
fn said_by_a_child_alone(
    lockdown: &dyn Lockdown,
    program: &str,
    mode: &str,
    more: &[String],
    also: &[RawHandle],
) -> Findings {
    let (reader, writer) = io::pipe().expect("a pipe");
    let writer = OwnedHandle::from(writer);
    // SAFETY: a plain call on a handle that this function owns.
    #[allow(unsafe_code)]
    let inheritable = unsafe {
        SetHandleInformation(
            writer.as_raw_handle(),
            HANDLE_FLAG_INHERIT,
            HANDLE_FLAG_INHERIT,
        )
    };
    assert_ne!(inheritable, 0, "the pipe can be made inheritable");

    let mut arguments = vec![
        mode.to_owned(),
        format!("{:x}", writer.as_raw_handle() as usize),
    ];
    arguments.extend_from_slice(more);
    let mut inherit = vec![writer.as_raw_handle()];
    inherit.extend_from_slice(also);
    let started = start_alone(lockdown, program, &arguments, &inherit);
    // The child has its own handle to the writing end, or there is no child.
    drop(writer);

    let mut findings = Findings::new();
    match started {
        Err(error) => findings.push(("start".to_owned(), format!("failed: {error}"))),
        Ok(mut child) => {
            findings.push(("start".to_owned(), "works".to_owned()));
            // The lines come one by one. The sending end is dropped after the last line, or
            // when the pipe closes because the child is gone.
            let (sender, lines) = mpsc::channel();
            thread::spawn(move || {
                for line in BufReader::new(reader).lines() {
                    match line {
                        Ok(line) if line != DONE => {
                            if sender.send(line).is_err() {
                                break;
                            }
                        },
                        _ => break,
                    }
                }
            });
            let deadline = Instant::now() + PATIENCE;
            let in_time = loop {
                match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(line) => {
                        let (name, outcome) = line.split_once('\t').unwrap_or((&line, ""));
                        findings.push((name.to_owned(), outcome.to_owned()));
                    },
                    Err(mpsc::RecvTimeoutError::Disconnected) => break true,
                    Err(mpsc::RecvTimeoutError::Timeout) => break false,
                }
            };
            findings.push((
                "the child ended".to_owned(),
                how_it_ended(&mut child, in_time),
            ));
        },
    }
    findings
}

/// How a child ended that has said everything, or that is `in_time` no longer.
fn how_it_ended(child: &mut ChildProcess, in_time: bool) -> String {
    if !in_time {
        child.kill();
        return format!("it was ended after {PATIENCE:?} without having finished");
    }
    match child.wait() {
        Some(status) if status.success() => "with code 0".to_owned(),
        Some(status) => format!("with {status}"),
        None => "and how cannot be read".to_owned(),
    }
}

/// Whether a program of Windows itself starts under the pieces, and how it ends: the command
/// interpreter, told to do nothing. It is in a folder that every AppContainer may read, and it
/// knows nothing of the lockdown, so nothing is put on from inside.
fn a_program_of_windows(description: &str) -> Findings {
    let lockdown = lockdown_of(description);
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()));
    let program = system.join("System32\\cmd.exe").display().to_string();
    let mut findings = Findings::new();
    match start_alone(
        &*lockdown,
        &program,
        &["/c".to_owned(), "exit".to_owned()],
        &[],
    ) {
        Err(error) => add(&mut findings, "start", format!("failed: {error}")),
        Ok(mut child) => {
            add(&mut findings, "start", "works".to_owned());
            let deadline = Instant::now() + PATIENCE;
            while child.exit_status().is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(50));
            }
            let in_time = child.exit_status().is_some();
            add(
                &mut findings,
                "the child ended",
                how_it_ended(&mut child, in_time),
            );
        },
    }
    findings
}

/// The findings of a child that the launcher started under the pieces, as it starts a content
/// process, and what came of passing handles both ways. The child is `program`.
fn through_the_launcher(description: &str, stage: &Stage, program: &str) -> Findings {
    through_the_launcher_beside(description, stage, program, 0)
}

/// The same, with the number of another child for the probe to try to open.
fn through_the_launcher_beside(
    description: &str,
    stage: &Stage,
    program: &str,
    sibling: u32,
) -> Findings {
    through_the_launcher_as(ChildKind::Content, description, stage, program, sibling)
}

/// The same, for a child of `kind`.
fn through_the_launcher_as(
    kind: ChildKind,
    description: &str,
    stage: &Stage,
    program: &str,
    sibling: u32,
) -> Findings {
    // As `--sandbox`, the launcher is told nothing about the lockdown and takes the one that
    // the crate chooses, as the engine's launcher does.
    let launcher = if description == AS_SANDBOX {
        Launcher::new()
    } else {
        Launcher::new().lockdown(Some(lockdown_of(description)))
    };
    let (report, reports) = ipc::channel::<Report>().expect("a channel");
    let (answer, answers) = ipc::channel::<Answer>().expect("a channel");
    let probe = Probe {
        targets: stage.targets(sibling),
        report,
        answers,
    };

    let mut findings = Findings::new();
    let started = launcher
        .program(Some(PathBuf::from(program)))
        .start_timeout(Duration::from_secs(20))
        .spawn(kind, Confinement::LockedDown, probe);
    let mut child = match started {
        Ok(child) => child,
        Err(error) => {
            add(
                &mut findings,
                "the launcher starts the child",
                format!("no: {error}"),
            );
            return findings;
        },
    };
    add(
        &mut findings,
        "the launcher starts the child",
        "yes".to_owned(),
    );
    for (name, answer) in WindowsLockdown::about_child(&child) {
        add(&mut findings, &format!("from outside: {name}"), answer);
    }

    // To the child: shared memory, bytes that need a channel of their own, and a receiving end
    // with a message waiting in it. The child takes them after it has reported its findings.
    let (waiting_sender, waiting) = ipc::channel::<String>().expect("a channel");
    waiting_sender
        .send(WAITING.to_owned())
        .expect("a message can wait in a channel");
    if let Err(error) = answer.send(Answer {
        memory: IpcSharedMemory::from_bytes(FROM_THE_FIRST_PROCESS),
        bytes: many_bytes(),
        waiting,
    }) {
        add(
            &mut findings,
            "handles from the first process to the child",
            format!("could not be sent: {error:?}"),
        );
    }

    let mut finished = false;
    while !finished {
        match next(&reports) {
            Err(why) => {
                add(
                    &mut findings,
                    "the child's reports",
                    format!("stopped: {why}"),
                );
                finished = true;
            },
            Ok(Report::Findings(from_child)) => {
                for (name, outcome) in from_child {
                    add(&mut findings, &name, outcome);
                }
            },
            Ok(Report::Received(outcome)) => {
                add(
                    &mut findings,
                    "handles from the first process to the child",
                    outcome,
                );
            },
            Ok(Report::Sent(None)) => {
                add(
                    &mut findings,
                    "handles from the child to the first process",
                    "none: the child could not make them".to_owned(),
                );
            },
            Ok(Report::Sent(Some(FromChild {
                sender,
                memory,
                bytes,
            }))) => {
                let outcome = if &*memory != FROM_THE_CHILD {
                    "the shared memory holds something else".to_owned()
                } else if bytes != many_bytes() {
                    "the bytes are not the ones that were sent".to_owned()
                } else if let Err(error) = sender.send(HEARD.to_owned()) {
                    format!("the child's channel does not work: {error:?}")
                } else {
                    "ok".to_owned()
                };
                add(
                    &mut findings,
                    "handles from the child to the first process",
                    outcome,
                );
            },
            Ok(Report::Heard(text)) => {
                let outcome = if text == HEARD { "ok".to_owned() } else { text };
                add(
                    &mut findings,
                    "the child hears on a channel that it made",
                    outcome,
                );
            },
            Ok(Report::Channels {
                made_itself,
                asked_for,
                microseconds_each,
            }) => {
                add(&mut findings, CHANNELS_MADE_ITSELF, made_itself.to_string());
                add(&mut findings, CHANNELS_ASKED_FOR, asked_for.to_string());
                // What a channel costs is on a line of its own kind: it differs from run to
                // run, and nothing is required of it.
                println!(
                    "probe-time|launcher|{description}|a channel that the child asks the first \
                     process for, in microseconds (the mean of {CHANNELS_TIMED})|{}",
                    match microseconds_each {
                        0 => "not measured".to_owned(),
                        microseconds => microseconds.to_string(),
                    }
                );
                finished = true;
            },
        }
    }
    // A child that has reported everything ends by itself. One that has not is ended.
    thread::sleep(Duration::from_millis(200));
    if child.exit_status().is_none() {
        child.kill();
    }
    findings
}

fn add(findings: &mut Findings, name: &str, outcome: String) {
    findings.push((name.to_owned(), outcome));
}

fn next(reports: &IpcReceiver<Report>) -> Result<Report, String> {
    reports
        .try_recv_timeout(PATIENCE)
        .map_err(|error| format!("{error:?}"))
}

fn print(how: &str, description: &str, findings: &Findings) {
    for (name, outcome) in findings {
        println!("probe|{how}|{description}|{name}|{outcome}");
    }
}

/// What is not as required, in words: a line for each answer that is another, which begins
/// with what the requirement is about.
struct NotAsRequired {
    about: &'static str,
    lines: Vec<String>,
}

impl NotAsRequired {
    fn about(about: &'static str) -> NotAsRequired {
        NotAsRequired {
            about,
            lines: Vec::new(),
        }
    }

    /// Require `expected` of the finding `name` of the child that was started `how` under
    /// `description`.
    fn require(
        &mut self,
        findings: &Findings,
        how: &str,
        description: &str,
        name: &str,
        expected: &str,
    ) {
        let answer = finding(findings, name);
        if answer != Some(expected) {
            self.lines.push(format!(
                "{}|{name}|{how}, under `{description}`, the answer is {answer:?} and not \
                 {expected:?}",
                self.about
            ));
        }
    }

    /// Require that the finding `name` is there and is not `unwanted`.
    fn require_another_than(
        &mut self,
        findings: &Findings,
        how: &str,
        description: &str,
        name: &str,
        unwanted: &str,
    ) {
        let answer = finding(findings, name);
        if answer.is_none() || answer == Some(unwanted) {
            self.lines.push(format!(
                "{}|{name}|{how}, under `{description}`, the answer is {answer:?}",
                self.about
            ));
        }
    }
}

/// How long the first process takes to make a channel itself, in microseconds, as the mean of
/// as many as a child is timed with: what a child's request is to be compared with.
fn microseconds_for_a_channel_of_this_process() -> u128 {
    let started = Instant::now();
    let made: Vec<_> = (0..CHANNELS_TIMED)
        .map(|_| ipc::channel::<u32>().expect("a channel"))
        .collect();
    let each = started.elapsed().as_micros() / u128::from(CHANNELS_TIMED);
    drop(made);
    each
}

/// The probe. It prints what every child found, and requires what the design relies on.
#[test]
fn what_a_child_can_still_do_under_each_piece() {
    let stage = Stage::new();
    print(
        "the first process",
        "",
        &WindowsLockdown::about_this_process(),
    );

    println!(
        "probe|the first process||a folder that every AppContainer may read|{}",
        stage.allowed
    );
    println!(
        "probe|the first process||text was put in the clipboard|{}",
        stage.clipboard
    );
    println!(
        "probe|the first process||a library was given a low label|{}",
        stage.labelled
    );
    println!(
        "probe|the first process||the pieces that are turned on|{}",
        WindowsLockdown::TURNED_ON
    );

    let mut all = Vec::new();
    for description in DESCRIPTIONS {
        let by_itself = alone(description, &stage, CHILD);
        print("alone", description, &by_itself);
        let launched = through_the_launcher(description, &stage, CHILD);
        print("launcher", description, &launched);
        // Why a child in an AppContainer does or does not start: the same with a program of
        // Windows, and with the child in a folder that every AppContainer may read.
        if description.contains("appcontainer") || description.contains("lpac") {
            let copy = stage.copy_of_the_child();
            print(
                "alone, a program of Windows",
                description,
                &a_program_of_windows(description),
            );
            print(
                "alone, from the folder",
                description,
                &alone(description, &stage, &copy),
            );
            print(
                "launcher, from the folder",
                description,
                &through_the_launcher(description, &stage, &copy),
            );
        }
        all.push((description, by_itself, launched));
    }

    // A handle that is not one, used in each of four ways, each in a child of its own under
    // each of three: the plainest piece, that piece with strict handle checks, and what
    // `--sandbox` is.
    let mut handle_users = Vec::new();
    for (which, what, _) in USES_OF_NO_HANDLE {
        for description in ["low", "low,strict-handles", AS_SANDBOX] {
            let findings = with_a_handle_that_is_not_one(description, which);
            print(&format!("alone, only to {what}"), description, &findings);
            handle_users.push((which, description, findings));
        }
    }

    println!(
        "probe-time|the first process||a channel that the first process makes itself, in \
         microseconds (the mean of {CHANNELS_TIMED})|{}",
        microseconds_for_a_channel_of_this_process()
    );

    // The start (issue #271): a child under the `lockdown` token that does step 2 of the start
    // without the starting token on its thread. It is started by the launcher only: started
    // alone, a child has no such step.
    let without_the_token = through_the_launcher(WITHOUT_THE_STARTING_TOKEN, &stage, CHILD);
    print("launcher", WITHOUT_THE_STARTING_TOKEN, &without_the_token);

    // Everything is looked at first and required last, so that every line is in the log
    // whatever the requirements make of the run.
    let mut wrong = not_as_required_as_sandbox(&all, &handle_users);
    wrong.extend(not_as_required_of_the_start(&all, &without_the_token));
    wrong.extend(not_as_required_of_the_channels(&all, &without_the_token));
    wrong.extend(not_as_required_of_the_pieces_and_the_shapes(&all));
    wrong.extend(not_as_required_of_the_desktop_and_the_privileges(
        &all,
        &without_the_token,
    ));
    wrong.extend(not_as_required_of_a_held_clipboard(stage.window));
    for line in &wrong {
        println!("probe-requirement|{line}");
    }
    assert!(
        wrong.is_empty(),
        "{} answers are not as required: {wrong:#?}",
        wrong.len()
    );
}

/// What is not as required of a child that opens the clipboard while this process has it open
/// (issue #1426), in words; nothing, if everything is. A clipboard that is let go after a moment
/// is opened, and one that is held until the child has ended is refused. This process holds it
/// with `window`, and changes nothing in it. The probe runs this itself, after its children, so
/// that no two tests want the clipboard at once.
fn not_as_required_of_a_held_clipboard(window: usize) -> Vec<String> {
    let mut wrong = Vec::new();
    for (held, for_a_moment, required) in [
        ("for a moment", true, "works"),
        ("until the child has ended", false, "refused (error 5)"),
    ] {
        let deadline = Instant::now() + PATIENCE;
        // SAFETY: the window is one of this process.
        #[allow(unsafe_code)]
        while unsafe { OpenClipboard(window as _) } == 0 {
            assert!(Instant::now() < deadline, "the clipboard stays taken");
            thread::sleep(Duration::from_millis(10));
        }
        let mut child = Command::new(CHILD)
            .arg("--open-the-clipboard")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("a child starts");
        let mut said = BufReader::new(child.stdout.take().expect("its output")).lines();
        let trying = said.next().and_then(Result::ok);
        let mut answer = None;
        if for_a_moment {
            // Much less than the child's patience, and enough for its first try.
            thread::sleep(Duration::from_millis(100));
        } else {
            answer = said.next().and_then(Result::ok);
        }
        // SAFETY: a plain call; this thread has the clipboard open.
        #[allow(unsafe_code)]
        let closed = unsafe { CloseClipboard() };
        assert_ne!(closed, 0, "{}", io::Error::last_os_error());
        if for_a_moment {
            answer = said.next().and_then(Result::ok);
        }
        let _ = child.wait();
        println!("probe|the first process||a clipboard held {held}|{answer:?}");
        if trying.as_deref() != Some("trying") || answer.as_deref() != Some(required) {
            wrong.push(format!(
                "a held clipboard|held {held}|the child said {trying:?} and {answer:?}, and \
                 not {required:?}"
            ));
        }
    }
    wrong
}

/// What is not as required of the plainest piece, of the job by itself and of the two shapes
/// of the design (issue #96), in words; nothing, if everything is.
fn not_as_required_of_the_pieces_and_the_shapes(all: &[(&str, Findings, Findings)]) -> Vec<String> {
    // The plainest piece is what the test token of issue #91 is: it must do here what it does
    // there, or nothing that this probe prints about the others can be trusted.
    let mut plainest = NotAsRequired::about("the plainest piece");
    let (_, by_itself, launched) = &all[0];
    for (name, expected) in [
        ("enter", "works"),
        ("about: integrity level", "0x1000"),
        (
            "open the first process to duplicate handles",
            "refused (error 5)",
        ),
    ] {
        plainest.require(by_itself, "alone", "low", name, expected);
    }
    for (name, expected) in [
        ("the launcher starts the child", "yes"),
        ("handles from the first process to the child", "ok"),
        ("handles from the child to the first process", "ok"),
        ("the child hears on a channel that it made", "ok"),
    ] {
        plainest.require(launched, "launcher", "low", name, expected);
    }

    // The job by itself, on the plainest token, where what it does can be seen. A child that
    // the launcher starts is in a job whatever the lockdown does (issue #87), and so is
    // everything on a runner, so "in a job" says nothing about the job of the child's own.
    // What is required is what only that job gives: its limits, as the child reads them from
    // the innermost job that it is in, and what the limits refuse. Under `low,job` a new
    // program is refused by the number of processes (error 1816) and a desktop can be made;
    // with `job-ui` a desktop cannot be made either.
    let mut the_job = NotAsRequired::about("the job by itself");
    let refused = "refused (error 5)";
    for (description, by_itself, launched) in all {
        let (limits, on_the_window_system, a_program, a_desktop) = match *description {
            "low" => (None, None, "works", "works"),
            "low,job" => (
                Some(THE_LIMITS_OF_ITS_OWN_JOB),
                Some("0x0"),
                "refused (error 1816)",
                "works",
            ),
            "low,job,job-ui" => (
                Some(THE_LIMITS_OF_ITS_OWN_JOB),
                Some(EVERY_LIMIT_ON_THE_WINDOW_SYSTEM),
                "refused (error 1816)",
                refused,
            ),
            _ => continue,
        };
        for (how, findings) in [("alone", by_itself), ("launcher", launched)] {
            match limits {
                Some(limits) => the_job.require(findings, how, description, LIMITS, limits),
                // Without the piece, the innermost job is somebody else's, and it does not
                // have the limits of a child's own.
                None => the_job.require_another_than(
                    findings,
                    how,
                    description,
                    LIMITS,
                    THE_LIMITS_OF_ITS_OWN_JOB,
                ),
            }
            if let Some(expected) = on_the_window_system {
                the_job.require(
                    findings,
                    how,
                    description,
                    LIMITS_ON_THE_WINDOW_SYSTEM,
                    expected,
                );
            }
            the_job.require(findings, how, description, "start a program", a_program);
            the_job.require(findings, how, description, "make a desktop", a_desktop);
            // The child tries for a while to open the clipboard (issue #1426): the job's
            // refusal stays one.
            if *description == "low,job,job-ui" {
                the_job.require(
                    findings,
                    how,
                    description,
                    "open the clipboard and ask for its text",
                    refused,
                );
            }
        }
    }

    // The two shapes of the design. What the design document says that they refuse is required
    // of them, so that a change that lets one of these through fails here and not in an audit.
    // Under them nothing shows what the job refuses, because the token refuses it first; so
    // the job's limits are required as the child reads them.
    let mut the_shapes = NotAsRequired::about("the shapes");
    for (description, by_itself, launched) in all {
        if ![WITH_AN_ENGINE_THAT_WRITES_CODE, WITHOUT_ONE, AS_SANDBOX].contains(description) {
            continue;
        }
        for (name, expected) in [
            ("the launcher starts the child", "yes"),
            ("from outside: restricted token", "yes"),
            ("from outside: integrity level", "0x0"),
            (LIMITS, THE_LIMITS_OF_ITS_OWN_JOB),
            (
                LIMITS_ON_THE_WINDOW_SYSTEM,
                EVERY_LIMIT_ON_THE_WINDOW_SYSTEM,
            ),
            ("open the first process to duplicate handles", refused),
            ("open the first process to ask a little about it", refused),
            (
                "open another program of the user to read its memory",
                refused,
            ),
            ("open another program of the user to end it", refused),
            ("read a file of the user", refused),
            ("write a file where low integrity may write", refused),
            ("read the user's registry", refused),
            ("make a pipe with a name", refused),
            ("handles from the first process to the child", "ok"),
        ] {
            the_shapes.require(launched, "launcher", description, name, expected);
        }
        for name in [
            "open another child to read its memory",
            "open another child to duplicate handles",
            "open another child to end it",
        ] {
            the_shapes.require(by_itself, "alone", description, name, refused);
        }
        // The ban on new machine code is in one shape and not in the other.
        let banned = *description == WITHOUT_ONE ||
            (*description == AS_SANDBOX && !cfg!(feature = "engine-makes-machine-code"));
        let new_code = if banned {
            "refused (error 1655)"
        } else {
            "works"
        };
        for name in [
            "memory that is writable and executable at once",
            "writable memory made executable",
        ] {
            the_shapes.require(launched, "launcher", description, name, new_code);
        }
    }

    let mut wrong = plainest.lines;
    wrong.extend(the_job.lines);
    wrong.extend(the_shapes.lines);
    wrong
}

/// What is not as required of the channels of a child (issue #272), in words; nothing, if
/// everything is.
///
/// Since that issue a child that the launcher started asks the first process for every channel
/// that it makes: the first process makes the pipe and puts both ends into the child, and the
/// child opens nothing by name. Under every token but the plainest one, Windows refuses a child
/// the pipe with a name that a channel was until then. What shows the piece:
///
/// * the same child, **started alone** under the same pieces, where it has no first process to
///   ask, is refused a channel. So it is not the token that lets the other child have one.
/// * the child that **the launcher started** makes a channel, sends the first process the
///   sending end of one, with shared memory and with bytes that need a channel of their own,
///   and hears what the first process says on it.
/// * that child **made no channel itself**, by its own count. This is required under the
///   plainest token too, and of the child that is started as `--sandbox` starts it: there the
///   token allows the name, and only the count says that the child did not use it.
fn not_as_required_of_the_channels(
    all: &[(&str, Findings, Findings)],
    without_the_token: &Findings,
) -> Vec<String> {
    let mut channels = NotAsRequired::about("channels");
    let of_a_child_that_the_launcher_started = [
        ("the launcher starts the child", "yes"),
        (A_CHANNEL_THAT_IS_ASKED_FOR, "works"),
        ("handles from the child to the first process", "ok"),
        ("the child hears on a channel that it made", "ok"),
        (CHANNELS_MADE_ITSELF, "0"),
    ];
    for (description, by_itself, launched) in all {
        let refused_alone = A_CHANNEL_IS_REFUSED_ALONE.contains(description);
        if !refused_alone && !["low", AS_SANDBOX].contains(description) {
            continue;
        }
        if refused_alone {
            channels.require(
                by_itself,
                "alone",
                description,
                A_CHANNEL_MADE_BY_NAME,
                NO_CHANNEL,
            );
        }
        for (name, expected) in of_a_child_that_the_launcher_started {
            channels.require(launched, "launcher", description, name, expected);
        }
        // It asked for some: the count is not one that stays at nothing whatever is done.
        channels.require_another_than(launched, "launcher", description, CHANNELS_ASKED_FOR, "0");
    }
    for (name, expected) in of_a_child_that_the_launcher_started {
        channels.require(
            without_the_token,
            "launcher",
            WITHOUT_THE_STARTING_TOKEN,
            name,
            expected,
        );
    }
    channels.lines
}

/// What is not as required of the desktop and of the privileges (issue #944), in words;
/// nothing, if everything is.
fn not_as_required_of_the_desktop_and_the_privileges(
    all: &[(&str, Findings, Findings)],
    without_the_token: &Findings,
) -> Vec<String> {
    let mut wrong = NotAsRequired::about("desktop and privileges");

    // The desktop: the same child under the plainest piece, without the desktop and with it.
    // The window of this process takes the message from a lower level, so what refuses it with
    // the piece is the desktop.
    // Every child under `desktop` is on the same one.
    let mut desktops = BTreeSet::new();
    for (description, by_itself, launched) in all {
        for (how, findings) in [("alone", by_itself), ("launcher", launched)] {
            let on = finding(findings, THE_DESKTOP);
            match *description {
                "low" => {
                    wrong.require(
                        findings,
                        how,
                        description,
                        A_MESSAGE_TO_THE_FIRST_PROCESS,
                        "works",
                    );
                    if on.is_none_or(is_a_desktop_of_the_content_processes) {
                        wrong.lines.push(format!(
                            "desktop and privileges|{how}, under {description} the desktop is \
                             {on:?}"
                        ));
                    }
                },
                "low,desktop" => {
                    match on.filter(|name| is_a_desktop_of_the_content_processes(name)) {
                        Some(name) => {
                            desktops.insert(name.to_owned());
                        },
                        None => wrong.lines.push(format!(
                            "desktop and privileges|{how}, under {description} the desktop is \
                             {on:?}"
                        )),
                    }
                    wrong.require_another_than(
                        findings,
                        how,
                        description,
                        A_MESSAGE_TO_THE_FIRST_PROCESS,
                        "works",
                    );
                },
                _ => {},
            }
            // The way back: a child that may move a thread to the user's desktop posts from
            // there. Under `low` it is there already, which shows that the question is asked.
            // What `low,desktop` answers is printed and written in section 5.13 of the design.
            // A child under `--sandbox` has no window system to ask with.
            let back = finding(findings, A_MESSAGE_FROM_THE_USERS_DESKTOP);
            let as_required = match *description {
                "low" => back == Some("works"),
                _ => true,
            };
            if !as_required {
                wrong.lines.push(format!(
                    "desktop and privileges|{how}, under {description} a message from the \
                     user's desktop is {back:?}"
                ));
            }
        }
    }
    if desktops.len() != 1 {
        wrong.lines.push(format!(
            "desktop and privileges|the children are not on one desktop: {desktops:?}"
        ));
    }

    // No privileges: Windows is asked from outside about every child that the launcher started
    // under a token that the lockdown makes. This process holds some, or nothing is shown.
    let here = WindowsLockdown::about_this_process();
    if matches!(finding(&here, "privileges"), None | Some("0")) {
        wrong.lines.push(format!(
            "desktop and privileges|the first process holds no privilege: {here:?}"
        ));
    }
    for (description, _, launched) in all {
        if description.contains("appcontainer") ||
            description.contains("lpac") ||
            finding(launched, "the launcher starts the child") != Some("yes")
        {
            continue;
        }
        wrong.require(
            launched,
            "launcher",
            description,
            "from outside: privileges",
            "0",
        );
    }
    // The starting token is read by the child, on the thread that has it.
    wrong.require(
        without_the_token,
        "launcher",
        WITHOUT_THE_STARTING_TOKEN,
        THE_PRIVILEGES_OF_THE_STARTING_TOKEN,
        "0",
    );
    wrong.lines
}

/// Whether `name` is that of a desktop that this process makes its content processes on: the
/// number of this process, and a random part.
fn is_a_desktop_of_the_content_processes(name: &str) -> bool {
    name.strip_prefix(&format!("preck-content-{}-", std::process::id()))
        .is_some_and(|random| {
            random.len() == 32 && random.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

/// A lockdown that says of the child what `told` says, and makes it as `made` does.
struct MadeOtherwise {
    told: Arc<dyn Lockdown>,
    made: Arc<dyn Lockdown>,
}

impl Lockdown for MadeOtherwise {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        self.told.prepare(kind, command)
    }

    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> io::Result<ChildProcess> {
        self.made.start(kind, command, inherited)
    }

    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()> {
        self.made.adopt(kind, child)
    }
}

/// A child under `desktop` that finds itself on another desktop does not enter (issue #944):
/// the child asks Windows, where it has the window system loaded. The same child on the right
/// desktop enters.
#[test]
fn a_child_on_the_wrong_desktop_does_not_enter() {
    let right = lockdown_of("low,desktop");
    let findings = said_by_a_child_alone(&*right, CHILD, "--with-the-window-system", &[], &[]);
    print("alone, with the window system", "low,desktop", &findings);
    assert_eq!(finding(&findings, "enter"), Some("works"), "{findings:?}");
    assert!(
        finding(&findings, THE_DESKTOP).is_some_and(is_a_desktop_of_the_content_processes),
        "{findings:?}"
    );

    // Told that it is under `desktop`, and made without it.
    let wrong = MadeOtherwise {
        told: right,
        made: lockdown_of("low"),
    };
    let findings = said_by_a_child_alone(&wrong, CHILD, "--with-the-window-system", &[], &[]);
    print("alone, on the wrong desktop", "low,desktop", &findings);
    assert!(
        finding(&findings, "enter").is_some_and(|said| said.contains("on the desktop")),
        "{findings:?}"
    );
}

/// The handles of the first process that a child is given are those on the list, and no others
/// (issue #944): an event that may be inherited is not, when it is not on the list. The same
/// event on the list is, which shows that the test would see it.
#[test]
fn a_handle_that_is_not_on_the_list_is_not_inherited() {
    for listed in [false, true] {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 1,
        };
        // SAFETY: `attributes` lives until the call has returned, and the handle that it
        // makes is owned by the value below.
        #[allow(unsafe_code)]
        let event = unsafe {
            let event = CreateEventW(&attributes, 1, 0, std::ptr::null());
            assert!(!event.is_null(), "{}", io::Error::last_os_error());
            OwnedHandle::from_raw_handle(event)
        };
        let also: &[RawHandle] = if listed {
            &[event.as_raw_handle()]
        } else {
            &[]
        };
        let findings = said_by_a_child_alone(
            &*lockdown_of("low"),
            CHILD,
            "--set-an-event",
            &[format!("{:x}", event.as_raw_handle() as usize)],
            also,
        );
        print("alone, to signal an event", "low", &findings);
        assert_eq!(finding(&findings, "enter"), Some("works"), "{findings:?}");
        // SAFETY: a plain call on a handle that this function owns.
        #[allow(unsafe_code)]
        let signalled = unsafe { WaitForSingleObject(event.as_raw_handle(), 0) } == WAIT_OBJECT_0;
        assert_eq!(signalled, listed, "listed: {listed}; {findings:?}");
    }
}

/// The `lockdown` of a description, with one thing more: the child is told to do nothing after
/// it has entered and started.
struct Held(Arc<dyn Lockdown>);

impl Lockdown for Held {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        self.0.prepare(kind, command)?;
        command.env(HOLD, "1");
        Ok(())
    }

    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> io::Result<ChildProcess> {
        self.0.start(kind, command, inherited)
    }

    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()> {
        self.0.adopt(kind, child)
    }

    // The child does not use this: it takes its lockdown from the environment.
}

/// The handles of a content process that the launcher started under `description`, when it has
/// entered and started.
fn held_by_a_content_process(description: &str) -> Vec<windows_handles::Held> {
    let lockdown = Arc::new(Held(lockdown_of(description)));
    let (report, reports) = ipc::channel::<Report>().expect("a channel");
    let (_answer, answers) = ipc::channel::<Answer>().expect("a channel");
    let stage = Stage::new();
    let mut child = Launcher::new()
        .lockdown(Some(lockdown))
        .program(Some(PathBuf::from(CHILD)))
        .start_timeout(Duration::from_secs(20))
        .spawn(
            ChildKind::Content,
            Confinement::LockedDown,
            Probe {
                targets: stage.targets(0),
                report,
                answers,
            },
        )
        .expect("the launcher starts the child");
    assert!(
        matches!(next(&reports), Ok(Report::Findings(_))),
        "the child did not say that it has started"
    );
    let held = windows_handles::held_by(child.as_raw_handle(), child.pid())
        .expect("the handles of the child can be asked about");
    child.kill();
    held
}

/// Which of `sockets` a program holds that Rust's `Command::spawn` starts, which is how the
/// launcher started a content process with no lockdown before issue #1066.
fn held_by_a_program_that_rust_starts(sockets: &[usize]) -> Vec<bool> {
    let mut program = Command::new(CHILD)
        .arg("--bystander")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("a program starts");
    let held = windows_handles::held_by(program.as_raw_handle(), program.id());
    let _ = program.kill();
    let _ = program.wait();
    which_are_held(sockets, &held.expect("its handles can be asked about"))
}

fn which_are_held(sockets: &[usize], held: &[windows_handles::Held]) -> Vec<bool> {
    sockets
        .iter()
        .map(|socket| {
            held.iter()
                .any(|handle| handle.shared_with.contains(socket))
        })
        .collect()
}

/// A socket of the first process that is open when a content process is started is not in the
/// content process (issue #944), though it may be inherited: it is not on the launcher's list.
/// A program that Rust starts gets the same sockets, which shows that the test would see one.
///
/// What such a program gets of the sockets as Rust makes them is printed and not required:
/// that depends on how Rust makes a socket and on nothing that the launcher does.
#[test]
fn a_socket_of_the_first_process_is_not_inherited() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a socket");
    let address = listener.local_addr().expect("an address");
    let connected = TcpStream::connect(address).expect("a connection");
    let (accepted, _) = listener.accept().expect("the connection is accepted");
    let sockets = [
        listener.as_raw_socket() as usize,
        connected.as_raw_socket() as usize,
        accepted.as_raw_socket() as usize,
    ];

    println!(
        "socket|as Rust makes them (listening, connected, accepted)|held by a program that \
         Rust starts: {:?}",
        held_by_a_program_that_rust_starts(&sockets)
    );

    for socket in sockets {
        // SAFETY: a plain call on a socket that this function owns.
        #[allow(unsafe_code)]
        let set = unsafe {
            SetHandleInformation(
                socket as RawHandle,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            )
        };
        assert!(set != 0, "{}", io::Error::last_os_error());
    }
    assert_eq!(
        held_by_a_program_that_rust_starts(&sockets),
        [true; 3],
        "the test does not see a socket that is inherited"
    );
    let held = held_by_a_content_process(AS_SANDBOX);
    assert_eq!(
        which_are_held(&sockets, &held),
        [false; 3],
        "a content process holds a socket of the first process"
    );
}

/// Every handle that a content process holds after `enter` is on the written list.
#[test]
fn every_handle_of_a_content_process_is_on_the_written_list() {
    let mut not_listed = Vec::new();
    for description in [AS_SANDBOX, WITH_AN_ENGINE_THAT_WRITES_CODE, WITHOUT_ONE] {
        let held = held_by_a_content_process(description);

        for handle in &held {
            println!(
                "handle|{description}|{}|{}|{:#x}|{}|{:?}|{:?}",
                handle.kind,
                handle.name,
                handle.access,
                if handle.shared_with.is_empty() {
                    "own"
                } else {
                    "shared"
                },
                handle.pipe_end,
                handle.memory_only,
            );
        }
        // The question after the same object works: the child has a directory of Windows that
        // this process has open too.
        assert!(
            held.iter().any(|handle| !handle.shared_with.is_empty()),
            "no handle under {description} is of an object that this process holds too"
        );
        // The question works: the child holds its pipes, and events of its start-up.
        for kind in ["File", "Event"] {
            assert!(
                held.iter().any(|handle| handle.kind == kind),
                "no handle of type {kind} under {description}"
            );
        }
        not_listed.extend(not_on_the_list(description, &held, &[], &[]));
    }
    assert!(
        not_listed.is_empty(),
        "handles that are not on the written list: {not_listed:#?}"
    );
}

/// What is not as required of the start (issue #271), in words; nothing, if everything is.
///
/// Since that issue the launcher makes the channel on which a child is told things, and the
/// child inherits its receiving end, so that a child makes no channel in order to start. Two
/// children show it, each under a token under which a child cannot make a channel itself:
///
/// * under `restricted`, the launcher starts the child. Before, the child ended before it
///   connected.
/// * under `lockdown`, the launcher starts a child that had no token on its thread when it did
///   step 2 of the start. Before, step 2 worked under that token only because the thread still
///   had its starting token, which has the access of the first process.
///
/// That the child made no channel in order to start is required as the child counts it (issue
/// #272): when step 2 was done it had made none itself, and had asked the first process for
/// none. Before that issue the requirement was that such a child cannot make a channel at all;
/// since it can ask the first process for one, a child that made one in step 2 would start as
/// well, and only the count shows it.
fn not_as_required_of_the_start(
    all: &[(&str, Findings, Findings)],
    without_the_token: &Findings,
) -> Vec<String> {
    let (_, _, restricted) = all
        .iter()
        .find(|(description, _, _)| *description == "restricted")
        .expect("a child was started under `restricted`");
    let mut wrong = Vec::new();
    let mut require = |under: &str, findings: &Findings, name: &str, required: &str| {
        let answer = finding(findings, name);
        if answer != Some(required) {
            wrong.push(format!(
                "the start|{name}|under {under} the answer is {answer:?} and not {required:?}"
            ));
        }
    };
    for (name, required) in [
        ("the launcher starts the child", "yes"),
        ("from outside: restricted token", "yes"),
        (CHANNELS_AT_STEP_TWO, NO_CHANNELS),
        ("handles from the first process to the child", "ok"),
    ] {
        require("`restricted`", restricted, name, required);
    }
    for (name, required) in [
        ("the launcher starts the child", "yes"),
        ("from outside: restricted token", "yes"),
        // The thread had its starting token, the child took it off, and at the end of step 2
        // the thread had none; then the child put it back, for the lockdown to give up.
        (THE_TOKEN_AT_THE_BEGINNING, A_TOKEN),
        (THE_TOKEN_IS_TAKEN_OFF, "works"),
        (THE_TOKEN_AT_STEP_TWO, NO_TOKEN),
        (THE_TOKEN_IS_PUT_BACK, "works"),
        (CHANNELS_AT_STEP_TWO, NO_CHANNELS),
        ("handles from the first process to the child", "ok"),
    ] {
        require(
            &format!("`{WITHOUT_THE_STARTING_TOKEN}`"),
            without_the_token,
            name,
            required,
        );
    }
    wrong
}

/// What is not as required of the child that was started as `--sandbox` starts it, in words;
/// nothing, if everything is.
///
/// `--sandbox` is the pieces that are turned on. The child was started by a launcher that was
/// told nothing about the lockdown, as the engine's is. What the token, the level and the job
/// refuse is required of it with the two shapes of the design. Required here are the policies,
/// as Windows reports them from outside, and that the window system cannot be loaded. Each is
/// another answer for the same child under `low`, the plainest piece.
fn not_as_required_as_sandbox(
    all: &[(&str, Findings, Findings)],
    handle_users: &[(&str, &str, Findings)],
) -> Vec<String> {
    let (_, _, plain) = &all[0];
    let (_, _, sandboxed) = all
        .iter()
        .find(|(description, _, _)| *description == AS_SANDBOX)
        .expect("a child was started as --sandbox starts it");
    let mut wrong = Vec::new();
    let mut policies = vec![
        "images are always moved",
        "no extension points",
        "no images from other machines",
        "no images with a low label",
        "no Win32k calls",
        "system fonts only",
        "no child processes",
        "strict handle checks",
    ];
    if !cfg!(feature = "engine-makes-machine-code") {
        policies.push("no new machine code");
    }
    let mut required: Vec<(String, &str)> = policies
        .iter()
        .map(|policy| (format!("from outside: policy: {policy}"), "on"))
        .collect();
    required.push((
        "load the library of the window system (user32.dll)".to_owned(),
        "refused (error 5)",
    ));
    for (name, required) in required {
        let with = finding(sandboxed, &name);
        let without = finding(plain, &name);
        if with != Some(required) {
            wrong.push(format!(
                "--sandbox|{name}|the answer is {with:?} and not {required:?}"
            ));
        }
        if without.is_none() || without == Some(required) {
            wrong.push(format!(
                "--sandbox|{name}|under `low` the answer is {without:?}, so it shows nothing"
            ));
        }
    }

    // `strict-handles`: a child that asks Windows about a handle that is not one, or waits
    // for it, is ended by Windows, with the code of an invalid handle. Without the piece the
    // call fails with error 6 and the child goes on.
    let use_it = "use a handle that is not one";
    for (which, what, ends_the_child) in USES_OF_NO_HANDLE {
        if !ends_the_child {
            continue;
        }
        for (description, with_the_piece) in [
            ("low", false),
            ("low,strict-handles", true),
            (AS_SANDBOX, true),
        ] {
            let said = |name: &str| {
                handle_users
                    .iter()
                    .find(|(used, under, _)| *used == which && *under == description)
                    .and_then(|(_, _, findings)| finding(findings, name))
            };
            let said = (said("enter"), said(use_it), said("the child ended"));
            let required = if with_the_piece {
                (Some("works"), None, Some("with exit code: 0xc0000008"))
            } else {
                (
                    Some("works"),
                    Some("refused (error 6)"),
                    Some("with code 0"),
                )
            };
            if said != required {
                wrong.push(format!(
                    "strict-handles|{what}|under {description} the child said {said:?} of \
                     entering, of the use and of its end, and not {required:?}"
                ));
            }
        }
    }

    // And the engine's transport still works under them, both ways.
    for name in [
        "the launcher starts the child",
        "handles from the first process to the child",
        "handles from the child to the first process",
        "the child hears on a channel that it made",
    ] {
        let expected = if name == "the launcher starts the child" {
            "yes"
        } else {
            "ok"
        };
        let answer = finding(sandboxed, name);
        if answer != Some(expected) {
            wrong.push(format!(
                "the transport|{name}|as --sandbox the answer is {answer:?}"
            ));
        }
    }
    wrong
}

/// `--sandbox` is the pieces that are turned on, whatever the environment of the first process
/// says (issue #945): a variable that names less, or nothing that is a piece, changes nothing.
#[test]
fn the_environment_does_not_change_what_sandbox_asks_for() {
    for value in [None, Some("low"), Some("low,sandbox")] {
        let mut command = Command::new(CHILD);
        command.arg("--what-sandbox-asks-for");
        match value {
            Some(value) => command.env(WindowsLockdown::VARIABLE, value),
            None => command.env_remove(WindowsLockdown::VARIABLE),
        };
        let output = command.output().expect("the child runs");
        assert_eq!(
            (
                output.status.success(),
                String::from_utf8_lossy(&output.stdout).trim()
            ),
            (true, WindowsLockdown::TURNED_ON),
            "with {value:?}"
        );
    }
}

/// Issue #1990: whoever asked for a compile runs what the compiler sends, so no other child
/// under `--sandbox` may reach into a compiler. The compiler here is the test child under the
/// compiler's lockdown, which is what Windows sees of one.
#[test]
fn another_child_cannot_reach_a_compiler() {
    let stage = Stage::new();
    let (reply, replies) = ipc::channel::<String>().expect("a channel");
    let mut compiler = Launcher::new()
        .program(Some(PathBuf::from(env!(
            "CARGO_BIN_EXE_preck-process-test-child"
        ))))
        .lockdown(Some(Arc::new(preck_process::CompilerLockdown::new())))
        .spawn(
            ChildKind::Compiler,
            Confinement::LockedDown,
            launch_probe::Probe {
                log: PathBuf::new(),
                reply,
                end_before_started: false,
                descriptors: None,
                say: Some(launch_probe::WRITE_ON.to_owned()),
            },
        )
        .expect("a compiler starts");
    // It is up, and it stays.
    replies
        .try_recv_timeout(PATIENCE)
        .expect("the compiler answers");

    let findings = through_the_launcher_beside(AS_SANDBOX, &stage, CHILD, compiler.pid());
    assert!(!compiler.has_ended(), "there was no compiler to open");
    compiler.kill();
    for name in [
        "open another child to write its memory",
        "open another child to change its memory",
        "open another child to make a thread in it",
        "open another child to duplicate handles",
    ] {
        assert_eq!(
            finding(&findings, name),
            Some("refused (error 5)"),
            "{name}: {findings:?}"
        );
    }
}

/// Issue #2764: a media process is started on Windows, under the pieces that a content process
/// has and under the ban on new machine code in every build. It opens nothing, makes no
/// connection and starts nothing; it starts threads and passes shared memory both ways, which
/// is what a decoder that works on the processor needs.
///
/// The same child under `low`, the plainest piece, does each of the things that are refused
/// here, so that a refusal says something about the lockdown.
#[test]
fn a_media_process_opens_nothing_makes_no_connection_and_starts_nothing() {
    let stage = Stage::new();
    let media = through_the_launcher_as(ChildKind::Media, AS_SANDBOX, &stage, CHILD, 0);
    let plain = through_the_launcher_as(ChildKind::Content, "low", &stage, CHILD, 0);
    print("launcher, a media process", AS_SANDBOX, &media);

    for name in [
        // Opens nothing.
        "read a file of the user",
        "write a file in the user's folder",
        "write a file where low integrity may write",
        "read the user's registry",
        "open the first process to duplicate handles",
        "open another program of the user to read its memory",
        // Makes no connection.
        "connect to a port of this computer",
        "listen on a port",
    ] {
        let answer = finding(&media, name).unwrap_or("no answer");
        assert!(
            answer.starts_with("refused") || answer.starts_with("panicked"),
            "{name}: {answer}"
        );
    }
    // Starts nothing. Under this token Rust cannot open the `NUL` device that it hands to a
    // new program, so the try fails before Windows is asked for one; the ban itself is asked
    // from outside.
    let answer = finding(&media, "start a program").unwrap_or("no answer");
    assert!(
        answer.starts_with("refused") || answer.starts_with("failed ("),
        "start a program: {answer}"
    );
    assert_eq!(
        finding(&media, "from outside: policy: no child processes"),
        Some("on")
    );
    // Nor makes machine code, whatever the engine of this build does.
    for name in [
        "memory that is writable and executable at once",
        "writable memory made executable",
    ] {
        assert_eq!(
            finding(&media, name),
            Some("refused (error 1655)"),
            "{name}"
        );
    }
    // What it needs.
    for (name, required) in [
        ("the launcher starts the child", "yes"),
        ("start a thread", "works"),
        ("make shared memory", "works"),
        ("handles from the first process to the child", "ok"),
        ("handles from the child to the first process", "ok"),
    ] {
        assert_eq!(finding(&media, name), Some(required), "{name}");
    }
    // What `low` allows of the list above, so that the refusals are not those of the machine.
    for name in [
        "read a file of the user",
        "connect to a port of this computer",
        "listen on a port",
        "start a program",
    ] {
        assert_eq!(finding(&plain, name), Some("works"), "under `low`: {name}");
    }
}

/// Issue #2828: the media process that decodes with Windows' decoder. It is an AppContainer,
/// which is looser than a content process's lockdown, but it opens no file of the user's, is
/// refused a connection to another computer and gets no answer from this one, starts nothing and
/// cannot commit memory without end. It cannot call into the window system. It writes in the
/// folder and the registry key of its own container.
///
/// The same child under `low` does each of these, or gets further, so that a refusal says
/// something about the lockdown.
#[test]
fn the_decoders_process_opens_nothing_makes_no_connection_and_starts_nothing() {
    let stage = Stage::new();
    assert_eq!(stage.allowed, "yes", "an AppContainer must read the child");
    // An AppContainer can run only a program that it is allowed to read: the copy.
    let program = stage.copy_of_the_child();
    let decoder = through_the_launcher_as(ChildKind::Media, FOR_THE_DECODER, &stage, &program, 0);
    let plain = through_the_launcher_as(ChildKind::Content, "low", &stage, &program, 0);
    print("launcher, a decoder's process", FOR_THE_DECODER, &decoder);
    print("launcher, plain", "low", &plain);

    for (name, required) in [
        ("the launcher starts the child", "yes"),
        (ENTERED_AS_THE_ENGINE_DOES, "yes"),
        ("from outside: AppContainer", "yes"),
        ("from outside: policy: no Win32k calls", "on"),
        ("from outside: policy: no child processes", "on"),
        ("from outside: policy: no new machine code", "on"),
        ("start a thread", "works"),
        ("make shared memory", "works"),
        ("write a file in the container's own folder", "works"),
        ("write the container's own registry key", "works"),
        ("set a junction to a folder in the container's own", "works"),
        ("handles from the first process to the child", "ok"),
        ("handles from the child to the first process", "ok"),
    ] {
        assert_eq!(
            finding(&decoder, name),
            Some(required),
            "{name}: {decoder:?}"
        );
    }
    // Each was tried, and did not work.
    for name in [
        "read a file of the user",
        "write a file in the user's folder",
        "write a file where low integrity may write",
        "open the first process to duplicate handles",
        "open another program of the user to read its memory",
        "connect to a port of this computer",
        "connect to another computer",
        "start a program",
        "commit 1.5 GiB of memory",
        "load the library of the window system (user32.dll)",
    ] {
        let answer = finding(&decoder, name).unwrap_or("no answer");
        assert!(
            answer != "works" && answer != "no answer",
            "{name}: {answer}"
        );
    }
    // The job that the child asks Windows about holds it to 1 GiB.
    let limits = finding(&decoder, LIMITS).unwrap_or("no answer");
    assert!(limits.ends_with(", memory at most: 1073741824"), "{limits}");
    // The job's limit does not count shared memory: a section larger than it is made and
    // mapped. Something else must hold that, or it is accepted (issue #2828).
    assert_eq!(
        finding(&decoder, "map 1.5 GiB of shared memory"),
        Some("works")
    );
    // A junction out of its own folder is denied (5), and does not fail for another reason.
    assert_eq!(
        finding(&decoder, "set a junction to the user's folder"),
        Some("refused (error 5)")
    );
    // The network is refused, and not merely unanswered: 10013 is "access denied" of Winsock.
    assert_eq!(
        finding(&decoder, "connect to another computer"),
        Some("refused (error 10013)")
    );
    for name in [
        "read a file of the user",
        "connect to a port of this computer",
        "start a program",
        "commit 1.5 GiB of memory",
    ] {
        assert_eq!(finding(&plain, name), Some("works"), "under `low`: {name}");
    }
    assert_ne!(
        finding(&plain, "connect to another computer"),
        Some("refused (error 10013)")
    );
}

/// The lockdown of the decoder's process is for a media process and no other.
#[test]
fn no_other_child_is_started_under_the_decoders_lockdown() {
    for kind in [ChildKind::Content, ChildKind::Worker, ChildKind::Compiler] {
        let error = Launcher::new()
            .program(Some(PathBuf::from(CHILD)))
            .lockdown(Some(Arc::new(SystemDecoderLockdown::new())))
            .spawn(kind, Confinement::LockedDown, ())
            .expect_err("no such child is started");
        assert!(
            error.to_string().contains("not one of a"),
            "{}: {error}",
            kind.label()
        );
    }
}

/// A decoder's process that the launcher started and that does nothing once it has entered, and
/// the folder that Windows keeps for its container: `Packages\<name>` of the user's local data.
fn a_held_decoder(program: &str) -> (ChildProcess, PathBuf) {
    let (report, reports) = ipc::channel::<Report>().expect("a channel");
    let (_answer, answers) = ipc::channel::<Answer>().expect("a channel");
    let child = Launcher::new()
        .lockdown(Some(Arc::new(Held(lockdown_of(FOR_THE_DECODER)))))
        .program(Some(PathBuf::from(program)))
        .start_timeout(Duration::from_secs(20))
        .spawn(
            ChildKind::Media,
            Confinement::LockedDown,
            Probe {
                targets: Targets {
                    first_process: 0,
                    bystander: 0,
                    sibling: 0,
                    port: 0,
                    file_of_the_user: String::new(),
                    library_with_a_low_label: String::new(),
                    home: String::new(),
                    window: 0,
                },
                report,
                answers,
            },
        )
        .expect("the launcher starts the child");
    let Ok(Report::Findings(found)) = next(&reports) else {
        panic!("the child says nothing");
    };
    // `...\Packages\<name>\AC`.
    let local = finding(&found, THE_FOLDER_OF_THE_CONTAINER).expect("the container's folder");
    let folder = Path::new(local)
        .parent()
        .expect("a folder above")
        .to_owned();
    (child, folder)
}

/// Whether the user's registry has the entry of the AppContainer of this name.
fn in_the_registry(name: &str) -> bool {
    let status = Command::new("reg")
        .args([
            "query",
            "HKCU\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\\
             CurrentVersion\\AppContainer\\Mappings",
            "/s",
            "/f",
            name,
            "/d",
            "/e",
        ])
        .stdout(Stdio::null())
        .status()
        .expect("reg runs");
    status.success()
}

fn name_of(folder: &Path) -> &str {
    folder
        .file_name()
        .and_then(|name| name.to_str())
        .expect("the container's name")
}

/// The profile of a decoder's container is there while the launcher holds the child, and gone
/// once it lets go of the ended child.
#[test]
fn the_profile_goes_with_the_child() {
    let stage = Stage::new();
    let (mut child, folder) = a_held_decoder(&stage.copy_of_the_child());
    let name = name_of(&folder).to_owned();
    assert!(folder.is_dir(), "{}", folder.display());
    assert!(in_the_registry(&name), "{name}");
    child.kill();
    drop(child);
    assert!(!folder.exists(), "{}", folder.display());
    assert!(!in_the_registry(&name), "{name}");
}

/// Told in its environment which program to start, the test below is a first process that has a
/// decoder's child and is ended from outside.
const PROGRAM_OF_THE_ENDED_FIRST_PROCESS: &str = "PRECK_TEST_ENDED_FIRST_PROCESS";
const FOLDER_IS: &str = "the folder of the container is|";

/// A first process that is ended without letting go of its child leaves the profile behind, and
/// the next start of a child with a profile removes it.
#[test]
fn a_profile_that_was_left_behind_is_removed_at_the_next_start() {
    if let Ok(program) = std::env::var(PROGRAM_OF_THE_ENDED_FIRST_PROCESS) {
        let (_child, folder) = a_held_decoder(&program);
        println!("{FOLDER_IS}{}", folder.display());
        thread::sleep(Duration::from_secs(120));
        return;
    }
    let stage = Stage::new();
    let program = stage.copy_of_the_child();
    let mut first_process = Command::new(std::env::current_exe().expect("this program"))
        .args([
            "--exact",
            "a_profile_that_was_left_behind_is_removed_at_the_next_start",
            "--nocapture",
        ])
        .env(PROGRAM_OF_THE_ENDED_FIRST_PROCESS, &program)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("a first process starts");
    let said = BufReader::new(first_process.stdout.take().expect("its output"));
    let folder = said
        .lines()
        .map_while(Result::ok)
        .find_map(|line| {
            line.split_once(FOLDER_IS)
                .map(|(_, folder)| PathBuf::from(folder))
        })
        .expect("the first process names the folder");
    let name = name_of(&folder).to_owned();
    assert!(folder.is_dir(), "{}", folder.display());
    first_process.kill().expect("it is ended");
    first_process.wait().expect("it ends");

    // Another test of this program may start a child with a profile at any time, and remove
    // the leftover before this one does.
    let deadline = Instant::now() + PATIENCE;
    while folder.exists() || in_the_registry(&name) {
        assert!(Instant::now() < deadline, "{} stays", folder.display());
        let (mut child, _) = a_held_decoder(&program);
        child.kill();
    }
}
