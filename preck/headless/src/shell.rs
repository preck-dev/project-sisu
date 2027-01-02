// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Starts and stops servoshell with no window and a WebDriver server, in a profile of its own.
//!
//! # Isolation
//!
//! Every [`Shell`] is a new operating-system process with its own throw-away profile directory.
//! Nothing is read from, or written to, the user's own profile:
//!
//! * `--temporary-storage` tells servoshell to keep no storage or cache on disk;
//! * `--config-dir` points at a directory inside the profile;
//! * `HOME` and the XDG (and Windows) directory variables point inside the profile too, so
//!   that no default location outside it is reached;
//! * the whole profile is deleted when the shell is dropped.
//!
//! Cookies, local storage and the HTTP cache of the engine live in memory in the process, so a
//! new process starts with none of them.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

use tempfile::TempDir;

use crate::error::{Error, Result, ResultExt};
use crate::webdriver::Client;

/// The environment variable that names the servoshell to run.
pub const SERVOSHELL_ENV: &str = "PRECK_SERVOSHELL";

/// The refusals of the test lockdown that the shells of this program have logged and that nobody
/// has taken yet (see [`take_refusals`]).
static REFUSALS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Every refusal of the test lockdown (issue #92) that the runs of this program have logged since
/// the last call, as the lines of servoshell's log that say them, and forget them. A shell logs
/// them when it is dropped. The smoke test asks at its end, because with `--sandbox` it requires
/// that there were none (issue #94, `docs/design/process-other-files.md`).
pub fn take_refusals() -> Vec<String> {
    REFUSALS
        .lock()
        .map(|mut refusals| std::mem::take(&mut *refusals))
        .unwrap_or_default()
}

/// The refusals of the first process (issue #95) that the shells of this program have logged and
/// that nobody has taken yet (see [`take_broker_refusals`]).
static BROKER_REFUSALS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The first messages that passed on each channel of a worker's manager, and the pages that the
/// first process let the manager forget, as the runs of this program have logged them and nobody
/// has taken yet (see [`take_broker_passes`]).
static BROKER_PASSES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The lines that say that a message of a worker's manager passed on a channel of its own
/// (`preck-broker: content process <name>: first message passed on <channel>`) that the runs of
/// this program have logged since the last call, and forget them. A manager's channels are its
/// own gates when the first process made them so (check 37); a gate that was never put in place
/// refuses nothing and passes nothing under the manager's name, so these lines are how the smoke
/// test tells that the manager's channels are the gates. The lines that say that the manager let
/// go of a closed page (`preck-broker: content process <name>: released page <pipeline>`) are
/// taken with them.
pub fn take_broker_passes() -> Vec<String> {
    BROKER_PASSES
        .lock()
        .map(|mut passes| std::mem::take(&mut *passes))
        .unwrap_or_default()
}

/// The lines of a servoshell log that say that a message passed on a channel of a worker's
/// manager for the first time, or that the manager let go of a page that was closed.
pub fn broker_passes_in(log: &str) -> Vec<String> {
    log.lines()
        .filter(|line| {
            line.starts_with("preck-broker: content process ") &&
                (line.contains(": first message passed on ") ||
                    line.contains(": released page "))
        })
        .map(str::to_owned)
        .collect()
}

/// Every refusal of the first process that the runs of this program have logged since the last
/// call, as the lines of servoshell's log that say them
/// (`preck-broker: content process <id>: refused <channel>::<message>: <why>`), and forget them.
/// A shell logs them when it is dropped. The smoke test asks at its end, because it requires that
/// no page asked for what its process does not hold (`docs/design/process-broker.md`).
pub fn take_broker_refusals() -> Vec<String> {
    BROKER_REFUSALS
        .lock()
        .map(|mut refusals| std::mem::take(&mut *refusals))
        .unwrap_or_default()
}

/// Put refusals back that [`take_broker_refusals`] took, ahead of any that came since. A check
/// that refuses on purpose takes what came before it, runs, takes its own, and puts the rest back.
pub fn give_back_broker_refusals(lines: Vec<String>) {
    if let Ok(mut refusals) = BROKER_REFUSALS.lock() {
        refusals.splice(0..0, lines);
    }
}

/// The lines of a servoshell log that say that the first process refused a content process
/// something. The line that says that a process's refusals are no longer logged is not one.
pub fn broker_refusals_in(log: &str) -> Vec<String> {
    log.lines()
        .filter(|line| {
            line.starts_with("preck-broker: content process ") && line.contains(": refused ")
        })
        .map(str::to_owned)
        .collect()
}

/// The lines of [`trouble_in`] of the shells of this program that have ended and that nobody has
/// taken yet (see [`take_trouble`]).
static TROUBLE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What [`trouble_in`] found in the logs of the shells that have ended since the last call, and
/// forget it. A shell reads its log before it is asked to end, or when it is dropped. The smoke
/// test asks after each check, and says it if the check failed (issue #1882).
pub fn take_trouble() -> Vec<String> {
    TROUBLE
        .lock()
        .map(|mut lines| std::mem::take(&mut *lines))
        .unwrap_or_default()
}

/// What `RUST_LOG` is in the runs of the smoke test: warnings, and who closes a web view and how
/// a process ended (#1882). Without it servoshell logs errors only, and a check that fails says
/// nothing about a content process that ended.
pub const PAGE_LOG: &str = "warn,preck::window=info";

/// How many lines of [`trouble_in`] a report has at most: the last ones.
const TROUBLE_LINES: usize = 200;

/// How many lines of a stack [`trouble_in`] takes after a signal: the first ones. A frame is often
/// two lines, and the first ten frames of servoshell's trace are those of its crash handler.
const STACK_LINES: usize = 120;

/// The mark of the process that wrote a line of a servoshell log, and what it wrote. The mark is
/// empty for the first process; `preck/process` puts one before what the others write.
fn writer_of(line: &str) -> (&str, &str) {
    let marked = ["[content ", "[worker ", "[media "]
        .iter()
        .any(|mark| line.starts_with(mark));
    match line.find("] ") {
        Some(end) if marked => line.split_at(end + 2),
        _ => ("", line),
    }
}

/// The lines of a servoshell log that can say why a page was lost: warnings and errors, who closed
/// a web view, panics, and signals with their stacks, of the engine and of its other processes.
pub fn trouble_in(log: &str) -> Vec<String> {
    // The processes whose stack is being read, with how many lines are still taken of each.
    let mut stacks: HashMap<&str, usize> = HashMap::new();
    let mut lines: Vec<String> = log
        .lines()
        .filter(|line| {
            let (writer, text) = writer_of(line);
            if text.contains("Caught signal") {
                stacks.insert(writer, STACK_LINES);
                return true;
            }
            // The lines of a stack are indented; other processes may write between them.
            if let Some(left) = stacks.get_mut(writer) {
                if text.starts_with(' ') && *left > 0 {
                    *left -= 1;
                    return true;
                }
                stacks.remove(writer);
            }
            // A window that keeps drawing repeats this one, and it would push out the rest.
            !line.contains("] Cropping texture upload ") &&
                // servoshell writes a panic as `message (thread x, at file:line)`.
                [" WARN ", " ERROR ", " preck::window]", "panicked at", " (thread "]
                    .iter()
                    .any(|sign| line.contains(sign))
        })
        .map(str::to_owned)
        .collect();
    lines.drain(..lines.len().saturating_sub(TROUBLE_LINES));
    lines
}

/// The variable that makes the engine say where its WebDriver server listens, and how the line
/// that says it starts (`components/webdriver_server`).
const ANNOUNCE_WEBDRIVER_VARIABLE: &str = "PRECK_WEBDRIVER_ANNOUNCE";
const WEBDRIVER_LISTENING: &str = "preck-webdriver: listening on ";
/// What the engine logs when it cannot have the port of its WebDriver server.
const WEBDRIVER_NOT_STARTED: &str = "Unable to start WebDriver HTTP server";

/// The port in the line of `log` with which the engine says where its WebDriver server listens.
/// Only a whole line counts: the engine may be in the middle of writing it. What content
/// processes write is passed on behind a mark, so it does not begin like this.
fn announced_port(log: &str) -> Option<u16> {
    log.split_inclusive('\n')
        .filter_map(|line| line.strip_suffix('\n'))
        .filter_map(|line| line.trim_end().strip_prefix(WEBDRIVER_LISTENING))
        .find_map(|address| address.parse::<SocketAddr>().ok())
        .map(|address| address.port())
}

/// How the shell is started.
#[derive(Clone, Debug)]
pub struct ShellOptions {
    /// The servoshell program. When `None`: `$PRECK_SERVOSHELL`, or the servoshell that sits in
    /// the same directory as this program.
    pub servoshell: Option<PathBuf>,
    /// Width and height of the page area, in pixels.
    pub window_size: (u32, u32),
    /// Keep the profile in this directory instead of a throw-away one. This turns the isolation
    /// off: the state of one run is then seen by the next run that uses the same directory. It
    /// exists to check that the isolation tests can see a leak.
    pub profile_dir: Option<PathBuf>,
    /// The port of the WebDriver server. When `None`, the engine takes a free one itself.
    pub port: Option<u16>,
    /// The address the WebDriver server listens on. The loopback address by default. Any other
    /// address makes the server, which has no password, reachable from other machines.
    pub listen: IpAddr,
    /// How long to wait for the WebDriver server to come up.
    pub start_timeout: Duration,
    /// Run page content in content processes of its own (servoshell's `--multiprocess`),
    /// not in threads of the one servoshell process. On by default; `--single-process` turns it
    /// off.
    pub multiprocess: bool,
    /// Ask for the test lockdown of content processes (servoshell's `--sandbox`, issue #92). On
    /// Linux a content process then cannot open files, make sockets or start programs, and its
    /// standard error, which is servoshell's log, says what it asked for. On Windows it runs
    /// under the pieces of the Windows lockdown that are turned on (issue #270). It needs
    /// `multiprocess`. Off by default.
    pub sandbox: bool,
    /// Start servoshell with this soft limit on open descriptors (Linux), as a desktop gives a
    /// program (1,024), instead of the limit that this program has. The hard limit is not
    /// changed. For the check that the first process raises its own limit (#511).
    pub descriptor_limit: Option<u64>,
    /// Variables added to servoshell's environment, after those that this program sets itself.
    /// Empty by default.
    pub environment: Vec<(String, String)>,
    /// Preferences added to those that this program sets itself, each as `name=value`
    /// (servoshell's `--pref`). Empty by default.
    pub preferences: Vec<String>,
}

impl Default for ShellOptions {
    fn default() -> Self {
        ShellOptions {
            servoshell: None,
            window_size: (1024, 740),
            profile_dir: None,
            port: None,
            listen: IpAddr::V4(Ipv4Addr::LOCALHOST),
            start_timeout: Duration::from_secs(60),
            multiprocess: true,
            sandbox: false,
            descriptor_limit: None,
            environment: Vec::new(),
            preferences: Vec::new(),
        }
    }
}

/// A running servoshell. It is stopped, and its profile deleted, when this value is dropped.
pub struct Shell {
    child: Option<Child>,
    port: u16,
    listen: IpAddr,
    multiprocess: bool,
    sandbox: bool,
    log_path: PathBuf,
    /// Whether the lines for [`take_trouble`] have been read from the log.
    trouble_kept: bool,
    _scratch: TempDir,
}

impl Shell {
    /// Starts servoshell and waits until its WebDriver server answers.
    pub fn start(options: &ShellOptions) -> Result<Shell> {
        let program = find_servoshell(options.servoshell.as_deref())?;
        let scratch = tempfile::Builder::new()
            .prefix("preck-headless-")
            .tempdir()
            .context("cannot create a directory for the run")?;
        let profile = match &options.profile_dir {
            Some(dir) => dir.clone(),
            None => scratch.path().join("profile"),
        };
        let mut env_dirs = Vec::new();
        for name in ["home", "config", "data", "cache", "state"] {
            let dir = profile.join(name);
            fs::create_dir_all(&dir).context(format!("cannot create {}", dir.display()))?;
            env_dirs.push((name, dir));
        }
        let dir_of = |name: &str| -> PathBuf {
            env_dirs
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, dir)| dir.clone())
                .unwrap_or_default()
        };

        // 0: the engine asks the system for a port while it binds. A port that this program
        // looked for first could be taken before the engine has it (issue #1371).
        let port = options.port.unwrap_or(0);
        let log_path = scratch.path().join("servoshell.log");
        let log = fs::File::create(&log_path)?;

        let mut command = Command::new(&program);
        command
            .arg("--headless")
            .arg(format!("--webdriver={port}"))
            .arg("--webdriver-address")
            .arg(options.listen.to_string())
            .arg("--window-size")
            .arg(format!(
                "{}x{}",
                options.window_size.0, options.window_size.1
            ))
            .arg("--config-dir")
            .arg(dir_of("config"))
            // As in the browser window: sites stay empty without it (issue #656).
            .arg("--pref")
            .arg("dom_intersection_observer_enabled")
            // Sites do not show dialogues and menus without it (issue #663).
            .arg("--pref")
            .arg("dom_web_animations_enabled")
            // Without `document.fonts.load` a site's page stays empty (issue #2078).
            .arg("--pref")
            .arg("dom_fontface_enabled")
            // Without it a bar's text lies on the page's text (issue #2758).
            .arg("--pref")
            .arg("layout_css_backdrop_filter_enabled");
        for preference in &options.preferences {
            command.arg("--pref").arg(preference);
        }
        if options.profile_dir.is_none() {
            command.arg("--temporary-storage");
        }
        if options.multiprocess {
            command.arg("--multiprocess");
        }
        if options.sandbox {
            command.arg("--sandbox");
            // Only the developer builds' mode that writes the calls down sees a file that the
            // lockdown's rule over paths keeps from a content process (issue #938).
            #[cfg(target_os = "linux")]
            if std::env::var_os(LOG_VARIABLE).is_none() {
                command.env(LOG_VARIABLE, FILES_MODE);
            }
        }
        command
            .arg("about:blank")
            // The first process says which channel of each content process passed a message
            // (`preck_broker::ANNOUNCE_PASSES_VARIABLE`); the smoke test looks for the lines.
            .env("PRECK_BROKER_ANNOUNCE", "1")
            // The smoke test reads which origin a worker's manager is for and why a message was
            // refused, which the first process writes only when asked (issue #2018).
            .env("PRECK_BROKER_ADDRESSES", "1")
            .env(ANNOUNCE_WEBDRIVER_VARIABLE, "1")
            .env("HOME", dir_of("home"))
            .env("USERPROFILE", dir_of("home"))
            .env("XDG_CONFIG_HOME", dir_of("config"))
            .env("XDG_DATA_HOME", dir_of("data"))
            .env("XDG_CACHE_HOME", dir_of("cache"))
            .env("XDG_STATE_HOME", dir_of("state"))
            .env("APPDATA", dir_of("config"))
            .env("LOCALAPPDATA", dir_of("data"))
            .envs(options.environment.iter().cloned())
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log));
        stop_with_parent(&mut command, options.descriptor_limit);
        let child = command
            .spawn()
            .context(format!("cannot start {}", program.display()))?;

        let mut shell = Shell {
            child: Some(child),
            port,
            listen: options.listen,
            multiprocess: options.multiprocess,
            sandbox: options.sandbox,
            log_path,
            trouble_kept: false,
            _scratch: scratch,
        };
        shell.wait_until_ready(options.start_timeout)?;
        Ok(shell)
    }

    /// The `host:port` that a client on this machine connects to. When the server listens on
    /// all interfaces, that is the loopback address of the same family.
    pub fn address(&self) -> String {
        let host = match self.listen {
            IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            other => other,
        };
        SocketAddr::new(host, self.port).to_string()
    }

    /// The address that the WebDriver server is really bound to, as `host:port`. On Linux it is
    /// read from the kernel's list of listening sockets, not taken from what was asked for. On
    /// other systems, or if the socket is not in the list, it is the address that servoshell was
    /// asked to bind, which the readiness check has connected to.
    pub fn bound_address(&self) -> String {
        let found = listening_addresses(self.port);
        if found.is_empty() {
            SocketAddr::new(self.listen, self.port).to_string()
        } else {
            found
                .iter()
                .map(SocketAddr::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        }
    }

    /// Whether the server is bound to an address that other machines can reach: anything but a
    /// loopback address.
    pub fn is_exposed(&self) -> bool {
        !self.listen.is_loopback()
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The process ids of the engine's content processes: the children of servoshell that it
    /// started with `--content-process`. There are none when the engine runs in one process.
    ///
    /// Linux reads `/proc` and Windows asks PowerShell. On other systems this is an error, so
    /// that a check cannot pass without having looked.
    pub fn content_processes(&self) -> Result<Vec<u32>> {
        match &self.child {
            Some(child) => content_processes_of(child.id()),
            None => Ok(Vec::new()),
        }
    }

    /// The process id of servoshell, the engine's first process, while it runs.
    pub fn engine_process(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// The process ids of the content processes that have written the start line of the test
    /// lockdown to the log so far (`preck-lockdown: content process 4242: open, socket and exec
    /// are refused ...`, written by `LinuxLockdown::enter` before the process is told anything).
    #[cfg(target_os = "linux")]
    pub fn content_processes_locked_down(&self) -> Vec<u32> {
        lockdown_started_in(&fs::read_to_string(&self.log_path).unwrap_or_default())
    }

    /// The content processes that have no line in the log to say that their refused files are
    /// written down, or nothing if another mode than that one was asked for in the environment.
    /// A release build has no such mode, so there each process is named.
    #[cfg(target_os = "linux")]
    pub fn without_the_log_of_files(&self, content: &[u32]) -> Vec<u32> {
        if std::env::var_os(LOG_VARIABLE).is_some_and(|mode| mode != FILES_MODE) {
            return Vec::new();
        }
        let written = files_written_for(&fs::read_to_string(&self.log_path).unwrap_or_default());
        content
            .iter()
            .copied()
            .filter(|pid| !written.contains(pid))
            .collect()
    }

    /// Puts the lines of the log that can say why a page was lost where [`take_trouble`] finds
    /// them; see [`trouble_in`]. Only the first call does.
    fn keep_trouble(&mut self) {
        if std::mem::replace(&mut self.trouble_kept, true) {
            return;
        }
        let lines = trouble_in(&fs::read_to_string(&self.log_path).unwrap_or_default());
        if let Ok(mut trouble) = TROUBLE.lock() {
            trouble.extend(lines);
        }
    }

    /// What servoshell has written to its output so far (the last 4000 characters).
    pub fn log_tail(&self) -> String {
        let text = fs::read_to_string(&self.log_path).unwrap_or_default();
        let start = text.len().saturating_sub(4000);
        let start = (start..=text.len())
            .find(|&index| text.is_char_boundary(index))
            .unwrap_or(text.len());
        text[start..].to_owned()
    }

    /// Waits until the process ends. Returns `true` if it did within `timeout`.
    pub fn wait_for_exit(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            match self.child.as_mut().map(Child::try_wait) {
                Some(Ok(None)) => {},
                _ => return true,
            }
            if Instant::now() >= deadline {
                return false;
            }
            sleep(Duration::from_millis(50));
        }
    }

    fn wait_until_ready(&mut self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(child) = self.child.as_mut() &&
                let Ok(Some(status)) = child.try_wait()
            {
                return Err(Error::new(format!(
                    "servoshell ended before its WebDriver server was ready ({status}). Its output:\n{}",
                    self.log_tail()
                )));
            }
            // Nothing is asked of a port before this engine has said that it listens there:
            // on a port that is taken, another engine would answer (issue #1371).
            let log = fs::read_to_string(&self.log_path).unwrap_or_default();
            if let Some(port) = announced_port(&log) {
                self.port = port;
                let mut client = Client::new(self.address(), false);
                if client.ready().is_ok() {
                    return Ok(());
                }
            }
            if log.contains(WEBDRIVER_NOT_STARTED) {
                return Err(Error::new(format!(
                    "servoshell could not start its WebDriver server on port {}. Its output:\n{}",
                    self.port,
                    self.log_tail()
                )));
            }
            if Instant::now() >= deadline {
                return Err(Error::new(format!(
                    "servoshell's WebDriver server did not come up within {} s. Its output:\n{}",
                    timeout.as_secs(),
                    self.log_tail()
                )));
            }
            sleep(Duration::from_millis(100));
        }
    }

    /// Stops servoshell: asks it to exit through WebDriver, and kills it if it does not.
    pub fn stop(mut self, client: &mut Client) {
        // Before the engine is asked to end: what it says while it ends must not push out what
        // happened before.
        self.keep_trouble();
        let asked = client.shutdown_server().is_ok();
        if !asked || !self.wait_for_exit(Duration::from_secs(10)) {
            self.kill();
        }
    }

    /// Kills servoshell at once, as a crash or `kill -9` would, and does nothing about its content
    /// processes. They are for the caller to look for: the engine is meant to take them with it
    /// (docs/design/process-split.md, gap G10). Unlike [`Shell::stop`], this does not end them
    /// afterwards.
    pub fn kill_engine_only(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            // A servoshell that is killed leaves its content processes running
            // (docs/design/process-split.md), so they are looked up first and ended after it.
            // Only where they can be listed and ended without another program: Linux.
            let content = if self.multiprocess && cfg!(target_os = "linux") {
                content_processes_of(child.id()).unwrap_or_default()
            } else {
                Vec::new()
            };
            let _ = child.kill();
            let _ = child.wait();
            for pid in content {
                end_process(pid);
            }
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.keep_trouble();
        self.kill();
        self.report_refusals();
    }
}

impl Shell {
    /// With the test lockdown on, say on standard error what it refused in this run: the lines of
    /// the log that begin with `preck-lockdown:` after the mark of a child
    /// (`[content 4242] `), and the panics that followed, since a refusal
    /// that the engine does not expect usually ends in one. They are the work list of issues #93
    /// and #94 (docs/design/process-lockdown-linux.md), so they must not be lost with the profile.
    fn report_refusals(&self) {
        if !self.sandbox && !self.multiprocess {
            return;
        }
        let text = fs::read_to_string(&self.log_path).unwrap_or_default();
        // What the first process refused a content process (issue #95): in every run in several
        // processes, locked down or not.
        if self.multiprocess {
            for line in broker_refusals_in(&text) {
                eprintln!("servoshell log: {line}");
                if let Ok(mut refusals) = BROKER_REFUSALS.lock() {
                    refusals.push(line);
                }
            }
            if let Ok(mut passes) = BROKER_PASSES.lock() {
                for line in broker_passes_in(&text) {
                    eprintln!("servoshell log: {line}");
                    passes.push(line);
                }
            }
        }
        if !self.sandbox {
            return;
        }
        // With PRECK_LOCKDOWN_STACKS set, the child also writes the stack of each refusal, one
        // frame to a line, ending in the address in brackets.
        let stacks = std::env::var_os("PRECK_LOCKDOWN_STACKS").is_some_and(|value| value != "0");
        for line in text.lines().filter(|line| {
            of_a_lockdown(line) ||
                // Developer builds, with PRECK_LOCKDOWN_LOG set (issue #935). The first process
                // writes these itself, so they have no mark of a child.
                line.starts_with("preck-lockdown-log:") ||
                line.contains("panicked at") ||
                (stacks && line.contains(" [0x"))
        }) {
            eprintln!("servoshell log: {line}");
            if is_a_refusal(line) &&
                let Ok(mut refusals) = REFUSALS.lock()
            {
                refusals.push(line.to_owned());
            }
        }
    }
}

/// The variable of the mode that writes down the calls of a locked-down child, and its value for
/// the files alone (`preck/process/src/lockdown_log.rs`).
#[cfg(target_os = "linux")]
const LOG_VARIABLE: &str = "PRECK_LOCKDOWN_LOG";
#[cfg(target_os = "linux")]
const FILES_MODE: &str = "files";

/// Whether `line` says that a content process was refused something: a lockdown's own line, or
/// the first process's line about a file that is not on the list of the rule over paths.
fn is_a_refusal(line: &str) -> bool {
    (of_a_lockdown(line) && (line.contains("was refused") || line.contains("that is enough"))) ||
        (line.starts_with("preck-lockdown-log: ") &&
            line.contains(": opened a file that is not listed: "))
}

/// The process ids of the content processes whose files the first process writes down, from
/// the lines of `log`.
#[cfg(target_os = "linux")]
fn files_written_for(log: &str) -> Vec<u32> {
    log.lines()
        .filter_map(|line| {
            line.strip_prefix("preck-lockdown-log: content process ")?
                .strip_suffix(": opens of files that are not listed are written")?
                .parse()
                .ok()
        })
        .collect()
}

/// Whether `line` is one that a lockdown wrote in a child. The first process passes a child's
/// lines on with a mark that names the child before them (issue #936): `[content 4242] ...`.
fn of_a_lockdown(line: &str) -> bool {
    of_a_child(line).is_some_and(|(_, _, text)| text.starts_with("preck-lockdown:"))
}

/// The kind of the process, its number and what it wrote, if `line` is one that the first process
/// passed on for a child.
fn of_a_child(line: &str) -> Option<(&str, u32, &str)> {
    let (mark, text) = line.strip_prefix('[')?.split_once("] ")?;
    let (kind, number) = mark.split_once(' ')?;
    matches!(kind, "content" | "worker" | "media").then_some((kind, number.parse().ok()?, text))
}

/// The process ids in the start lines of the test lockdown in `log`. A line counts when it is
/// marked as a content process's and goes on `preck-lockdown: content process <the same
/// number>: open, socket and exec are refused with EPERM and logged`, which is what
/// `LinuxLockdown::enter` (preck/process/src/linux.rs) writes, in one `write`, when a content
/// process is locked down. A worker's line does not count.
#[cfg(target_os = "linux")]
fn lockdown_started_in(log: &str) -> Vec<u32> {
    let mut found: Vec<u32> = log
        .lines()
        .filter_map(|line| {
            let (_, pid, text) = of_a_child(line).filter(|(kind, ..)| *kind == "content")?;
            let rest = text.strip_prefix("preck-lockdown: content process ")?;
            let (number, rest) = rest.split_once(": ")?;
            (number.parse() == Ok(pid) &&
                rest.starts_with("open, socket and exec are refused with EPERM and logged"))
            .then_some(pid)
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// Those of `pids` that are running content processes of an engine now. Used after an engine
/// was stopped, to see whether it left any behind.
pub fn running_content_processes(pids: &[u32]) -> Result<Vec<u32>> {
    if pids.is_empty() {
        return Ok(Vec::new());
    }
    running_among(pids)
}

#[cfg(target_os = "linux")]
fn content_processes_of(parent: u32) -> Result<Vec<u32>> {
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").context("cannot read /proc")? {
        let pid = entry
            .ok()
            .and_then(|entry| entry.file_name().to_str()?.parse::<u32>().ok());
        if let Some(pid) = pid &&
            running_content_process(pid) == Some(parent)
        {
            found.push(pid);
        }
    }
    found.sort_unstable();
    Ok(found)
}

#[cfg(target_os = "linux")]
fn running_among(pids: &[u32]) -> Result<Vec<u32>> {
    Ok(pids
        .iter()
        .copied()
        .filter(|&pid| running_content_process(pid).is_some())
        .collect())
}

/// The parent of process `pid`, if `pid` is a content process that is running (a process that
/// has ended and waits to be collected by its parent does not count).
#[cfg(target_os = "linux")]
fn running_content_process(pid: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (state, parent) = parse_stat(&stat)?;
    let command_line = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let is_content = command_line
        .split(|&byte| byte == 0)
        .any(|argument| argument == b"--content-process");
    (state != 'Z' && state != 'X' && is_content).then_some(parent)
}

/// The state letter and the parent's process id from the text of `/proc/<pid>/stat`, which looks
/// like `1234 (name of the program) S 1200 …`. The name may itself hold brackets and spaces.
#[cfg(any(target_os = "linux", test))]
fn parse_stat(stat: &str) -> Option<(char, u32)> {
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    let state = fields.next()?.chars().next()?;
    let parent = fields.next()?.parse().ok()?;
    Some((state, parent))
}

#[cfg(windows)]
pub(crate) fn content_processes_of(parent: u32) -> Result<Vec<u32>> {
    list_content_processes(&format!("ParentProcessId = {parent}"))
}

#[cfg(windows)]
fn running_among(pids: &[u32]) -> Result<Vec<u32>> {
    let filter: Vec<String> = pids
        .iter()
        .map(|pid| format!("ProcessId = {pid}"))
        .collect();
    list_content_processes(&filter.join(" OR "))
}

/// Asks PowerShell for the processes that match `filter` (in the query language of Windows'
/// management interface) and returns the content processes among them.
#[cfg(windows)]
fn list_content_processes(filter: &str) -> Result<Vec<u32>> {
    // One line for each process: its id, a tab, its command line.
    let script = format!(
        "Get-CimInstance Win32_Process -Filter '{filter}' | \
         ForEach-Object {{ [string]$_.ProcessId + [char]9 + $_.CommandLine }}"
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .output()
        .context("cannot run powershell to list the engine's processes")?;
    if !output.status.success() {
        return Err(Error::new(format!(
            "powershell could not list the engine's processes: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(parse_process_list(&String::from_utf8_lossy(&output.stdout)))
}

/// The ids of the content processes in lines of the form `<id><tab><command line>`.
#[cfg(any(windows, test))]
fn parse_process_list(lines: &str) -> Vec<u32> {
    lines
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, command_line)| command_line.contains("--content-process"))
        .filter_map(|(pid, _)| pid.trim().parse().ok())
        .collect()
}

#[cfg(not(any(target_os = "linux", windows)))]
fn content_processes_of(_parent: u32) -> Result<Vec<u32>> {
    Err(Error::new(
        "listing the engine's processes is not implemented on this system",
    ))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn running_among(_pids: &[u32]) -> Result<Vec<u32>> {
    Err(Error::new(
        "listing the engine's processes is not implemented on this system",
    ))
}

/// Ends the content processes among `pids` that are still running, at once. For a test that has
/// found some left behind: it must not leave them running on the machine.
pub fn end_content_processes(pids: &[u32]) {
    for &pid in pids {
        end_process(pid);
    }
}

/// The engine whose first process is `engine`: that process and its content processes.
#[cfg(target_os = "linux")]
pub fn processes_of_engine(engine: u32) -> Vec<u32> {
    let mut pids = vec![engine];
    pids.extend(content_processes_of(engine).unwrap_or_default());
    pids
}

/// Ends an engine that does not answer, at once: its content processes are looked up first, as in
/// [`Shell::kill`]. The [`Shell`] that started it still collects it.
#[cfg(target_os = "linux")]
pub fn end_engine(engine: u32) {
    for pid in processes_of_engine(engine) {
        end_process(pid);
    }
}

/// Ends a process at once. Only called for the processes of an engine that this program started.
#[cfg(unix)]
fn end_process(pid: u32) {
    // SAFETY: `kill` only sends a signal; it touches no memory of this program.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
}

#[cfg(windows)]
fn end_process(pid: u32) {
    // Stop-Process -Force ends the process at once, as `kill -9` does.
    let _ = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("Stop-Process -Id {pid} -Force -ErrorAction SilentlyContinue"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(any(unix, windows)))]
fn end_process(_pid: u32) {}

/// The pieces of the Windows lockdown that `--sandbox` puts on a content process
/// (`docs/design/process-lockdown-windows.md`, section 5.15).
///
/// This is this program's own copy of `preck_process::WindowsLockdown::TURNED_ON`. The smoke
/// test is no part of the engine, and says for itself what it expects to find on a content
/// process; a piece that is turned on or off in the engine is changed here in the same pull
/// request, or `smoke --sandbox` fails on Windows. To test a build whose engine makes no machine
/// code (Boa), this program is built with the feature `engine-makes-no-machine-code`, and the
/// copy then has `no-new-code`.
pub const WINDOWS_PIECES_TURNED_ON: &str = if cfg!(feature = "engine-makes-no-machine-code") {
    "lockdown,untrusted,job,job-ui,policies,no-new-code,no-win32k,system-fonts,no-child,\
     strict-handles,desktop"
} else {
    "lockdown,untrusted,job,job-ui,policies,no-win32k,system-fonts,no-child,strict-handles,desktop"
};

/// The integrity level of a content process under the pieces at low integrity, which are all
/// but `untrusted`. Medium, a user's programs, is `0x2000`, and high, an administrator's, is
/// `0x3000`.
pub const LOW_INTEGRITY: u32 = 0x1000;

/// The integrity level of a content process under the piece `untrusted`.
pub const UNTRUSTED_INTEGRITY: u32 = 0;

/// A mitigation policy that a piece of the Windows lockdown turns on, and that Windows reports
/// for a process: the piece, the policy by the name that `preck-process` gives it, the class to
/// ask Windows for (a `PROCESS_MITIGATION_POLICY`), and the bit of the answer that says that the
/// policy is on.
///
/// The piece `policies` also turns on two kinds of randomisation, which Windows reports as on
/// without it, and a policy of the heap, which Windows does not report; they are not here.
pub const WINDOWS_POLICIES_OF_PIECES: [(&str, &str, i32, u32); 10] = [
    ("policies", "images are always moved", 1, 0x2),
    ("policies", "no extension points", 6, 0x1),
    ("policies", "no images from other machines", 10, 0x1),
    ("policies", "no images with a low label", 10, 0x2),
    ("no-new-code", "no new machine code", 2, 0x1),
    ("no-win32k", "no Win32k calls", 4, 0x1),
    ("microsoft-only", "Microsoft-signed images only", 8, 0x1),
    ("system-fonts", "system fonts only", 9, 0x1),
    ("no-child", "no child processes", 13, 0x1),
    ("strict-handles", "strict handle checks", 3, 0x1),
];

/// Whether `pieces`, names with commas between them, names `piece`.
fn names_piece(pieces: &str, piece: &str) -> bool {
    pieces.split(',').any(|name| name.trim() == piece)
}

/// The integrity level that a content process is to run at under `pieces`.
pub fn windows_level_under(pieces: &str) -> u32 {
    if names_piece(pieces, "untrusted") {
        UNTRUSTED_INTEGRITY
    } else {
        LOW_INTEGRITY
    }
}

/// The policies that Windows is to report as on for a content process under `pieces`, by name.
pub fn windows_policies_under(pieces: &str) -> Vec<&'static str> {
    WINDOWS_POLICIES_OF_PIECES
        .iter()
        .filter(|(piece, ..)| names_piece(pieces, piece))
        .map(|&(_, policy, ..)| policy)
        .collect()
}

/// The integrity level of a running process, as Windows keeps it in the process's token.
///
/// The smoke test reads it from outside, to see that a content process really runs at the level
/// of the pieces of the Windows lockdown (`preck/process/src/windows_lockdown.rs`), and not only
/// that the engine said so. This program is never a content process, so it may open one:
/// `etc/ci/openprocess_allowed.txt` lists this file for that reason.
#[cfg(windows)]
pub fn integrity_level(pid: u32) -> Result<u32> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
        TOKEN_QUERY, TokenIntegrityLevel,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let failed = |what: &str| {
        Error::new(format!(
            "{what} of process {pid}: {}",
            std::io::Error::last_os_error()
        ))
    };
    // The label is a structure with a pointer, followed by the identifier that it points to. An
    // array of `u64` gives the alignment; 128 bytes hold both.
    let mut buffer = [0u64; 16];
    let mut needed = 0;
    // SAFETY: each call's result is checked before the next one uses it. The two handles are
    // owned as soon as they exist, so they are closed on every way out. `buffer` is writable for
    // the length that is passed and aligned for the structure; after a call that succeeded it
    // holds a `TOKEN_MANDATORY_LABEL` whose `Sid` points into the buffer.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(failed("cannot open a handle"));
        }
        let process = OwnedHandle::from_raw_handle(process);
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) == 0 {
            return Err(failed("cannot open the token"));
        }
        let token = OwnedHandle::from_raw_handle(token);
        let read = GetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &mut needed,
        );
        if read == 0 {
            return Err(failed("cannot read the integrity level"));
        }
        let label = &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let count = *GetSidSubAuthorityCount(label.Label.Sid);
        if count == 0 {
            return Err(Error::new(format!(
                "the integrity level of process {pid} has no number"
            )));
        }
        Ok(*GetSidSubAuthority(label.Label.Sid, u32::from(count) - 1))
    }
}

/// The policies of [`WINDOWS_POLICIES_OF_PIECES`] that Windows reports as on for a running
/// process, by name.
///
/// The smoke test asks from outside, as it does for the integrity level: what Windows says of a
/// content process, and not what the engine says of it.
#[cfg(windows)]
pub fn policies_that_are_on(pid: u32) -> Result<Vec<&'static str>> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::System::Threading::{
        GetProcessMitigationPolicy, OpenProcess, PROCESS_QUERY_INFORMATION, ProcessASLRPolicy,
        ProcessChildProcessPolicy, ProcessDynamicCodePolicy, ProcessExtensionPointDisablePolicy,
        ProcessFontDisablePolicy, ProcessImageLoadPolicy, ProcessSignaturePolicy,
        ProcessStrictHandleCheckPolicy, ProcessSystemCallDisablePolicy,
    };

    // The table gives the classes as numbers, so that it is the same on every system. They are
    // the numbers of Windows.
    const _: () = assert!(
        ProcessASLRPolicy == 1 &&
            ProcessDynamicCodePolicy == 2 &&
            ProcessStrictHandleCheckPolicy == 3 &&
            ProcessSystemCallDisablePolicy == 4 &&
            ProcessExtensionPointDisablePolicy == 6 &&
            ProcessSignaturePolicy == 8 &&
            ProcessFontDisablePolicy == 9 &&
            ProcessImageLoadPolicy == 10 &&
            ProcessChildProcessPolicy == 13
    );

    let failed = |what: &str| {
        Error::new(format!(
            "{what} of process {pid}: {}",
            std::io::Error::last_os_error()
        ))
    };
    let mut on = Vec::new();
    // SAFETY: each call's result is checked before the next one uses it. The handle is owned as
    // soon as it exists, so it is closed on every way out. Every policy of the table is reported
    // as one 32-bit number of flags, and `flags` is where it is written.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(failed("cannot open a handle"));
        }
        let process = OwnedHandle::from_raw_handle(process);
        for (_, policy, class, bit) in WINDOWS_POLICIES_OF_PIECES {
            let mut flags = 0u32;
            let read = GetProcessMitigationPolicy(
                process.as_raw_handle(),
                class,
                std::ptr::addr_of_mut!(flags).cast(),
                std::mem::size_of::<u32>(),
            );
            if read == 0 {
                return Err(failed(&format!("cannot read the policy \"{policy}\"")));
            }
            if flags & bit != 0 {
                on.push(policy);
            }
        }
    }
    Ok(on)
}

/// Every handle that content process `pid` holds, each with whether it is of an object that the
/// engine's first process, `first`, holds too.
///
/// Both are opened with the right to copy their handles, which this program may do: it is never
/// a content process.
#[cfg(windows)]
pub(crate) fn handles_held(pid: u32, first: u32) -> Result<Vec<crate::windows_handles::Held>> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION,
    };

    let open = |pid: u32| -> Result<OwnedHandle> {
        // SAFETY: the result is checked, and the handle is owned as soon as it exists.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_DUP_HANDLE, 0, pid);
            if process.is_null() {
                return Err(Error::new(format!(
                    "cannot open a handle of process {pid}: {}",
                    std::io::Error::last_os_error()
                )));
            }
            Ok(OwnedHandle::from_raw_handle(process))
        }
    };
    let (process, first) = (open(pid)?, open(first)?);
    crate::windows_handles::held_by_compared_with(
        process.as_raw_handle(),
        pid,
        first.as_raw_handle(),
    )
    .map_err(|error| Error::new(format!("cannot list the handles of process {pid}: {error}")))
}

/// The file names of the libraries that a running process has loaded, in lower case.
///
/// The smoke test asks for them from outside, to see that a content process has not loaded the
/// window system.
#[cfg(windows)]
pub fn loaded_libraries(pid: u32) -> Result<Vec<String>> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::Foundation::{ERROR_BAD_LENGTH, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
    };

    // SAFETY: the handle is checked before it is used and owned as soon as it exists. `entry` is
    // a structure of the size that it says, and is read only after a call that filled it.
    unsafe {
        let snapshot = loop {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid);
            if snapshot != INVALID_HANDLE_VALUE {
                break OwnedHandle::from_raw_handle(snapshot);
            }
            // What Windows says while the process is loading a library: ask again.
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_BAD_LENGTH as i32) {
                return Err(Error::new(format!(
                    "cannot list the libraries of process {pid}: {error}"
                )));
            }
        };
        let mut entry: MODULEENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
        let mut names = Vec::new();
        let mut more = Module32FirstW(snapshot.as_raw_handle(), &mut entry);
        while more != 0 {
            let length = entry
                .szModule
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(entry.szModule.len());
            names.push(String::from_utf16_lossy(&entry.szModule[..length]).to_lowercase());
            more = Module32NextW(snapshot.as_raw_handle(), &mut entry);
        }
        if names.is_empty() {
            return Err(Error::new(format!("process {pid} has no libraries")));
        }
        Ok(names)
    }
}

/// What is wrong if `libraries`, those of content process `pid`, hold the window system.
pub fn window_system_in(pid: u32, libraries: &[String]) -> Option<String> {
    libraries
        .iter()
        .any(|name| name == "user32.dll")
        .then(|| format!("content process {pid} has loaded the window system (user32.dll)"))
}

/// The addresses on which something listens on TCP port `port`, from the kernel's table
/// (`/proc/net/tcp` and `/proc/net/tcp6`). Empty where that table does not exist.
fn listening_addresses(port: u16) -> Vec<SocketAddr> {
    let mut found = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(text) = fs::read_to_string(table) {
            found.extend(parse_listening(&text, port));
        }
    }
    found
}

/// Reads the sockets in the LISTEN state on `port` from the text of a `/proc/net/tcp` or
/// `/proc/net/tcp6` table. A line looks like
/// `0: 0100007F:115C 00000000:0000 0A 00000000:00000000 …`: the local address and port in
/// hexadecimal, the remote address, then the state (`0A` is LISTEN).
fn parse_listening(table: &str, port: u16) -> Vec<SocketAddr> {
    let mut found = Vec::new();
    for line in table.lines().skip(1) {
        let mut fields = line.split_whitespace().skip(1);
        let (Some(local), Some(_remote), Some(state)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Some((host, local_port)) = local.split_once(':') else {
            continue;
        };
        if state != "0A" || u16::from_str_radix(local_port, 16) != Ok(port) {
            continue;
        }
        // The kernel prints each 32-bit word of the address as it is in memory.
        let word = |text: &str| u32::from_str_radix(text, 16).ok().map(u32::to_be);
        let ip = match host.len() {
            8 => word(host).map(|w| IpAddr::V4(Ipv4Addr::from(w))),
            32 => (0..4)
                .map(|i| word(&host[i * 8..i * 8 + 8]))
                .try_fold(0u128, |all, w| Some((all << 32) | u128::from(w?)))
                .map(|all| IpAddr::V6(Ipv6Addr::from(all))),
            _ => None,
        };
        if let Some(ip) = ip {
            found.push(SocketAddr::new(ip, port));
        }
    }
    found
}

/// Makes the engine process end when this program ends, however it ends (Ctrl-C, `kill`, a
/// crash): servoshell ignores SIGTERM, and without this it would stay behind with its WebDriver
/// port open. Linux only; elsewhere the engine is stopped by [`Shell`]'s drop and by the
/// shutdown request only.
#[cfg(target_os = "linux")]
fn stop_with_parent(command: &mut Command, descriptor_limit: Option<u64>) {
    use std::os::unix::process::CommandExt;

    // SAFETY: the closure runs in the child between fork and exec and only calls `prctl`,
    // `getrlimit` and `setrlimit`, which are async-signal-safe. SIGKILL is used because
    // servoshell ignores SIGTERM.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            if let Some(soft) = descriptor_limit {
                let mut limit = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                limit.rlim_cur = soft.min(limit.rlim_max);
                if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn stop_with_parent(_command: &mut Command, _descriptor_limit: Option<u64>) {}

/// The soft and hard limit on open descriptors of the process `pid` (the "Max open files" line
/// of `/proc/<pid>/limits`; `None` for "unlimited").
#[cfg(target_os = "linux")]
pub fn open_files_limit(pid: u32) -> Result<(Option<u64>, Option<u64>)> {
    let text = fs::read_to_string(format!("/proc/{pid}/limits"))
        .context(format!("cannot read the limits of process {pid}"))?;
    let line = text
        .lines()
        .find(|line| line.starts_with("Max open files"))
        .ok_or_else(|| Error::new(format!("no \"Max open files\" line for process {pid}")))?;
    let mut numbers = line["Max open files".len()..]
        .split_whitespace()
        .map(|word| word.parse::<u64>().ok());
    let soft = numbers.next().flatten();
    let hard = numbers.next().flatten();
    Ok((soft, hard))
}

/// Finds the servoshell program.
pub fn find_servoshell(given: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = given {
        return check_program(path.to_owned());
    }
    if let Some(path) = std::env::var_os(SERVOSHELL_ENV).filter(|value| !value.is_empty()) {
        return check_program(PathBuf::from(path));
    }
    let name = OsString::from(format!("servoshell{}", std::env::consts::EXE_SUFFIX));
    let beside_us = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(&name)));
    match beside_us {
        Some(path) if path.is_file() => Ok(path),
        _ => Err(Error::new(format!(
            "cannot find servoshell. Build it (`./mach build`), then either run this program from the same \
             directory, pass --servoshell PATH, or set {SERVOSHELL_ENV}"
        ))),
    }
}

fn check_program(path: PathBuf) -> Result<PathBuf> {
    if path.is_file() {
        Ok(path)
    } else {
        Err(Error::new(format!(
            "servoshell not found at {}",
            path.display()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_that_can_say_why_a_page_was_lost() {
        let kept = [
            "[2026-01-01T00:00:00Z WARN  servo_constellation::constellation] lost",
            "[2026-01-01T00:00:00Z ERROR webdriver_server] broken",
            "[2026-01-01T00:00:00Z INFO  preck::window] (1,1): the page closes itself",
            "[content 42] thread 'Script' panicked at lib.rs:1:1:",
            "Caught signal 11",
        ];
        let others = "preck-broker: content process 1: released page Pipeline(1,1)\n\
                      [2026-01-01T00:00:00Z INFO  servo_constellation] WARN\n\
                      [2026-01-01T00:00:00Z WARN  webrender::device::gl] Cropping texture upload \
                      Box2D((0, 0), (0, 1)) to None\n";
        assert_eq!(
            trouble_in(&format!("{others}{}\n{others}", kept.join("\n"))),
            kept
        );

        let many: String = (0..TROUBLE_LINES + 5)
            .map(|number| format!("x WARN {number}\n"))
            .collect();
        let lines = trouble_in(&many);
        assert_eq!(lines.len(), TROUBLE_LINES);
        assert_eq!(lines[0], "x WARN 5");
    }

    #[test]
    fn a_shell_that_is_dropped_keeps_what_its_log_says_of_trouble() {
        let scratch = tempfile::tempdir().unwrap();
        let log_path = scratch.path().join("servoshell.log");
        fs::write(&log_path, "x WARN lost\nfine\n").unwrap();
        drop(Shell {
            child: None,
            port: 0,
            listen: IpAddr::V4(Ipv4Addr::LOCALHOST),
            multiprocess: false,
            sandbox: false,
            log_path,
            trouble_kept: false,
            _scratch: scratch,
        });
        assert_eq!(take_trouble(), ["x WARN lost"]);
        assert!(take_trouble().is_empty());
    }

    #[test]
    fn the_place_of_a_panic_is_kept() {
        let line = "[content 7] called `Result::unwrap()` on an `Err` value: Disconnected \
                    (thread Script#1, at components/script/lib.rs:1)";
        assert_eq!(trouble_in(&format!("fine\n{line}\n")), [line]);
    }

    #[test]
    fn the_stack_after_a_signal_is_kept() {
        let log = "[content 42] Caught signal 11\n\
                   [content 42]    0: first\n\
                   [content 7]    0: of another process\n\
                   preck-broker: content process 1: released page Pipeline(1,1)\n\
                   [content 42]              at lib.rs:1:1\n\
                   [content 42] done\n\
                   [content 42]    1: after the end\n";
        assert_eq!(
            trouble_in(log),
            [
                "[content 42] Caught signal 11",
                "[content 42]    0: first",
                "[content 42]              at lib.rs:1:1",
            ]
        );

        let deep: String = std::iter::once("Caught signal 11\n".to_owned())
            .chain((0..STACK_LINES + 5).map(|number| format!("  {number}: frame\n")))
            .collect();
        let lines = trouble_in(&deep);
        assert_eq!(lines.len(), STACK_LINES + 1);
        assert_eq!(lines[1], "  0: frame");
    }

    #[test]
    fn the_port_is_read_from_a_whole_line_of_the_engine() {
        let line = "preck-webdriver: listening on 127.0.0.1:4321\n";
        assert_eq!(announced_port(line), Some(4321));
        assert_eq!(announced_port(&format!("other\n{line}more\n")), Some(4321));
        assert_eq!(
            announced_port("preck-webdriver: listening on [::1]:80\r\n"),
            Some(80)
        );
        // Not all of it has been written yet.
        assert_eq!(
            announced_port("preck-webdriver: listening on 127.0.0.1:43"),
            None
        );
        // Said by a content process, not by the engine.
        assert_eq!(announced_port(&format!("[content 7] {line}")), None);
    }

    const TABLE: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:115C 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1 0
   1: 00000000:1BB0 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 2 1 0
   2: 0100007F:115C 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000        0 3 1 0
   3: 8200000A:115C 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4 1 0
";

    const TABLE6: &str = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:1BB0 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1 0
   1: 00000000000000000000000000000000:115C 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 2 1 0
";

    fn texts(found: Vec<SocketAddr>) -> Vec<String> {
        found.iter().map(SocketAddr::to_string).collect()
    }

    #[test]
    #[cfg(target_endian = "little")]
    fn listening_sockets_of_a_port_are_read_from_the_ipv4_table() {
        // 0x115C is 4444, 0x1BB0 is 7088. Only LISTEN sockets count (state 0A).
        assert_eq!(
            texts(parse_listening(TABLE, 4444)),
            ["127.0.0.1:4444", "10.0.0.130:4444"]
        );
        assert_eq!(texts(parse_listening(TABLE, 7088)), ["0.0.0.0:7088"]);
        assert!(parse_listening(TABLE, 80).is_empty());
    }

    #[test]
    #[cfg(target_endian = "little")]
    fn listening_sockets_are_read_from_the_ipv6_table() {
        assert_eq!(texts(parse_listening(TABLE6, 7088)), ["[::1]:7088"]);
        assert_eq!(texts(parse_listening(TABLE6, 4444)), ["[::]:4444"]);
    }

    #[test]
    fn an_empty_or_odd_table_gives_nothing() {
        assert!(parse_listening("", 4444).is_empty());
        assert!(parse_listening("header\nnonsense\n", 4444).is_empty());
    }

    #[test]
    fn the_state_and_the_parent_are_read_from_a_stat_line() {
        assert_eq!(
            parse_stat("4321 (servoshell) S 4300 4321 4321 0 -1"),
            Some(('S', 4300))
        );
        // The name of the program may hold spaces and brackets.
        assert_eq!(parse_stat("4321 (a (odd) name) Z 1 4321"), Some(('Z', 1)));
        assert_eq!(parse_stat(""), None);
        assert_eq!(parse_stat("4321 (servoshell)"), None);
    }

    #[test]
    fn content_processes_are_picked_from_a_process_list() {
        let list = "812\tC:\\x\\servoshell.exe --content-process 0b5e\r\n\
                    900\tC:\\x\\gst-plugin-scanner.exe -l\r\n\
                    901\t\r\n\
                    1044\t\"C:\\x y\\servoshell.exe\" --content-process 77aa\r\n";
        assert_eq!(parse_process_list(list), [812, 1044]);
        assert!(parse_process_list("").is_empty());
    }

    #[test]
    fn a_file_that_is_not_listed_counts_as_a_refusal() {
        assert!(is_a_refusal(
            "preck-lockdown-log: content process 7: opened a file that is not listed: \"/etc/passwd\""
        ));
        assert!(is_a_refusal(
            "[content 7] preck-lockdown: content process 7: openat(\"/x\") was refused (EPERM)"
        ));
        // A content process cannot write the first process's line: its own have a mark.
        assert!(!is_a_refusal(
            "[content 7] preck-lockdown-log: content process 7: opened a file that is not listed: \"/x\""
        ));
        assert!(!is_a_refusal(
            "preck-lockdown-log: content process 7: opens of files that are not listed are written"
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_processes_whose_files_are_written_down_are_read_from_the_log() {
        let log = "preck-lockdown-log: content process 7: opens of files that are not listed are written\n\
            preck-lockdown-log: worker process 8: opens of files that are not listed are written\n\
            [content 9] preck-lockdown-log: content process 9: opens of files that are not listed are written\n";
        assert_eq!(files_written_for(log), [7]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_start_lines_of_the_lockdown_give_the_content_processes_that_it_covers() {
        let log = "servoshell log line\n\
            [content 4242] preck-lockdown: content process 4242: open, socket and exec are refused with EPERM and logged (a few files)\n\
            [worker 4300] preck-lockdown: worker process 4300: open, socket and exec are refused with EPERM and logged\n\
            [content 4100] preck-lockdown: content process 4100: open, socket and exec are refused with EPERM and logged\n\
            [content 4242] preck-lockdown: content process 4242: openat(\"/etc/hosts\") was refused (EPERM)\n\
            [content 7] preck-lockdown: content process x: open, socket and exec are refused with EPERM and logged\n\
            [content 8] preck-lockdown: content process 4998: open, socket and exec are refused with EPERM and logged\n\
            preck-lockdown: content process 4997: open, socket and exec are refused with EPERM and logged\n\
            [content 4999] content process 4999: open, socket and exec are refused with EPERM and logged\n";
        assert_eq!(lockdown_started_in(log), [4100, 4242]);
        assert!(lockdown_started_in("").is_empty());
        // A refusal is not a start line.
        assert!(
            lockdown_started_in(
                "[content 7] preck-lockdown: content process 7: openat(\"/x\") was refused (EPERM)"
            )
            .is_empty()
        );
    }

    #[test]
    fn a_lockdowns_line_is_one_that_is_marked_as_a_childs() {
        assert!(of_a_lockdown("[content 7] preck-lockdown: x"));
        assert!(of_a_lockdown("[worker 7] preck-lockdown: x"));
        assert!(of_a_lockdown("[media 7] preck-lockdown: x"));
        assert!(!of_a_lockdown("preck-lockdown: x"));
        assert!(!of_a_lockdown("[content 7] a preck-lockdown: x"));
        assert!(!of_a_lockdown("[content x] preck-lockdown: x"));
        assert!(!of_a_lockdown("[other 7] preck-lockdown: x"));
    }

    #[test]
    fn nothing_runs_among_no_processes() {
        assert!(running_content_processes(&[]).expect("no error").is_empty());
    }

    #[test]
    fn a_content_process_with_the_window_system_is_named() {
        let without = ["kernel32.dll".to_owned(), "gdi32.dll".to_owned()];
        assert_eq!(window_system_in(7, &without), None);
        let with = ["kernel32.dll".to_owned(), "user32.dll".to_owned()];
        assert!(window_system_in(7, &with).is_some_and(|said| said.contains("process 7")));
    }

    /// What `smoke --sandbox` expects Windows to report for a content process follows the
    /// pieces that are named.
    #[test]
    fn the_level_and_the_policies_follow_the_pieces() {
        assert_eq!(
            windows_level_under(WINDOWS_PIECES_TURNED_ON),
            UNTRUSTED_INTEGRITY
        );
        let mut expected = vec![
            "images are always moved",
            "no extension points",
            "no images from other machines",
            "no images with a low label",
            "no Win32k calls",
            "system fonts only",
            "no child processes",
            "strict handle checks",
        ];
        // The ban on new machine code is asked for exactly where the engine writes none.
        if cfg!(feature = "engine-makes-no-machine-code") {
            expected.insert(4, "no new machine code");
        }
        assert_eq!(windows_policies_under(WINDOWS_PIECES_TURNED_ON), expected);
        // A piece that is not named asks for nothing, and `job-ui` is not `job`.
        assert_eq!(windows_level_under("low"), LOW_INTEGRITY);
        assert!(windows_policies_under("low,job,job-ui").is_empty());
        assert_eq!(
            windows_policies_under("low, no-new-code"),
            ["no new machine code"]
        );
        assert_eq!(
            windows_level_under("lockdown,untrusted,job"),
            UNTRUSTED_INTEGRITY
        );
        // Every piece of the table has a name of its own for each of its policies.
        let mut names: Vec<&str> = WINDOWS_POLICIES_OF_PIECES
            .iter()
            .map(|&(_, policy, ..)| policy)
            .collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), WINDOWS_POLICIES_OF_PIECES.len());
    }

    #[test]
    fn the_first_process_refusals_are_found_in_a_log() {
        let log = "\
            servoshell started\n\
            preck-broker: content process ScriptEventLoopId(3): refused resource::GetCookieStringForUrl: it asked for the cookies of http://b.example/\n\
            preck-lockdown: content process 4242: openat(\"/x\") was refused (EPERM)\n\
            preck-broker: content process ScriptEventLoopId(3): 100 refusals were logged, that is enough; the count goes on\n\
            a line that mentions preck-broker: content process x: refused y but does not begin with it\n";
        assert_eq!(
            broker_refusals_in(log),
            [
                "preck-broker: content process ScriptEventLoopId(3): refused resource::GetCookieStringForUrl: it asked for the cookies of http://b.example/"
            ]
        );
        assert!(broker_refusals_in("").is_empty());
    }

    #[test]
    fn the_first_messages_that_passed_are_found_in_a_log() {
        let log = "\
            preck-broker: content process SharedWorkerManager(http://a.example): first message passed on namespace\n\
            preck-broker: content process SharedWorkerManager(http://a.example): refused resource::Fetch: x\n\
            preck-broker: content process SharedWorkerManager(http://a.example): released page 1,2\n\
            a line that mentions preck-broker: content process x: first message passed on y\n";
        assert_eq!(
            broker_passes_in(log),
            [
                "preck-broker: content process SharedWorkerManager(http://a.example): first message passed on namespace",
                "preck-broker: content process SharedWorkerManager(http://a.example): released page 1,2"
            ]
        );
        assert!(broker_passes_in("").is_empty());
    }
}
