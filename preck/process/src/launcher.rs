// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::io::{PipeReader, PipeWriter};
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use std::{io, thread};

use ipc_channel::TryRecvError;
use ipc_channel::ipc::{IpcReceiver, IpcSender};

use crate::crash_trace::TracePipe;
use crate::environment::set_child_environment;
use crate::error::StartError;
use crate::first_channel::{Accepted, Meeting};
use crate::kind::{ChildKind, Confinement};
#[cfg(windows)]
use crate::lockdown::Inherited;
use crate::lockdown::{Lockdown, lockdown_for_this_system, start_unconfined};
use crate::output::Output;
use crate::process::ChildProcess;
use crate::protocol::{FromChild, ToChild};
use crate::{Payload, lifetime};

/// The argument that tells a program that it is to run as a child. It is followed by what the
/// child needs to reach the launcher: on Windows the numbers of three handles that it inherited,
/// and elsewhere the name of the connection to make. A program that is named for a child must
/// pass both to [`enter`](crate::enter), and it must do so before it does anything else.
pub const CONTENT_PROCESS_ARGUMENT: &str = "--content-process";

/// How long a new child has to connect, then to lock itself down, then to start, before the start
/// counts as failed. Each step mostly takes a fraction of a second, but a child on a busy machine
/// can need more than 15 (issue #1910), and the page of a child that is given up is never asked
/// for. A child that has ended is seen at once, so the whole time passes only for one that hangs.
const DEFAULT_START_TIMEOUT: Duration = Duration::from_secs(60);

/// How often the launcher looks at a child that has not yet finished a step of its start.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The most that the time between two looks at a child counts against its start. A longer time is
/// one in which this process did not run, and the child most likely did not either: the computer
/// slept, or a debugger or a crowded machine held them (issue #1910).
const LOOK_COUNTS_AT_MOST: Duration = Duration::from_secs(1);

/// How long the launcher waits to learn how a child ended, once the child's end of the first
/// channel has closed. A process's handles are closed a moment before its end can be read.
const END_AFTER_CLOSE: Duration = Duration::from_secs(1);

/// On Windows, how long a large message that a process with children sends may wait for a
/// receiver that is there and takes nothing (issue #243,
/// `docs/decisions/0004-windows-transport.md`). A large message is one of more than about
/// 64 KiB. After this time its `send` returns an error whose number is
/// `ipc_channel::platform::broker::LARGE_SEND_TIMED_OUT`, and the message is lost. A receiver
/// that has ended is noticed in about a tenth of a second, whatever this is.
///
/// The launcher sets it for the whole process when it starts its first child, unless the program
/// has set a limit of its own with `ipc_channel::platform::broker::set_large_send_limit` before.
/// The other systems have no such limit.
pub const LARGE_SEND_LIMIT: Duration = Duration::from_secs(30);

/// What the launcher waits for a child to say, once it has told it to begin.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Step {
    LockedDown,
    Started,
}

impl Step {
    /// What the child could not do, for an error message.
    fn verb(self) -> &'static str {
        match self {
            Step::LockedDown => "lock itself down",
            Step::Started => "start",
        }
    }
}

/// The launcher's ends of its connection to a child: what the child says, and where to tell it.
type Connection<P> = (IpcReceiver<FromChild<P>>, IpcSender<ToChild<P>>);

/// Starts children.
pub struct Launcher {
    program: Option<PathBuf>,
    lockdown: Option<Arc<dyn Lockdown>>,
    start_timeout: Duration,
    sound: Option<PipeWriter>,
}

impl Default for Launcher {
    /// A launcher that runs the program that is running now, with the lockdown that this build has
    /// for this system, if any.
    fn default() -> Launcher {
        Launcher {
            program: None,
            lockdown: lockdown_for_this_system(),
            start_timeout: DEFAULT_START_TIMEOUT,
            sound: None,
        }
    }
}

impl Launcher {
    pub fn new() -> Launcher {
        Launcher::default()
    }

    /// The program that serves as a child (gap G14 of `docs/design/process-split.md`). `None` is
    /// the program that is running now. servoshell names itself.
    pub fn program(mut self, program: Option<PathBuf>) -> Launcher {
        self.program = program;
        self
    }

    /// The lockdown to apply to children that are to be locked down. `None` has none, so such a
    /// child is not started. Only a test has a reason to call this: the default is the build's own.
    pub fn lockdown(mut self, lockdown: Option<Arc<dyn Lockdown>>) -> Launcher {
        self.lockdown = lockdown;
        self
    }

    /// How long each step of a start may take. The default is 60 seconds. A time in which the
    /// launcher did not run counts as one second at most.
    pub fn start_timeout(mut self, timeout: Duration) -> Launcher {
        self.start_timeout = timeout;
        self
    }

    /// The writing end of the pipe that a child's sound goes through
    /// (`docs/design/media-rust.md`). The child has it as its standard input, which it otherwise
    /// has nothing at: that is the one descriptor that a child can be given and can take
    /// ([`content_sound_pipe`](crate::content_sound_pipe)) without `unsafe` code. Drop the
    /// launcher after the start: it holds this process's copy.
    pub fn sound(mut self, pipe: PipeWriter) -> Launcher {
        self.sound = Some(pipe);
        self
    }

    /// Start a child of `kind` and send it `payload`, after it has been locked down if
    /// `confinement` says so.
    ///
    /// This waits, for at most the start timeout for each step, until the child has said that it
    /// has started. A child that cannot start is an error with a message that says why, and is
    /// ended: it never leaves its caller waiting for ever.
    pub fn spawn<P: Payload>(
        &self,
        kind: ChildKind,
        confinement: Confinement,
        payload: P,
    ) -> Result<ChildProcess, StartError> {
        // Before the child exists: how it ends is for this process to read (issue #1269).
        crate::child_signal::take_back();
        // The media process has a lockdown on Linux and Windows, and is not started anywhere
        // else (`docs/design/process-broker/454-media-process.md`, section 8.3, and
        // `2764-media-process-windows.md` beside it).
        let has_media = cfg!(any(
            windows,
            all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        ));
        if kind == ChildKind::Media && !has_media {
            return Err(StartError::new(
                kind,
                io::ErrorKind::Unsupported,
                "this system has no media process yet; nothing was started",
            ));
        }
        // Nor is it started without that lockdown: it is there to run code on hostile input.
        if kind == ChildKind::Media && confinement == Confinement::Open {
            return Err(StartError::new(
                kind,
                io::ErrorKind::InvalidInput,
                "a media process is not started without its lockdown; nothing was started",
            ));
        }
        // The same holds for the compiler (issue #1990): without its lockdown nothing holds
        // its limits.
        if kind == ChildKind::Compiler && !has_media {
            return Err(StartError::new(
                kind,
                io::ErrorKind::Unsupported,
                "this system has no compiler process yet; nothing was started",
            ));
        }
        if kind == ChildKind::Compiler && confinement == Confinement::Open {
            return Err(StartError::new(
                kind,
                io::ErrorKind::InvalidInput,
                "a compiler process is not started without its lockdown; nothing was started",
            ));
        }
        let lockdown = match (confinement, &self.lockdown) {
            (Confinement::Open, _) => None,
            (Confinement::LockedDown, Some(lockdown)) => Some(lockdown),
            (Confinement::LockedDown, None) => {
                return Err(StartError::new(
                    kind,
                    io::ErrorKind::Unsupported,
                    "a lockdown was asked for (the --sandbox option), and this build has none \
                     for this system yet; nothing was started",
                ));
            },
        };

        let mut meeting = Meeting::<P>::new().map_err(|error| {
            StartError::new(
                kind,
                error.kind(),
                format!("the connection point for it could not be made ({error})"),
            )
        })?;

        let program = match &self.program {
            Some(program) => program.clone(),
            None => std::env::current_exe().map_err(|error| {
                StartError::new(
                    kind,
                    error.kind(),
                    format!("the path of the program to run for it is not known ({error})"),
                )
            })?,
        };
        let mut command = Command::new(&program);
        command.arg(CONTENT_PROCESS_ARGUMENT).arg(meeting.token());
        // Only what is on the list, and before the lockdown adds what it has to say.
        set_child_environment(&mut command, confinement);
        // No standard stream of this process (issue #936): each child writes to pipes of its
        // own. Before `prepare`, so that a test's lockdown can send a child's output elsewhere.
        let pipes = Pipes::new(&mut command).map_err(|error| {
            StartError::new(
                kind,
                error.kind(),
                format!("the pipes for its output could not be made ({error})"),
            )
        })?;
        // Also before `prepare`, which may hand the child a descriptor (issue #935).
        lifetime::close_other_descriptors(&mut command);
        if let Some(lockdown) = lockdown {
            lockdown.prepare(kind, &mut command).map_err(|error| {
                StartError::new(
                    kind,
                    error.kind(),
                    format!("the lockdown could not prepare it ({error})"),
                )
            })?;
        }

        // After `prepare`, which may say which descriptors the child keeps (issue #2797).
        let trace = crate::crash_trace::pipe_if_watched(&mut command).map_err(|error| {
            StartError::new(
                kind,
                error.kind(),
                format!("the pipe for its crash trace could not be made ({error})"),
            )
        })?;

        // After `prepare` too: a lockdown that gives the child nothing to read does not take the
        // pipe away.
        let pipes = match &self.sound {
            Some(sound) => pipes.with_sound(&mut command, sound).map_err(|error| {
                StartError::new(
                    kind,
                    error.kind(),
                    format!("the pipe for its sound could not be given to it ({error})"),
                )
            })?,
            None => pipes,
        };

        // Tie the child's life to this process's, whatever happens to this one (issue #87).
        lifetime::before_spawn(&mut command);

        // A lockdown may have to start the child itself (`Lockdown::start`): on Windows the
        // token, the handles that are inherited and the policies are given when a process is
        // made. Without a lockdown a child on Windows is given its written list of handles too
        // (issue #1066).
        let started = meeting.spawn(&mut command, |command, inherited| {
            #[cfg(windows)]
            let inherited = &pipes.add_to(inherited);
            #[cfg(windows)]
            let inherited = &match &trace {
                Some(trace) => inherited.clone().with_handle(trace.for_child()),
                None => inherited.clone(),
            };
            match lockdown {
                Some(lockdown) => lockdown.start(kind, command, inherited),
                None => start_unconfined(kind, command, inherited),
            }
        });
        // The command holds this process's copies of the child's ends of the pipes. They go now,
        // so that each pipe closes when the child ends.
        drop(command);
        let mut process = started.map_err(|error| {
            StartError::new(
                kind,
                error.kind(),
                format!(
                    "the program {} could not be run ({error})",
                    program.display()
                ),
            )
        })?;
        lifetime::after_spawn(&process);
        process.set_thread_limit(lockdown.and_then(|lockdown| lockdown.thread_limit(kind)));
        match pipes.forward(kind, process.pid(), trace) {
            Ok(output) => process.set_output(output),
            Err(error) => {
                process.kill();
                return Err(StartError::new(
                    kind,
                    error.kind(),
                    format!("the threads that read its output could not be started ({error})"),
                ));
            },
        }

        // From here the child exists, and every way out ends it.
        match self.finish_start(&mut process, meeting, lockdown, payload) {
            Ok(()) => Ok(process),
            Err(error) => {
                process.kill();
                Err(error)
            },
        }
    }

    fn finish_start<P: Payload>(
        &self,
        process: &mut ChildProcess,
        mut meeting: Meeting<P>,
        lockdown: Option<&Arc<dyn Lockdown>>,
        payload: P,
    ) -> Result<(), StartError> {
        let kind = process.kind();
        meeting.child_exists(process).map_err(|error| {
            StartError::new(
                kind,
                error.kind(),
                format!(
                    "handles cannot be passed to and from process {} ({error})",
                    process.pid()
                ),
            )
        })?;
        if let Some(lockdown) = lockdown {
            lockdown.adopt(kind, process).map_err(|error| {
                StartError::new(
                    kind,
                    error.kind(),
                    format!(
                        "the lockdown could not take hold of process {} ({error})",
                        process.pid()
                    ),
                )
            })?;
        }

        let (receiver, sender) = self.wait_for_connection(meeting, process)?;
        let confinement = match lockdown {
            Some(_) => Confinement::LockedDown,
            None => Confinement::Open,
        };
        send(&sender, ToChild::Begin { kind, confinement }, process)?;
        if lockdown.is_some() {
            // The payload is not even serialised until the child has said that it is locked down.
            self.wait_for_step(&receiver, process, Step::LockedDown)?;
        }
        send(&sender, ToChild::Payload(payload), process)?;
        self.wait_for_step(&receiver, process, Step::Started)
    }

    /// Wait for a child to speak for the first time. The thread that waits cannot be stopped from
    /// outside. On Windows it ends when the child does, because the child holds the only sending
    /// end of its first channel; elsewhere, if the child never connects, it ends with the
    /// process.
    fn wait_for_connection<P: Payload>(
        &self,
        meeting: Meeting<P>,
        process: &mut ChildProcess,
    ) -> Result<Connection<P>, StartError> {
        let kind = process.kind();
        let (result_sender, result_receiver) = channel();
        thread::Builder::new()
            .name("ChildProcessAccept".to_owned())
            .spawn(move || {
                let _ = result_sender.send(meeting.accept());
            })
            .map_err(|error| {
                StartError::new(
                    kind,
                    error.kind(),
                    format!("the thread that waits for it could not be started ({error})"),
                )
            })?;

        let mut patience = Patience::new(self.start_timeout, Instant::now());
        loop {
            match result_receiver.recv_timeout(POLL_INTERVAL) {
                Ok(Ok(Accepted {
                    from_child,
                    first_message: FromChild::Connected(from_the_child),
                    to_child,
                })) => {
                    // The channel on which the child is told things was made by exactly one
                    // of the two: by this process on Windows, where the child inherited its
                    // receiving end, and by the child elsewhere, which then sent its sending
                    // end in this message.
                    return match (to_child, from_the_child) {
                        (Some(sender), None) | (None, Some(sender)) => Ok((from_child, sender)),
                        (Some(_), Some(_)) => Err(StartError::new(
                            kind,
                            io::ErrorKind::InvalidData,
                            format!(
                                "process {} sent a channel on which to be told things, and it \
                                 inherited one",
                                process.pid()
                            ),
                        )),
                        (None, None) => Err(StartError::new(
                            kind,
                            io::ErrorKind::InvalidData,
                            format!(
                                "process {} sent no channel on which to be told things",
                                process.pid()
                            ),
                        )),
                    };
                },
                Ok(Ok(Accepted {
                    first_message: FromChild::Failed(reason),
                    ..
                })) => {
                    return Err(StartError::new(
                        kind,
                        io::ErrorKind::ConnectionAborted,
                        format!("process {} could not connect ({reason})", process.pid()),
                    ));
                },
                Ok(Ok(_)) => {
                    return Err(StartError::new(
                        kind,
                        io::ErrorKind::InvalidData,
                        format!("process {} sent a message out of turn", process.pid()),
                    ));
                },
                Ok(Err(error)) => {
                    // The first channel closed without a message. On Windows that is how a
                    // child that has ended is seen first, so say how it ended if that can be
                    // read within a moment.
                    let closed = Instant::now();
                    let status = loop {
                        match process.exit_status() {
                            Some(status) => break Some(status),
                            None if closed.elapsed() >= END_AFTER_CLOSE => break None,
                            None => thread::sleep(POLL_INTERVAL / 10),
                        }
                    };
                    let reason = match status {
                        Some(status) => format!(
                            "process {} ended before it could connect ({status})",
                            process.pid()
                        ),
                        None => format!("process {} did not connect ({error})", process.pid()),
                    };
                    return Err(StartError::new(
                        kind,
                        io::ErrorKind::ConnectionAborted,
                        reason,
                    ));
                },
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(StartError::new(
                        kind,
                        io::ErrorKind::ConnectionAborted,
                        format!("the thread that waits for process {} ended", process.pid()),
                    ));
                },
                Err(RecvTimeoutError::Timeout) => {},
            }
            self.check_is_starting(process, &mut patience, "connect")?;
        }
    }

    /// Wait for a child to say that it has finished a step. A child that locks itself down can
    /// fail here and end, because it is the child itself that enters its lockdown; its end closes
    /// the channel and is seen at once.
    fn wait_for_step<P: Payload>(
        &self,
        receiver: &IpcReceiver<FromChild<P>>,
        process: &mut ChildProcess,
        step: Step,
    ) -> Result<(), StartError> {
        let kind = process.kind();
        let mut patience = Patience::new(self.start_timeout, Instant::now());
        loop {
            match receiver.try_recv_timeout(POLL_INTERVAL) {
                Ok(FromChild::LockedDown) if step == Step::LockedDown => return Ok(()),
                Ok(FromChild::Started) if step == Step::Started => return Ok(()),
                Ok(FromChild::Failed(reason)) => {
                    return Err(StartError::new(
                        kind,
                        io::ErrorKind::ConnectionAborted,
                        format!(
                            "process {} could not {} ({reason})",
                            process.pid(),
                            step.verb()
                        ),
                    ));
                },
                Ok(_) => {
                    return Err(StartError::new(
                        kind,
                        io::ErrorKind::InvalidData,
                        format!("process {} sent a message out of turn", process.pid()),
                    ));
                },
                Err(TryRecvError::Empty) => {},
                Err(TryRecvError::IpcError(error)) => {
                    return Err(StartError::new(
                        kind,
                        io::ErrorKind::ConnectionAborted,
                        format!(
                            "process {} ended before it could {} ({error})",
                            process.pid(),
                            step.verb()
                        ),
                    ));
                },
            }
            self.check_is_starting(process, &mut patience, step.verb())?;
        }
    }

    /// Look at a child that has not yet finished a step of its start: an error if it has ended, or
    /// if `patience` has run out.
    fn check_is_starting(
        &self,
        process: &mut ChildProcess,
        patience: &mut Patience,
        step: &str,
    ) -> Result<(), StartError> {
        let kind = process.kind();
        if let Some(status) = process.exit_status() {
            return Err(StartError::new(
                kind,
                io::ErrorKind::ConnectionAborted,
                format!(
                    "process {} ended before it could {step} ({status})",
                    process.pid()
                ),
            ));
        }
        if patience.has_run_out(Instant::now()) {
            return Err(StartError::new(
                kind,
                io::ErrorKind::TimedOut,
                format!(
                    "process {} did not {step} within {} seconds",
                    process.pid(),
                    self.start_timeout.as_secs()
                ),
            ));
        }
        Ok(())
    }
}

/// What is left of the time that a child has for one step of its start.
struct Patience {
    left: Duration,
    last_look: Instant,
}

impl Patience {
    fn new(time: Duration, now: Instant) -> Patience {
        Patience {
            left: time,
            last_look: now,
        }
    }

    /// Count the time since the last look, [`LOOK_COUNTS_AT_MOST`] at most.
    fn has_run_out(&mut self, now: Instant) -> bool {
        let passed = now.saturating_duration_since(self.last_look);
        self.left = self.left.saturating_sub(passed.min(LOOK_COUNTS_AT_MOST));
        self.last_look = now;
        self.left.is_zero()
    }
}

/// The pipes that a child writes to, from before it is started until they are read.
struct Pipes {
    output: PipeReader,
    error: PipeReader,
    /// The child's ends, for the making of a process on Windows, which does not see what the
    /// command says about them.
    #[cfg(windows)]
    for_child: [PipeWriter; 2],
    /// As `for_child`: the pipe of the sound, if the child is given one.
    #[cfg(windows)]
    sound: Option<PipeWriter>,
}

impl Pipes {
    /// Make the pipes, and give `command` their writing ends and nothing to read from.
    fn new(command: &mut Command) -> io::Result<Pipes> {
        let (output, output_end) = io::pipe()?;
        let (error, error_end) = io::pipe()?;
        #[cfg(windows)]
        let for_child = [output_end.try_clone()?, error_end.try_clone()?];
        command
            .stdin(Stdio::null())
            .stdout(output_end)
            .stderr(error_end);
        #[cfg(windows)]
        crate::windows::keep_standard_handles_and_console(command);
        Ok(Pipes {
            output,
            error,
            #[cfg(windows)]
            for_child,
            #[cfg(windows)]
            sound: None,
        })
    }

    /// Give `command` a copy of `sound` as its standard input.
    #[cfg_attr(not(windows), allow(unused_mut))]
    fn with_sound(mut self, command: &mut Command, sound: &PipeWriter) -> io::Result<Pipes> {
        command.stdin(sound.try_clone()?);
        #[cfg(windows)]
        {
            self.sound = Some(sound.try_clone()?);
        }
        Ok(self)
    }

    /// `inherited`, with the child's ends of the pipes named.
    #[cfg(windows)]
    fn add_to(&self, inherited: &Inherited) -> Inherited {
        let [output, error] = &self.for_child;
        inherited
            .clone()
            .with_output(output.as_raw_handle(), error.as_raw_handle())
            .with_input(self.sound.as_ref().map(AsRawHandle::as_raw_handle))
    }

    /// Close this process's copies of the child's ends, and pass on what the child writes.
    fn forward(self, kind: ChildKind, pid: u32, trace: Option<TracePipe>) -> io::Result<Output> {
        let trace = trace.map(TracePipe::into_reader);
        Output::forward(kind, pid, self.output, self.error, trace)
    }
}

fn send<P: Payload>(
    sender: &IpcSender<ToChild<P>>,
    message: ToChild<P>,
    process: &ChildProcess,
) -> Result<(), StartError> {
    sender.send(message).map_err(|error| {
        StartError::new(
            process.kind(),
            io::ErrorKind::BrokenPipe,
            format!(
                "process {} could not be sent its data ({error})",
                process.pid()
            ),
        )
    })
}

#[cfg(test)]
mod patience_tests {
    use std::time::{Duration, Instant};

    use super::{LOOK_COUNTS_AT_MOST, POLL_INTERVAL, Patience};

    #[test]
    fn a_child_that_is_looked_at_in_time_has_the_whole_time_and_no_more() {
        let mut now = Instant::now();
        let mut patience = Patience::new(POLL_INTERVAL * 3, now);
        for _ in 0..2 {
            now += POLL_INTERVAL;
            assert!(!patience.has_run_out(now));
        }
        now += POLL_INTERVAL;
        assert!(patience.has_run_out(now));
    }

    #[test]
    fn a_time_in_which_the_launcher_did_not_run_counts_as_one_look() {
        let mut now = Instant::now();
        let mut patience = Patience::new(Duration::from_secs(15), now);
        now += Duration::from_secs(3600);
        assert!(!patience.has_run_out(now));
        assert_eq!(patience.left, Duration::from_secs(15) - LOOK_COUNTS_AT_MOST);
    }
}
