// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `preck-headless` command line.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use preck_headless::error::{Error, Result, ResultExt};
use preck_headless::load::{self, LoadOptions};
use preck_headless::shell::{Shell, ShellOptions};
use preck_headless::smoke::{self, SmokeOptions};
use preck_headless::{licences, signal};

const USAGE: &str = concat!(
    "\
preck-headless: run the engine with no window, for scripts, tests and AI agents.

Usage:
  preck-headless load <URL|FILE> [--screenshot FILE] [--text FILE]
  preck-headless element <URL|FILE> <CSS-SELECTOR>
  preck-headless webdriver [--port PORT] [--address IP]
  preck-headless smoke [--pages DIR] [--out DIR] [--skip-isolation] [--page NAME]...
  preck-headless licences [--output FILE]
  preck-headless window-handles PRECK-SHELL

Commands:
  load       Load a page in a new, isolated engine process. Write a screenshot (default
             screenshot.png) and the page's text (default text.txt; `-` for standard output).
  element    Open a WebDriver session, navigate, read the text of the first element that matches
             the selector, close the session. Prints the text on standard output and the
             WebDriver traffic on standard error.
  webdriver  Start an isolated engine and leave its WebDriver server running, for your own
             WebDriver client. It stops when a client asks it to (DELETE /session/<id>/servo/shutdown),
             or on Ctrl-C or SIGTERM. It listens on 127.0.0.1 (this machine only) unless
             --address says otherwise.
             WARNING: with --address set to any other address, the server is reachable from
             other machines. It has no password and can open file: addresses, so anyone who can
             reach the port can drive the engine and read local files.
  smoke      Load the test pages and check them, then check that a second run shares nothing
             with the first. Exit code 0: all passed; 1: a check failed; 2: could not run.
             With --page NAME (may be repeated) only those pages run.
  window-handles
             Windows only. Start the browser window (preck-shell --sandbox) and check every handle
             of its content processes against the written list.
  licences   Write the page of third-party licences (HTML) to a file: the licences of the packages
             this program is built from. It needs no network and no other file. The file is
             LICENCES.html in the current directory unless --output names another; --output -
             prints the page on standard output.

Options for every command:
  --servoshell PATH    The servoshell to run. Default: $PRECK_SERVOSHELL, or the servoshell next
                       to this program.
  --window-size WxH    Size of the page area in pixels. Default 1024x740.
  --timeout SECONDS    How long loading a page may take. Default 60.
  --single-process     Run every page in a thread of the servoshell process, as the engine did
                       before. By default page content runs in content processes, apart from the
                       servoshell process (servoshell's --multiprocess), and `smoke` also checks
                       that a page really ran in a content process and that none is left behind.
  --multiprocess       The default, kept so that older scripts still work. It cannot be combined
                       with --single-process.
  --sandbox            Start the content processes with the test lockdown (servoshell's
                       --sandbox, issue #92): on Linux they cannot open files, make sockets or
                       start programs, and servoshell's log says what each one asked for. A test
                       tool, not a security boundary. Pages that need what it refuses fail; that
                       is the point (docs/design/process-lockdown-linux.md). On Windows the
                       content processes run under a restricted token at untrusted integrity,
                       without the window system, each in a job of its own and under
                       mitigation policies (issue #945). The pages are expected to pass, and
                       `smoke` also asks Windows for the level, the policies and the loaded
                       libraries of each (docs/design/process-lockdown-windows.md, section
                       5.15). It cannot be combined with --single-process.

Options for `load` and `element`:
  --profile-dir DIR    Keep the engine's profile in DIR. This switches the isolation OFF: the next
                       run with the same DIR sees what this one left. For testing only.

Source code: ",
    env!("CARGO_PKG_REPOSITORY"),
    "\n\
Licences: this program is made available by Preck.Dev under the Mozilla Public License 2.0. The
command `licences` writes the page of the licences of the packages it is built from, with the tag or
commit that its source is at. The engine is the servoshell that this program starts; it carries a
page of its own.
"
);

fn main() -> ExitCode {
    // Before any child is started.
    signal::default_child_signal();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        return if args.is_empty() {
            ExitCode::from(2)
        } else {
            ExitCode::SUCCESS
        };
    }
    let command = args.remove(0);
    match run(&command, Args(args)) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("preck-headless: {error}");
            // A usage mistake has its own exit code, so that a workflow can tell it from a
            // failed check.
            if error.to_string().starts_with("usage:") {
                ExitCode::from(2)
            } else {
                ExitCode::from(if command == "smoke" { 2 } else { 1 })
            }
        },
    }
}

fn run(command: &str, mut args: Args) -> Result<ExitCode> {
    // The page is part of this program: no engine, no options for one.
    if command == "licences" {
        let output = args
            .value("--output")?
            .unwrap_or_else(|| licences::FILE_NAME.into());
        args.finish()?;
        if output == "-" {
            licences::print_page().context("cannot print the licences")?;
        } else {
            licences::write_page(Path::new(&output)).context(format!("cannot write {output}"))?;
            eprintln!("licences:   {output} ({} bytes)", licences::PAGE.len());
            eprintln!("source:     {}", licences::SOURCE_ADDRESS);
        }
        return Ok(ExitCode::SUCCESS);
    }
    #[cfg(windows)]
    if command == "window-handles" {
        let program = args.one_positional("window-handles needs the path of preck-shell")?;
        args.finish()?;
        let result = smoke::check_window_handles(Path::new(&program))?;
        for problem in &result.problems {
            println!("        {problem}");
        }
        let passed = result.passed();
        let verdict = if passed { "ok" } else { "FAILED" };
        println!("{}: {verdict}", result.name);
        return Ok(ExitCode::from(u8::from(!passed)));
    }
    let options = load_options(&mut args)?;
    match command {
        "load" => {
            let screenshot = args
                .value("--screenshot")?
                .unwrap_or("screenshot.png".into());
            let text = args.value("--text")?.unwrap_or("text.txt".into());
            let url = normalize_url(&args.one_positional("load needs a URL or a file")?)?;
            args.finish()?;
            let page = load::load_page(&url, &options)?;
            std::fs::write(&screenshot, &page.screenshot_png)
                .context(format!("cannot write {screenshot}"))?;
            if text == "-" {
                print!("{}", page.text);
            } else {
                std::fs::write(&text, &page.text).context(format!("cannot write {text}"))?;
            }
            eprintln!("url:        {}", page.url);
            eprintln!("title:      {}", page.title);
            eprintln!(
                "screenshot: {screenshot} ({} bytes)",
                page.screenshot_png.len()
            );
            if text != "-" {
                eprintln!("text:       {text} ({} bytes)", page.text.len());
            }
            Ok(ExitCode::SUCCESS)
        },
        "element" => {
            let (url, selector) =
                args.two_positionals("element needs a URL or a file and a CSS selector")?;
            args.finish()?;
            let mut options = options;
            options.echo_webdriver = true;
            let reading = load::read_element(&normalize_url(&url)?, &selector, &options)?;
            println!("{}", reading.text);
            Ok(ExitCode::SUCCESS)
        },
        "webdriver" => {
            let port = args
                .value("--port")?
                .map(|port| {
                    port.parse::<u16>()
                        .map_err(|_| usage("--port needs a number"))
                })
                .transpose()?;
            let address = args
                .value("--address")?
                .map(|address| {
                    address.parse::<IpAddr>().map_err(|_| {
                        usage("--address needs an IP address, for example 127.0.0.1 or ::1")
                    })
                })
                .transpose()?;
            args.finish()?;
            let mut shell_options = options.shell;
            shell_options.port = Some(port.unwrap_or(4444));
            if let Some(address) = address {
                shell_options.listen = address;
            }
            let mut shell = Shell::start(&shell_options)?;
            println!(
                "WebDriver server ready: listening on {}",
                shell.bound_address()
            );
            println!("Connect to http://{} from this machine.", shell.address());
            if shell.is_exposed() {
                println!(
                    "WARNING: you asked for an address that other machines can reach. The server \
                     has no password and can open file: addresses, so anyone who can reach port {} \
                     can drive the engine and read local files. Use it only on a trusted network \
                     or behind a firewall.",
                    shell.port()
                );
            }
            println!(
                "Isolated profile; it is deleted when the server stops (shutdown request, Ctrl-C or SIGTERM)."
            );
            signal::install();
            while !signal::requested() && !shell.wait_for_exit(Duration::from_millis(200)) {}
            if signal::requested() {
                println!("Stopping the engine.");
            }
            // Dropping the shell stops the engine if it is still running, and deletes the profile.
            drop(shell);
            Ok(ExitCode::SUCCESS)
        },
        "smoke" => {
            let pages_dir = args
                .value("--pages")?
                .map(PathBuf::from)
                .unwrap_or_else(default_pages_dir);
            let out_dir = args.value("--out")?.map(PathBuf::from);
            let skip_isolation = args.flag("--skip-isolation");
            let mut only_pages = Vec::new();
            while let Some(page) = args.value("--page")? {
                only_pages.push(page);
            }
            args.finish()?;
            let results = smoke::run(&SmokeOptions {
                pages_dir,
                load: options,
                out_dir,
                skip_isolation,
                only_pages,
            })?;
            let failed = results.iter().filter(|result| !result.passed()).count();
            println!("smoke: {} passed, {failed} failed", results.len() - failed);
            Ok(if failed == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            })
        },
        other => Err(usage(&format!(
            "unknown command {other:?}. Run with --help"
        ))),
    }
}

fn usage(message: &str) -> Error {
    Error::new(format!("usage: {message}"))
}

fn load_options(args: &mut Args) -> Result<LoadOptions> {
    let mut options = LoadOptions {
        shell: ShellOptions {
            servoshell: args.value("--servoshell")?.map(PathBuf::from),
            profile_dir: args.value("--profile-dir")?.map(PathBuf::from),
            ..ShellOptions::default()
        },
        ..LoadOptions::default()
    };
    // Several processes are the default; `--multiprocess` only says so again.
    let multiprocess = args.flag("--multiprocess");
    let single_process = args.flag("--single-process");
    if multiprocess && single_process {
        return Err(usage(
            "--multiprocess and --single-process cannot be used together",
        ));
    }
    options.shell.multiprocess = !single_process;
    options.shell.sandbox = args.flag("--sandbox");
    if options.shell.sandbox && single_process {
        return Err(usage(
            "--sandbox locks down content processes, and --single-process has none",
        ));
    }
    if let Some(size) = args.value("--window-size")? {
        options.shell.window_size = parse_size(&size)?;
    }
    if let Some(seconds) = args.value("--timeout")? {
        let seconds: u64 = seconds
            .parse()
            .map_err(|_| usage("--timeout needs a number of seconds"))?;
        options.page_load_timeout = Duration::from_secs(seconds);
    }
    Ok(options)
}

fn parse_size(text: &str) -> Result<(u32, u32)> {
    let parsed = text.split_once('x').and_then(|(width, height)| {
        Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?))
    });
    match parsed {
        Some((width, height)) if width > 0 && height > 0 => Ok((width, height)),
        _ => Err(usage(
            "--window-size needs the form WIDTHxHEIGHT, for example 800x600",
        )),
    }
}

/// Turns the name of an existing file into a `file:` address; leaves addresses alone. Something
/// that is neither an address (it has no `:`) nor an existing file is an error that says so.
fn normalize_url(given: &str) -> Result<String> {
    if given.contains(':') && !Path::new(given).exists() {
        return Ok(given.to_owned());
    }
    match Path::new(given).canonicalize() {
        Ok(path) => {
            let path = path.to_string_lossy().replace('\\', "/");
            let path = path.strip_prefix("//?/").unwrap_or(&path);
            Ok(if path.starts_with('/') {
                format!("file://{path}")
            } else {
                format!("file:///{path}")
            })
        },
        Err(_) => Err(Error::new(format!(
            "{given}: there is no such file, and it is not an address (an address has a scheme, \
             like https://example.org/)"
        ))),
    }
}

fn default_pages_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pages")
}

/// The arguments after the command name, taken out one at a time.
struct Args(Vec<String>);

impl Args {
    fn flag(&mut self, name: &str) -> bool {
        match self.0.iter().position(|arg| arg == name) {
            Some(index) => {
                self.0.remove(index);
                true
            },
            None => false,
        }
    }

    /// `--name VALUE` or `--name=VALUE`.
    fn value(&mut self, name: &str) -> Result<Option<String>> {
        let prefix = format!("{name}=");
        let Some(index) = self
            .0
            .iter()
            .position(|arg| arg == name || arg.starts_with(&prefix))
        else {
            return Ok(None);
        };
        let arg = self.0.remove(index);
        if let Some(value) = arg.strip_prefix(&prefix) {
            return Ok(Some(value.to_owned()));
        }
        if index < self.0.len() {
            Ok(Some(self.0.remove(index)))
        } else {
            Err(usage(&format!("{name} needs a value")))
        }
    }

    fn one_positional(&mut self, message: &str) -> Result<String> {
        self.positionals(1, message)
            .map(|mut found| found.remove(0))
    }

    fn two_positionals(&mut self, message: &str) -> Result<(String, String)> {
        let mut found = self.positionals(2, message)?;
        let second = found.remove(1);
        Ok((found.remove(0), second))
    }

    fn positionals(&mut self, count: usize, message: &str) -> Result<Vec<String>> {
        let found: Vec<String> = self
            .0
            .iter()
            .filter(|arg| !arg.starts_with("--"))
            .cloned()
            .collect();
        if found.len() != count {
            return Err(usage(message));
        }
        self.0.retain(|arg| arg.starts_with("--"));
        Ok(found)
    }

    /// Fails if anything was not used.
    fn finish(&self) -> Result<()> {
        match self.0.first() {
            Some(extra) => Err(usage(&format!("unexpected argument {extra:?}"))),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options_for(arguments: &[&str]) -> Result<LoadOptions> {
        load_options(&mut Args(arguments.iter().map(|a| a.to_string()).collect()))
    }

    #[test]
    fn several_processes_are_the_default() {
        assert!(options_for(&[]).unwrap().shell.multiprocess);
    }

    #[test]
    fn multiprocess_says_the_default_again() {
        assert!(options_for(&["--multiprocess"]).unwrap().shell.multiprocess);
    }

    #[test]
    fn single_process_turns_it_off() {
        assert!(
            !options_for(&["--single-process"])
                .unwrap()
                .shell
                .multiprocess
        );
    }

    #[test]
    fn the_two_options_cannot_be_combined() {
        let error = options_for(&["--multiprocess", "--single-process"]).unwrap_err();
        assert!(error.to_string().starts_with("usage:"), "{error}");
    }

    #[test]
    fn sandbox_is_off_unless_asked_for_and_needs_content_processes() {
        assert!(!options_for(&[]).unwrap().shell.sandbox);
        assert!(options_for(&["--sandbox"]).unwrap().shell.sandbox);
        let error = options_for(&["--sandbox", "--single-process"]).unwrap_err();
        assert!(error.to_string().starts_with("usage:"), "{error}");
    }

    #[test]
    fn addresses_are_left_alone() {
        assert_eq!(
            normalize_url("https://example.org/a?b=c").unwrap(),
            "https://example.org/a?b=c"
        );
        assert_eq!(normalize_url("about:blank").unwrap(), "about:blank");
    }

    #[test]
    fn a_missing_file_is_named_as_such() {
        let error = normalize_url("/no/such/preck-headless/page.html").unwrap_err();
        assert!(error.to_string().contains("no such file"), "{error}");
    }

    #[test]
    fn an_existing_file_becomes_a_file_address() {
        let url = normalize_url(env!("CARGO_MANIFEST_DIR")).unwrap();
        assert!(url.starts_with("file://"), "{url}");
    }
}
