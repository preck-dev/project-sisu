// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The smoke test: load local test pages through the headless program and check them.
//!
//! Two kinds of check run, each in new engine processes:
//!
//! * **Pages.** Every `name.html` in the pages directory is loaded over HTTP from a local server,
//!   with its `name.expect` rules ([`crate::expect`]) applied to the text and the screenshot. A
//!   page may finish after its load event, so it is read again, for up to 10 seconds, until its
//!   rules hold.
//! * **Isolation.** A probe page leaves a cookie, local storage, session storage and a cached
//!   script behind. A second run must find none of them, and must fetch the script again without
//!   a validator. A control inside the first run checks that the probe can see its own marks, so
//!   that "found nothing" means something.
//!
//! Unless `--single-process` is given, a third kind runs: the page must be in a content process,
//! and stopping the engine must leave no content process behind. A fourth does the same for an
//! engine that is killed instead of asked to stop (docs/design/process-split.md, gap G10).

use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use socket2::{Domain, Socket, Type};

use crate::error::{Error, Result, ResultExt};
use crate::expect::Expectation;
use crate::http;
#[cfg(target_os = "linux")]
use crate::load::collect_text_when;
use crate::load::{LoadOptions, Run, collect_page, collect_page_when, load_page, open_page};
#[cfg(target_os = "linux")]
use crate::server::Hit;
use crate::server::{Server, THIRD_SITE};
use crate::shell::{
    PAGE_LOG, Shell, end_content_processes, find_servoshell, give_back_broker_refusals,
    running_content_processes, take_broker_passes, take_broker_refusals, take_trouble,
};
#[cfg(windows)]
use crate::shell::{content_processes_of, handles_held};
#[cfg(target_os = "linux")]
use crate::shell::{end_engine, processes_of_engine, take_refusals};
#[cfg(target_os = "linux")]
use crate::watch::{Bounds, threads_of, watched};
use crate::webdriver::Client;
#[cfg(windows)]
use crate::windows_handle_list::{
    THE_PIPE_FOR_THE_CRASH_TRACE, looked_at_again_if_wrongly_shared, not_on_the_list_of_each,
    wrongly_shared,
};
#[cfg(windows)]
use crate::windows_handles::{Held, PipeEnd};

/// How long a page is given to finish after its load event, before its rules are held against
/// it. A page that is right at once costs none of it. The longest honest one is
/// `media-reclaim-waits.html`, which gives each of its steps up to 60 seconds (#797).
const PAGE_PATIENCE: Duration = Duration::from_secs(70);

/// The same for the heavy pages of issue #532, from the navigation to the last word of the page:
/// they need many rounds of answers, and the work of a debug build. The longest takes about 40 s.
/// The limit has to end well before the limit of the whole run does (`etc/ci/smoke_runs.py`, 1,200 s,
/// of which the checks before these take about 520), or a page that stands is never told of
/// (issue #1656).
#[cfg(target_os = "linux")]
const HEAVY_WATCH: Bounds = Bounds {
    step: Duration::from_secs(5),
    stall: Duration::from_secs(60),
    limit: Duration::from_secs(240),
};

/// The bound that the engine is given for the load event of a heavy page. Behind the watch's
/// limit, so that it is the watch that ends the wait and says what stands.
#[cfg(target_os = "linux")]
const HEAVY_PATIENCE: Duration = Duration::from_secs(HEAVY_WATCH.limit.as_secs() + 30);

/// What servoshell logs in the check of a page that cannot be loaded, so that a failure says how
/// far the load got (issue #1067).
const UNREACHABLE_LOG: &str = "warn,webdriver_server=debug,servoshell=info,\
    servo_constellation::constellation=debug";

/// What the smoke test is told to do.
#[derive(Clone, Debug)]
pub struct SmokeOptions {
    /// The directory with the test pages and their `.expect` files.
    pub pages_dir: PathBuf,
    pub load: LoadOptions,
    /// Save each page's screenshot and text here, as `name.png` and `name.txt`.
    pub out_dir: Option<PathBuf>,
    /// Leave out the isolation check.
    pub skip_isolation: bool,
    /// If not empty, run these pages and no other check.
    pub only_pages: Vec<String>,
}

/// The pages of the smoke test that hold text, which have to be drawn the same under the token
/// that is proposed for Windows.
#[cfg(windows)]
const TEXT_PAGES: [&str; 6] = [
    "fonts",
    "hello",
    "layout",
    "scripts",
    "text",
    "variable-font",
];

/// The outcome of one check.
#[derive(Debug)]
pub struct CheckResult {
    pub name: String,
    pub problems: Vec<String>,
}

impl CheckResult {
    pub fn passed(&self) -> bool {
        self.problems.is_empty()
    }
}

/// Runs the smoke test, printing one line per check as it finishes. An `Err` means the test could
/// not be run at all (no servoshell, no pages); failed checks are in the returned results.
pub fn run(options: &SmokeOptions) -> Result<Vec<CheckResult>> {
    let pages = list_pages(&options.pages_dir)?;
    // Without the engine nothing can be tested: say so once, as "could not run".
    find_servoshell(options.load.shell.servoshell.as_deref())?;
    if let Some(out_dir) = &options.out_dir {
        fs::create_dir_all(out_dir).context(format!("cannot create {}", out_dir.display()))?;
    }
    let server = Server::start(&options.pages_dir)?;
    // Every engine of the runs below says who closed a window and how a process ended.
    let options = &with_page_log(options, std::env::var_os("RUST_LOG").is_some());
    let mut results = Vec::new();
    // Each check is run as the argument of `report`, so the time since the line before is its own.
    let mut since = Instant::now();
    let mut report = |mut result: CheckResult| {
        add_trouble(&mut result, take_trouble());
        println!("{}", result_line(&result, lap(&mut since, Instant::now())));
        print_problems(&result);
        results.push(result);
    };

    if !options.only_pages.is_empty() {
        for (index, page) in named_pages(&pages, &options.only_pages)?.iter().enumerate() {
            server.set_run(index + 1);
            report(check_page(&server, page, options));
        }
        return Ok(results);
    }
    for (index, page) in pages.iter().enumerate() {
        server.set_run(index + 1);
        report(check_page(&server, page, options));
    }
    report(check_unreachable(&options.load));
    // Only on Linux is the engine built with a media library.
    #[cfg(target_os = "linux")]
    report(check_video_plays(&server, &options.load));
    report(check_taken_port(&options.load));
    // In one process and in several: the frame says the same.
    report(check_frame_of_another_site_loads(&server, &options.load));
    // A frame of the page's own site is `a`, of another site `b`; the outermost first.
    for chain in ["b", "a,b", "b,a"] {
        report(check_frame_navigates_itself(&server, chain, &options.load));
    }
    report(check_frame_of_another_site_hears_unasked(
        &server,
        &options.load,
    ));
    report(check_page_left_while_frames_load(&server, &options.load));
    report(check_scripts_of_frames_left_while_loading(
        &server,
        &options.load,
    ));
    report(check_frame_larger_than_kept(&server, &options.load));
    report(check_requests_end_with_their_documents(
        &server,
        &options.load,
    ));
    // Few messages are kept and arrive; more than are kept end the page.
    for (count, wanted) in [
        (100, "flood page: kept, 100 messages"),
        (11_000, "flood page: loaded again"),
    ] {
        report(check_left_page(
            &server,
            &options.load,
            &format!("tasks: a page that was left and got {count} messages"),
            &format!("/flood.html?n={count}"),
            wanted,
        ));
    }
    report(check_frame_below_a_sandboxed_frame(&server, &options.load));
    report(check_sandbox_after_back(&server, &options.load));
    report(check_ancestors_on_several_levels(&server, &options.load));
    report(check_frames_of_each_other(&server, &options.load));
    for (first, mid) in [
        ("same", "same"),
        ("same", "other"),
        ("other", "same"),
        ("other", "other"),
    ] {
        report(check_back_over_a_frame(&server, first, mid, &options.load));
    }
    for frame in ["same", "other"] {
        report(check_frame_history(&server, frame, &options.load));
    }
    report(check_new_addresses_over_two_frames(&server, &options.load));
    // In both modes, so that what WebDriver does in several processes is what it does in one.
    report(check_webdriver_cookies(&server, &options.load));
    report(check_close_a_loading_window(&server, &options.load));
    // The built programs on Windows have no GStreamer.
    #[cfg(not(windows))]
    report(check_click_on_a_video(&server, &options.load));
    if options.load.shell.multiprocess {
        report(check_multiprocess(&server, &pages[0], &options.load));
        #[cfg(target_os = "linux")]
        report(check_first_process_raises_its_descriptor_limit(
            &server,
            &options.load,
        ));
        #[cfg(target_os = "linux")]
        report(check_heavy_frames_of_other_sites(
            &server,
            &options.pages_dir,
            &options.load,
            "400 fetches",
            "total=400",
            [400; 4].as_slice(),
        ));
        #[cfg(target_os = "linux")]
        report(check_heavy_frames_of_other_sites(
            &server,
            &options.pages_dir,
            &options.load,
            "1,500 images",
            "load=images&total=1500&delay=500",
            [1500; 3].as_slice(),
        ));
        #[cfg(target_os = "linux")]
        check_heavy_pages(&server, &options.load, &mut report);
        report(check_killed_engine(&server, &pages[0], &options.load));
        report(check_file_request_is_refused(&server, &options.load));
        report(check_shared_worker_is_refused(&server, &options.load));
        report(check_shared_worker_forgets_a_closed_page(
            &server,
            &options.load,
        ));
        report(check_service_worker_font_channel_is_a_gate(
            &server,
            &options.load,
        ));
        report(check_webxr_registry_is_a_gate(&server, &options.load));
        report(check_redirect_to_another_site(&server, &options.load));
        report(check_opaque_answers_of_another_site(&server, &options.load));
        #[cfg(target_os = "linux")]
        if !options.load.shell.sandbox {
            report(check_video_of_another_site_seeks(&server, &options.load));
            report(check_cached_video_of_another_site_seeks(
                &server,
                &options.load,
            ));
        }
        report(check_pages_say_what_they_hold(&server, &options.load));
    }
    #[cfg(target_os = "linux")]
    if options.load.shell.multiprocess {
        report(check_environment(&server, &pages[0], &options.load));
    }
    #[cfg(windows)]
    if options.load.shell.sandbox {
        report(check_windows_pieces(&server, &pages[0], &options.load));
        report(check_windows_handles(&server, &pages[0], &options.load));
        if options.load.shell.multiprocess {
            for page in TEXT_PAGES {
                report(check_text_under_the_lockdown(&server, page, options));
            }
        }
    }
    #[cfg(target_os = "linux")]
    if options.load.shell.sandbox && options.load.shell.multiprocess {
        report(check_lockdown_is_on(&server, &pages[0], &options.load));
    }
    if !options.skip_isolation {
        server.set_run(1_000);
        report(check_isolation(&server, options));
    }
    // Every shell of the runs above has been dropped and has said what the first process
    // refused it.
    if options.load.shell.multiprocess {
        report(check_no_broker_refusals());
    }
    // Every shell of the runs above has been dropped and has said what the lockdown refused.
    #[cfg(target_os = "linux")]
    if options.load.shell.sandbox {
        report(check_no_refusals());
    }
    Ok(results)
}

/// With the test lockdown on, every content process must have said that it is locked down. The
/// check for refusals below passes when there were none, and there are none just as much when no
/// content process was locked down at all, so this check looks for the start line that
/// `LinuxLockdown::enter` writes (`preck-lockdown: content process <number>: open, socket and
/// exec are refused ...`) in the log of a run, for each content process that the run has while it
/// is running, and fails if the page has none or one has no line. The line is written before the
/// process is told anything, so it is in the log when the page has loaded. It is the Linux
/// counterpart of `check_windows_pieces`, which reads the level and the policies of the process
/// from the system.
#[cfg(target_os = "linux")]
fn check_lockdown_is_on(server: &Server, page: &str, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "lockdown: every content process logged that it was locked down".to_owned(),
        problems: Vec::new(),
    };
    let mut run = match Run::start(options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    let found = collect_page(&mut run, &server.url(&format!("/{page}.html")))
        .and_then(|_| {
            Ok((
                run.content_processes()?,
                run.content_processes_locked_down(),
            ))
        })
        .map(|(content, locked_down)| {
            let unwritten = run.without_the_log_of_files(&content);
            (content, locked_down, unwritten)
        });
    run.finish();
    let (content, locked_down, unwritten) = match found {
        Ok(found) => found,
        Err(error) => {
            result.problems.push(format!(
                "could not look for the content processes and the lockdown's lines: {error}"
            ));
            return result;
        },
    };
    if content.is_empty() {
        result
            .problems
            .push("the page ran in the servoshell process: there is no content process".to_owned());
    }
    if !unwritten.is_empty() {
        result.problems.push(format!(
            "the files that content processes {unwritten:?} are refused are not written down, so \
             the check for refusals cannot see them: servoshell needs debug assertions for that"
        ));
    }
    for pid in content {
        if !locked_down.contains(&pid) {
            result.problems.push(format!(
                "content process {pid} did not log \"preck-lockdown: content process {pid}: \
                 open, socket and exec are refused ...\": it was not locked down (the processes \
                 that did: {locked_down:?})"
            ));
        }
    }
    result
}

/// A content process is given the variables on a written list and no others (issue #570,
/// `docs/design/process-split.md`). The engine is started with a made-up secret in the proxy
/// variables and in one of a name that nobody knows, and `/proc/<pid>/environ` of each content
/// process, which is what it was started with, must hold neither the names nor the secret. It
/// must hold the time zone and the language that the engine was given, and the page must see
/// them.
#[cfg(target_os = "linux")]
fn check_environment(server: &Server, page: &str, options: &LoadOptions) -> CheckResult {
    const SECRET: &str = "preck-smoke-made-up-secret";
    let mut result = CheckResult {
        name: "environment: a content process gets the listed variables and no secrets".to_owned(),
        problems: Vec::new(),
    };
    // Nothing listens on port 9, and the test's own server is exempted from the proxy.
    let proxy = format!("http://someone:{SECRET}@127.0.0.1:9");
    let mut options = options.clone();
    options.shell.environment = [
        ("http_proxy", proxy.as_str()),
        ("HTTPS_PROXY", proxy.as_str()),
        ("no_proxy", "127.0.0.1"),
        ("PRECK_SMOKE_UNKNOWN", SECRET),
        // A zone with an offset of its own, and a language that no runner has by default.
        ("TZ", "Asia/Kathmandu"),
        ("LC_ALL", "de_DE.UTF-8"),
        // For a content process that plays sound itself, which a locked down one cannot.
        ("PULSE_SERVER", "preck-smoke-sound"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .to_vec();

    let mut run = match Run::start(&options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    let found = collect_page(&mut run, &server.url(&format!("/{page}.html"))).and_then(|_| {
        let seen = run.client.execute(
            "return navigator.language + ' ' + new Date(Date.UTC(2026, 0, 1)).getTimezoneOffset()",
        )?;
        let mut environments = Vec::new();
        for pid in run.content_processes()? {
            let path = format!("/proc/{pid}/environ");
            let block = fs::read(&path).context(format!("cannot read {path}"))?;
            environments.push((pid, String::from_utf8_lossy(&block).into_owned()));
        }
        Ok((seen, environments))
    });
    run.finish();
    let (seen, environments) = match found {
        Ok(found) => found,
        Err(error) => {
            result
                .problems
                .push(format!("could not look at the content processes: {error}"));
            return result;
        },
    };

    if seen.as_str() != Some("de-DE -345") {
        result.problems.push(format!(
            "the page does not see the language and the time zone that the engine was given: \
             expected \"de-DE -345\", got {seen}"
        ));
    }
    if environments.is_empty() {
        result
            .problems
            .push("the page ran in the servoshell process: there is no content process".to_owned());
    }
    for (pid, block) in environments {
        let variables: Vec<&str> = block.split('\0').filter(|line| !line.is_empty()).collect();
        for expected in ["TZ=Asia/Kathmandu", "LC_ALL=de_DE.UTF-8"] {
            if !variables.contains(&expected) {
                result
                    .problems
                    .push(format!("content process {pid} was not given {expected}"));
            }
        }
        let sound = variables.contains(&"PULSE_SERVER=preck-smoke-sound");
        if sound == options.shell.sandbox {
            result.problems.push(format!(
                "content process {pid} was {} PULSE_SERVER",
                if sound { "given" } else { "not given" }
            ));
        }
        // Only the names are printed: the values could be secrets of the machine that runs this.
        for variable in variables {
            let name = variable.split('=').next().unwrap_or_default();
            if variable.contains(SECRET) ||
                [
                    "http_proxy",
                    "HTTPS_PROXY",
                    "no_proxy",
                    "PRECK_SMOKE_UNKNOWN",
                    "HOME",
                ]
                .contains(&name)
            {
                result
                    .problems
                    .push(format!("content process {pid} was given {name}"));
            }
        }
    }
    result
}

/// With the test lockdown on, no content process may have been refused anything in any run above:
/// every file, program and socket that a page needs reaches it through the first process
/// (issues #93 and #94, `docs/design/process-other-files.md`). The few files that describe the
/// machine are on the list of the lockdown's rule over paths and are not refusals; any other file
/// that a content process opens is written down by the first process (`PRECK_LOCKDOWN_LOG=files`,
/// issue #938). A refusal that is new fails this check and names what was asked for; the lines are in the log above, and
/// `docs/design/process-split/probe/refusals.py` sorts them by kind.
#[cfg(target_os = "linux")]
fn check_no_refusals() -> CheckResult {
    let refusals = take_refusals();
    let mut result = CheckResult {
        name: "lockdown: no content process was refused a file, a program or a socket".to_owned(),
        problems: Vec::new(),
    };
    if !refusals.is_empty() {
        result.problems.push(format!(
            "the lockdown refused {} call(s); the first are:",
            refusals.len()
        ));
        result.problems.extend(refusals.iter().take(5).cloned());
    }
    result
}

/// With several processes, no content process may have been refused anything in any run above
/// that the check before it did not take: every cookie, every storage and every request that a
/// page makes is for a site that its process holds (issue #95, `docs/design/process-broker.md`).
/// A refusal that is new fails this check and names what was asked for.
fn check_no_broker_refusals() -> CheckResult {
    let refusals = take_broker_refusals();
    let mut result = CheckResult {
        name: "broker: no content process asked for what it does not hold".to_owned(),
        problems: Vec::new(),
    };
    if !refusals.is_empty() {
        result.problems.push(format!(
            "the first process refused {} message(s); the first are:",
            refusals.len()
        ));
        result.problems.extend(refusals.iter().take(5).cloned());
    }
    result
}

/// Run `body`, with the refusals of the first process that came before it set aside, and give
/// back what it caused. The refusals before it are put back for [`check_no_broker_refusals`].
fn refusals_caused_by<T>(body: impl FnOnce() -> T) -> (T, Vec<String>) {
    let earlier = take_broker_refusals();
    let outcome = body();
    let caused = take_broker_refusals();
    give_back_broker_refusals(earlier);
    (outcome, caused)
}

/// WebDriver's cookie commands get, add and delete the cookies of a page, `HttpOnly` ones too,
/// and the first process refuses nothing for them (issue #399). The `HTTP` cookie source, which
/// sets an `HttpOnly` cookie, and `DeleteCookie`, which deletes one by name, are refused to a
/// content process (checks 1 and 6 of `docs/design/process-broker.md`), so WebDriver asks the
/// first process itself. What the browser sends to the server is read from a page that says it,
/// because a script cannot read an `HttpOnly` cookie. It runs in both modes: what the commands do
/// in several processes is what they do in one.
fn check_webdriver_cookies(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "webdriver: the cookie commands get, add and delete cookies, HttpOnly ones too"
            .to_owned(),
        problems: Vec::new(),
    };
    let (outcome, refusals) = refusals_caused_by(|| {
        let mut problems = Vec::new();
        let mut run = Run::start(options)?;
        let outcome = exercise_cookie_commands(&mut run.client, server, &mut problems);
        run.finish();
        outcome.map(|()| problems)
    });
    match outcome {
        Ok(problems) => result.problems.extend(problems),
        Err(error) => result
            .problems
            .push(format!("the cookie commands failed: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// WebDriver closes a window whose page is still loading, without waiting for the page, and the
/// session goes on in another window (issue #1955). The server holds the page back, so the page
/// tells whether the engine waited: its request must still be without an answer after the close.
fn check_close_a_loading_window(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "webdriver: a window closes while its page is still loading".to_owned(),
        problems: Vec::new(),
    };
    let outcome = Run::start(options).and_then(|mut run| {
        let outcome = close_a_loading_window(&mut run.client, server);
        // Also after an error: later checks ask for held pages of their own.
        let released = ask_server(server, "/back-release");
        run.finish();
        outcome.and_then(|title| released.map(|()| title))
    });
    match outcome {
        Ok(title) if title == "Hello" => {},
        Ok(title) => result.problems.push(format!(
            "expected the title \"Hello\" in the first window, got {title:?}"
        )),
        Err(error) => result.problems.push(error.to_string()),
    }
    result
}

/// Closes a second window while the server holds its page back, and returns the title of the
/// first window's page.
fn close_a_loading_window(client: &mut Client, server: &Server) -> Result<String> {
    open_page(client, &server.url("/hello.html"))?;
    let first = client.window()?;
    let second = client.new_window()?;
    client.switch_to_window(&second)?;
    ask_server(server, "/back-hold")?;
    client.execute(&format!(
        "location.href = '{}';",
        server.url("/hello.html?gated")
    ))?;
    let answered = || {
        let hits = server.hits();
        let hit = hits
            .iter()
            .rfind(|hit| hit.path == "/hello.html" && hit.query == "gated");
        hit.map(|hit| hit.answered)
    };
    let deadline = Instant::now() + PAGE_PATIENCE;
    while answered().is_none() {
        if Instant::now() >= deadline {
            return Err(Error::new("the second window never asked for its page"));
        }
        sleep(Duration::from_millis(20));
    }
    client.close_window()?;
    if answered() != Some(false) {
        return Err(Error::new(
            "the window closed only after its page had been answered",
        ));
    }
    client.switch_to_window(&first)?;
    client.title()
}

/// Asks the test server for `path` from here, not from a page.
fn ask_server(server: &Server, path: &str) -> Result<()> {
    let address = format!("127.0.0.1:{}", server.port());
    http::request(&address, "GET", path, None, Duration::from_secs(10))?;
    Ok(())
}

/// What a person clicks is played although every media player is taken (issue #797). Only a
/// real click gives the page the activation that this needs, so WebDriver makes it.
#[cfg(not(windows))]
fn check_click_on_a_video(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "media: a clicked video plays when every player is taken".to_owned(),
        problems: Vec::new(),
    };
    let outcome = Run::start(options).and_then(|mut run| {
        let outcome = click_on_a_video(&mut run.client, server);
        run.finish();
        outcome
    });
    match outcome {
        Ok(said) if said == "media click: all right" || said == "nothing is decoded here" => {},
        Ok(said) => result.problems.push(format!("the page said {said:?}")),
        Err(error) => result.problems.push(format!("the click failed: {error}")),
    }
    result
}

/// Loads `media-click.html`, clicks its button and returns what the page says then.
#[cfg(not(windows))]
fn click_on_a_video(client: &mut Client, server: &Server) -> Result<String> {
    client.navigate(&server.url("/media-click.html"))?;
    let out = client.find_element("#out")?;
    let button = client.find_element("#play")?;
    let wait_while = |client: &mut Client, waiting: &str| -> Result<String> {
        let mut said = client.element_text(&out)?;
        for _ in 0..300 {
            if said != waiting {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            said = client.element_text(&out)?;
        }
        Ok(said)
    };
    let said = wait_while(client, "loading")?;
    if said != "ready" {
        return Ok(said);
    }
    client.click_element(&button)?;
    wait_while(client, "ready")
}

/// The names of the cookies in the answer to Get All Cookies.
fn cookie_names(cookies: &serde_json::Value) -> Vec<String> {
    cookies
        .as_array()
        .map(|cookies| {
            cookies
                .iter()
                .filter_map(|cookie| cookie.get("name")?.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// What the browser sends as `Cookie` to the server, `HttpOnly` cookies included.
fn cookies_sent(client: &mut Client, server: &Server) -> Result<String> {
    open_page(client, &server.url("/cookies-sent.html"))?;
    client.page_text()
}

fn exercise_cookie_commands(
    client: &mut Client,
    server: &Server,
    problems: &mut Vec<String>,
) -> Result<()> {
    let mut expect = |holds: bool, what: &str| {
        if !holds {
            problems.push(what.to_owned());
        }
    };
    open_page(client, &server.url("/webdriver-cookies.html"))?;
    // The page set one cookie that a script may read and one that it may not.
    let names = cookie_names(&client.cookies()?);
    expect(
        names.iter().any(|name| name == "from-script-page"),
        &format!("Get All Cookies does not give the cookie that the page set: {names:?}"),
    );
    let sent = cookies_sent(client, server)?;
    expect(
        sent.contains("from-server=1") && sent.contains("from-script-page=1"),
        &format!("the page did not set its cookies: the server was sent {sent:?}"),
    );

    // Add: an ordinary cookie, and an HttpOnly one (the `HTTP` source).
    client.add_cookie(serde_json::json!({ "name": "added", "value": "2" }))?;
    client
        .add_cookie(serde_json::json!({ "name": "added-http", "value": "3", "httpOnly": true }))?;
    let names = cookie_names(&client.cookies()?);
    expect(
        names.iter().any(|name| name == "added"),
        &format!("Get All Cookies does not give the cookie that Add Cookie added: {names:?}"),
    );
    let named = client.cookie("added")?;
    expect(
        named.get("value").and_then(serde_json::Value::as_str) == Some("2"),
        &format!("Get Named Cookie gave {named} for the cookie \"added\""),
    );
    expect(
        client.cookie("absent").is_err(),
        "Get Named Cookie gave a cookie that is not there",
    );
    let sent = cookies_sent(client, server)?;
    expect(
        sent.contains("added=2"),
        &format!("the cookie that Add Cookie added was not sent to the server: {sent:?}"),
    );
    expect(
        sent.contains("added-http=3"),
        &format!("the HttpOnly cookie that Add Cookie added was not sent to the server: {sent:?}"),
    );

    // Delete one by name: an ordinary cookie, and an HttpOnly one that the server set.
    client.delete_cookie("added")?;
    client.delete_cookie("added-http")?;
    client.delete_cookie("from-server")?;
    let sent = cookies_sent(client, server)?;
    for gone in ["added=", "added-http=", "from-server="] {
        expect(
            !sent.contains(gone),
            &format!("Delete Cookie did not delete {gone:?}: the server was sent {sent:?}"),
        );
    }
    expect(
        sent.contains("from-script-page=1"),
        &format!("Delete Cookie deleted a cookie of another name: the server was sent {sent:?}"),
    );

    // Delete all.
    client
        .add_cookie(serde_json::json!({ "name": "added-http", "value": "3", "httpOnly": true }))?;
    client.delete_all_cookies()?;
    let names = cookie_names(&client.cookies()?);
    expect(
        names.is_empty(),
        &format!("Delete All Cookies left cookies that Get All Cookies gives: {names:?}"),
    );
    let sent = cookies_sent(client, server)?;
    expect(
        !sent.contains('='),
        &format!("Delete All Cookies left cookies that the server was sent: {sent:?}"),
    );
    Ok(())
}

/// An http page asks for a `file:` address. The first process does not pass the request on, logs
/// it, and answers with a network error, so the page goes on. Without the check the network
/// refuses the request itself, the page goes on all the same, and no line is logged: the line is
/// what this check looks for.
fn check_file_request_is_refused(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a file: request from an http page is refused, logged and answered"
            .to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/file-request.html");
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                page.text.contains("rejected") || page.text.contains("answered")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) if page.text.contains("fetch: rejected") => {},
        Ok(page) => result.problems.push(format!(
            "the page did not go on with an error for its request: it says {:?}",
            page.text.trim()
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    let wanted: Vec<&String> = refusals
        .iter()
        .filter(|line| {
            line.contains(": refused resource::Fetch: ") &&
                line.contains("file:///preck-smoke-no-such-file") &&
                line.contains("holds no file: page")
        })
        .collect();
    if wanted.len() != 1 || refusals.len() != 1 {
        result.problems.push(format!(
            "expected one logged refusal of the file: request, and there were {} refusal(s), {} of them that: {refusals:?}",
            refusals.len(),
            wanted.len()
        ));
    }
    result
}

/// A shared worker's manager is a process of its own, and the first process checks it as it
/// checks a page's process (issue #95, `docs/design/process-broker.md`, section 5.9): the worker,
/// which belongs to an http origin, asks for a `file:` address. The request is refused under the
/// manager's name, and the worker goes on. Without the manager's own channels the network refuses
/// the request itself, the worker goes on all the same, and no line is logged: the line is what
/// this check looks for.
fn check_shared_worker_is_refused(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a file: request from a shared worker is refused under its manager's name"
            .to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/shared-worker.html");
    // What passed on the manager's channels is looked for in the log of the run, like what was
    // refused; the lines of the earlier runs are not this one's.
    let _ = take_broker_passes();
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                page.text.contains("fetch rejected") || page.text.contains("fetch answered")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) if page.text.contains("worker: fetch rejected") => {},
        Ok(page) => result.problems.push(format!(
            "the worker did not go on with an error for its request: the page says {:?}",
            page.text.trim()
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    let wanted: Vec<&String> =
        refusals
            .iter()
            .filter(|line| {
                line.starts_with(
                    "preck-broker: content process SharedWorkerManager(http://127.0.0.1:",
                ) && line.contains("): refused resource::Fetch: ") &&
                    line.contains("file:///preck-smoke-no-such-file") &&
                    line.contains("holds no file: page")
            })
            .collect();
    if wanted.len() != 1 || refusals.len() != 1 {
        result.problems.push(format!(
            "expected one logged refusal of the worker's file: request, and there were {} refusal(s), {} of them that: {refusals:?}",
            refusals.len(),
            wanted.len()
        ));
    }
    // **Check 37.** Each of the manager's channels is its own gate, and not a copy of the first
    // process's sender: a message of the manager passed on it, and the first process said so under
    // the manager's name. Without the gate there is no such line, and no refusal either, as
    // nothing that the page does asks for what a copy would pass and the gate would not. The
    // constellation's channel is the worker's own (what the worker sent when the page connected);
    // the namespace channel is the manager's request for its pipeline namespace.
    let passes = take_broker_passes();
    for channel in MANAGER_CHANNELS_THAT_PASS {
        let wanted = format!(": first message passed on {channel}");
        if !passes.iter().any(|line| {
            line.starts_with("preck-broker: content process SharedWorkerManager(http://127.0.0.1:") &&
                line.ends_with(&wanted)
        }) {
            result.problems.push(format!(
                "no message passed on the {channel} channel of the shared worker's manager: it is not its own gate (the manager's channel lines were {passes:?})"
            ));
        }
    }
    result
}

/// A page that connected to a shared worker and was closed is let go of by the worker's manager
/// (check 37, the second review of round 1). The manager's record holds the page from the
/// connection on; the constellation lets it go when the page exits
/// (`Constellation::handle_pipeline_exited`, `release_pipeline_from_shared_worker_managers`), and
/// the first process says so under the manager's name (`released page ...`). A frame of the page's
/// own site connects to a shared worker and is removed. Without the call there is no such line,
/// and nothing else that the page does shows it: the manager would name the closed page until the
/// manager ended, and go on passing paint and port messages for its tab.
fn check_shared_worker_forgets_a_closed_page(
    server: &Server,
    options: &LoadOptions,
) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a shared worker's manager lets go of a page that connected and was closed"
            .to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/shared-worker-frame.html");
    let _ = take_broker_passes();
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                page.text.contains("frame: gone")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) if page.text.contains("frame: gone") => {},
        Ok(page) => result.problems.push(format!(
            "the page did not remove its frame after the worker answered: it says {:?}",
            page.text.trim()
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    // The lines are in the log of the run, which the shell wrote when it was dropped. One page
    // connected (the frame's), so one page is let go of.
    let passes = take_broker_passes();
    let released =
        passes
            .iter()
            .filter(|line| {
                line.starts_with(
                    "preck-broker: content process SharedWorkerManager(http://127.0.0.1:",
                ) && line.contains("): released page ")
            })
            .count();
    if released != 1 {
        result.problems.push(format!(
            "expected the shared worker's manager to let go of the one page that connected (the frame) when it was closed, and the log says it {released} time(s): the constellation does not release a closed page from the managers' records (the manager's lines were {passes:?})"
        ));
    }
    result
}

/// The font channel of a service worker manager's process is its own gate of the first process
/// (issue #1307). Service workers are off by default, so the run switches them on. The worker
/// loads a system font by its name. Without the gate nothing is refused either, so the line that
/// the first process writes under the manager's name when the first request passes is what this
/// check looks for.
fn check_service_worker_font_channel_is_a_gate(
    server: &Server,
    options: &LoadOptions,
) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a service worker manager's font channel is a gate of its own".to_owned(),
        problems: Vec::new(),
    };
    let mut options = options.clone();
    options.shell.preferences.extend([
        "dom_serviceworker_enabled=true".to_owned(),
        "dom_fontface_enabled=true".to_owned(),
        // Without it there is no storage key, and `register` rejects before a worker starts.
        "dom_indexeddb_enabled=true".to_owned(),
    ]);
    let url = server.url("/service-worker.html");
    let _ = take_broker_passes();
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(&options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                !page.text.contains("waiting")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) if page.text.contains("worker: registered") => {},
        Ok(page) => result.problems.push(format!(
            "the page did not register its worker: it says {:?}",
            page.text.trim()
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    let passes = take_broker_passes();
    if !passes.iter().any(|line| {
        line.starts_with("preck-broker: content process ServiceWorkerManager(http://127.0.0.1:") &&
            line.ends_with(": first message passed on fonts")
    }) {
        result.problems.push(format!(
            "no message passed on the fonts channel of the service worker's manager: it is not its own gate (the channel lines were {passes:?})"
        ));
    }
    result
}

/// The channels of a shared worker's manager on which the smoke test's worker causes a message
/// to pass under the manager's name (check 37): the constellation's, and the one for a pipeline
/// namespace.
const MANAGER_CHANNELS_THAT_PASS: [&str; 2] = ["script-to-constellation", "namespace"];

/// The channel from a page's process to the first process's WebXR registry is the process's own
/// gate (issue #400, check 38, F41 of `docs/design/process-broker.md`). A page asks whether a
/// session is supported and asks for one, and a frame of its site makes its own `navigator.xr`
/// (a callback for the frame's page) and is removed (the callback is removed). The answers come
/// back through the gate, which wakes the first process's main thread when it has passed a request
/// on, and nothing is refused. Without the gate nothing is refused either, so the line that the
/// first process writes when the first request passes is what this check looks for.
fn check_webxr_registry_is_a_gate(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a page's WebXR requests pass the first process's gate and are answered"
            .to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/webxr.html");
    let _ = take_broker_passes();
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                page.text.contains("finished") || page.text.contains("not exposed")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) => {
            for wanted in [
                "supports answered",
                "request answered",
                "the frame had xr",
                "the frame is removed",
                "finished",
            ] {
                if !page.text.contains(wanted) {
                    result.problems.push(format!(
                        "the page did not say {wanted:?}: it says {:?}",
                        page.text.trim()
                    ));
                }
            }
        },
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    let passes = take_broker_passes();
    if !passes
        .iter()
        .any(|line| line.ends_with(": first message passed on webxr"))
    {
        result.problems.push(format!(
            "no message of the page's process passed on the webxr channel: its registry is not its own gate (the lines were {passes:?})"
        ));
    }
    result
}

/// A page whose address redirects to another site works there: it has its cookies, its local
/// storage and its session storage. The first process learns the site from the answer that the
/// network gives, before the page's process asks for anything of it. Without that it refuses the
/// page's own request, and the page does not load.
fn check_redirect_to_another_site(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a page that a redirect leads to another site has its cookies and storage"
            .to_owned(),
        problems: Vec::new(),
    };
    let probe = server.url("/to-localhost.html");
    let marks = ["cookie", "localStorage", "sessionStorage"];
    server.set_run(2_000);
    let (visited, refusals) = refusals_caused_by(|| visit_twice(&probe, options));
    match visited {
        Ok((first, control)) => {
            for mark in marks {
                if value(&first, mark) != "none" {
                    result.problems.push(format!(
                        "first visit: {mark} was \"{}\", expected \"none\"",
                        value(&first, mark)
                    ));
                }
                if value(&control, mark) != "seen" {
                    result.problems.push(format!(
                        "second visit: {mark} was \"{}\", expected \"seen\": the page after the redirect cannot keep its own state",
                        value(&control, mark)
                    ));
                }
            }
        },
        Err(error) => result.problems.push(format!(
            "could not load the page after the redirect: {error}"
        )),
    }
    if !server
        .hits()
        .iter()
        .any(|hit| hit.run == 2_000 && hit.path == "/redirected.html")
    {
        result.problems.push(
            "the redirect was not followed: the server never saw /redirected.html".to_owned(),
        );
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// A page loads an image, a script and a style sheet from another site, and asks it for a page of
/// JSON with `fetch` in mode `no-cors`. The first three are what the web does all the time, and
/// the first process lets them through. The fourth is an opaque answer that no page can read and
/// no content process has any use for (a page of HTML, JSON or XML): the first process answers it
/// with a network error (opaque response blocking, check 12 of `docs/design/process-broker.md`),
/// as Chromium and Firefox do, so the page's promise is rejected. Without the check the answer,
/// the whole body and the cookie that it set, is on its way to the content process, and the page
/// is told "opaque". A page of plain text, asked for the same way, is answered by an empty
/// opaque answer, so that the promise is resolved: ORB would parse the body as JavaScript to
/// decide, which the first process does not do.
fn check_opaque_answers_of_another_site(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: another site's image, script and style load; its opaque JSON does not reach the process"
            .to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/cross-site-answers.html");
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                !page.text.contains("waiting")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) => {
            for wanted in [
                "image: loaded",
                "script: loaded",
                "style: loaded",
                "json: rejected",
                "text: opaque",
            ] {
                if !page.text.contains(wanted) {
                    result.problems.push(format!(
                        "the page does not say {wanted:?}: it says {:?}",
                        page.text.trim()
                    ));
                }
            }
        },
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// A short clip plays to its end, with the events and the size that it should have, and its
/// frame reaches the screenshot (issues #460 and #1270). With `--sandbox` it plays in a media
/// process, by default in the content process, and with `--single-process` in servoshell's own
/// process.
/// The playback pipeline is the window's: servoshell calls `servo::choose_playback_pipeline()` as
/// each of its processes starts, the media process too (issue #1487). This program only starts
/// servoshell and has no media library of its own.
#[cfg(target_os = "linux")]
fn check_video_plays(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "media: a clip plays and its frame is shown".to_owned(),
        problems: Vec::new(),
    };
    let expectation = Expectation {
        contains: vec!["video 2x2: loadedmetadata canplay playing ended".to_owned()],
        // The clip's green as the decoder turns it back into RGB.
        pixels: vec![(100, 100, [0x00, 0x7d, 0x01])],
        ..Expectation::default()
    };
    let mut options = options.clone();
    options
        .shell
        .preferences
        .push("media_process_enabled=true".to_owned());
    let url = server.url("/video-plays.html");
    let loaded = Run::start(&options).and_then(|mut run| {
        let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
            expectation
                .check(&page.text, &page.screenshot_png)
                .is_empty()
        });
        // Read before the engine ends: its log is gone with the run.
        let log = run.log_tail();
        run.finish();
        page.map(|page| (page, log))
    });
    match loaded {
        Ok((page, log)) => {
            result.problems = expectation.check(&page.text, &page.screenshot_png);
            if !result.problems.is_empty() {
                result.problems.push(format!(
                    "the page text was {:?}; the log ends:\n{log}",
                    shortened(&page.text)
                ));
            }
        },
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    result
}

/// A video of another site, without `crossorigin`, seeks (issue #940): the part from the middle
/// of the file that the media element asks for reaches its process, because the first process saw
/// the start of the file sniff as video. Not under `--sandbox`, where a content process has no
/// media library, and only on Linux, where the engine is built with one.
#[cfg(target_os = "linux")]
fn check_video_of_another_site_seeks(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a video of another site seeks".to_owned(),
        problems: Vec::new(),
    };
    play_and_seek(
        server,
        options,
        &mut result,
        "/cross-site-video.html",
        3_000,
    );
    // Without a request for a part from the middle the check has tried nothing.
    if !asked_for_a_part_from_the_middle(server, 3_000, crate::server::CROSS_SITE_VIDEO_PATH) {
        result
            .problems
            .push("the server was not asked for a part from the middle of the video".to_owned());
    }
    result
}

/// The same for a video that the HTTP cache keeps, sought after the whole file has arrived: the
/// cache cuts the part out of what it stored, and says which part it is.
#[cfg(target_os = "linux")]
fn check_cached_video_of_another_site_seeks(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a cached video of another site seeks".to_owned(),
        problems: Vec::new(),
    };
    play_and_seek(
        server,
        options,
        &mut result,
        "/cross-site-video.html?kept",
        3_100,
    );
    let path = crate::server::CROSS_SITE_CACHED_VIDEO_PATH;
    if !server
        .hits()
        .iter()
        .any(|hit| hit.run == 3_100 && hit.path == path)
    {
        result
            .problems
            .push("the server was not asked for the video".to_owned());
    }
    // A request that reaches the server for a part says that the cache did not answer it.
    if asked_for_a_part_from_the_middle(server, 3_100, path) {
        result
            .problems
            .push("the server, not the cache, was asked for the part".to_owned());
    }
    result
}

/// Load the page of the video and see that it played on after the seek.
#[cfg(target_os = "linux")]
fn play_and_seek(
    server: &Server,
    options: &LoadOptions,
    result: &mut CheckResult,
    path: &str,
    number: usize,
) {
    let url = server.url(path);
    server.set_run(number);
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                !page.text.contains("waiting")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) => {
            if !page.text.contains("video: played on after the seek") {
                result.problems.push(format!(
                    "the video did not play on after the seek: the page says {:?}",
                    page.text.trim()
                ));
            }
        },
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
}

#[cfg(target_os = "linux")]
fn asked_for_a_part_from_the_middle(server: &Server, number: usize, path: &str) -> bool {
    server.hits().iter().any(|hit| {
        hit.run == number && hit.path == path && hit.part_from.is_some_and(|start| start > 0)
    })
}

/// A page with an iframe of its own site and one of another, each sent a message and sending one
/// back, that changes its title and its history. A content process says all of this to the
/// constellation and to painting about pages that the constellation put in it, or that it made for
/// an iframe (checks 13 to 18 of `docs/design/process-broker.md`, issue #396): none may be refused,
/// or the frames would not load, or would not answer.
fn check_pages_say_what_they_hold(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a page with frames of its own site and of another says what it holds"
            .to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/windows.html");
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                (page.text.contains("same-site frame: pong") &&
                    page.text.contains("cross-site frame: pong")) ||
                    page.text.contains("crashed")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) => {
            // The frame of the other site is asked about its parent, in another process, and the
            // page does not crash for it, and it answers the page's message (it loads: issue
            // #408 made the request for its document one that the first process passes on).
            if page.text.contains("crashed") {
                result
                    .problems
                    .push(format!("the page crashed: {:?}", page.text.trim()));
            }
            for wanted in [
                "same-site frame: pong",
                "cross-site frame: pong",
                "history: pushed",
            ] {
                if !page.text.contains(wanted) {
                    result.problems.push(format!(
                        "the page does not say {wanted:?}: it says {:?}",
                        page.text.trim()
                    ));
                }
            }
        },
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    // What a page says to the constellation and to painting is not refused (checks 13 to 18).
    let refused: Vec<_> = refusals
        .iter()
        .filter(|line| line.contains("script-to-constellation") || line.contains("paint"))
        .collect();
    if !refused.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refused:?}"));
    }
    result
}

/// A page with a frame of another site, which says what it holds and what its server was told about
/// the request for it (issue #408). With page content in several processes the frame's document is
/// fetched by a process of the frame's own site, which does not hold the site of the page that
/// framed it; the request is made for that page, as the Fetch Standard says (the server is told
/// `Sec-Fetch-Site: cross-site`), and the first process passes it on because the constellation
/// named that origin for that one navigation. Before, it refused the request (check 7) and the frame
/// stayed empty. It is run in one process too, where it must give the same text.
fn check_frame_of_another_site_loads(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "broker: a frame of another site loads, and its server is told that it is cross-site"
            .to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/cross-site-frame.html");
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                !page.text.contains("waiting")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) => {
            for wanted in [
                "the frame of another site loaded",
                "Sec-Fetch-Site: cross-site",
            ] {
                if !page.text.contains(wanted) {
                    result.problems.push(format!(
                        "the page does not say {wanted:?}: it says {:?}",
                        page.text.trim()
                    ));
                }
            }
        },
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// A frame reloads itself, follows a link in itself, sends a form with `GET` and with `POST`, sets
/// `location` to a page of its site and to one of another, and Back shows the page before (issue
/// #843). With page content in several processes a frame of another site is in a process of its
/// own, and the parent's process, which makes the number of the new page, must not be the one
/// that says what is loaded: it does not hold the frame's site. `chain` names the sites of the
/// frames from the outside in. It is run in one process too, where it must give the same text.
fn check_frame_navigates_itself(
    server: &Server,
    chain: &str,
    options: &LoadOptions,
) -> CheckResult {
    let mut result = CheckResult {
        name: format!("frames: a frame navigates itself, sites {chain}"),
        problems: Vec::new(),
    };
    let url = server.url(&format!("/self-navigation.html?chain={chain}"));
    // The history is 1 long at the start: this page took the place of the `about:blank` that the
    // tab began with (issue #1170).
    let wanted = format!(
        "frame {}: first: first GET - length 1 events 1; reload: first GET - length 1 events 2; \
         link: link GET - length 2 events 3; get: form GET - length 3 events 4; post: post POST \
         q=sent length 4 events 5; location: loc GET - length 5 events 6; away: away GET - length \
         6 events 7; back: loc GET - length 6 events 8{}.",
        chain.replace(',', " in "),
        // Back loads the page before again (issue #832). Then two loads asked for in a row: the
        // second alone is shown. Then one that the frame has gone Back from before it was
        // answered: only the page gone back to loads, and the next load works.
        if chain == "b" {
            "; twice: two GET - length 6 events 9; left, loaded loc: loc GET - length 6 events \
             10; link: link GET - length 6 events 11"
        } else {
            ""
        }
    );
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, 6 * PAGE_PATIENCE, |page| {
                !page.text.contains("waiting")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) if page.text.contains(&wanted) => {},
        Ok(page) => result
            .problems
            .push(format!("expected {wanted:?}, got {:?}", page.text.trim())),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// A frame of another site hears that it came into view although nothing asks the browser for
/// anything meanwhile (issue #711): being told so is reason enough for it to update its
/// rendering. Only the server is watched, as every question to the browser over WebDriver updates
/// the rendering of all frames.
fn check_frame_of_another_site_hears_unasked(
    server: &Server,
    options: &LoadOptions,
) -> CheckResult {
    let mut result = CheckResult {
        name: "frames: a frame of another site hears that it came into view, unasked".to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/unasked-frame.html");
    let outcome = Run::start(options).and_then(|mut run| {
        let outcome = open_page(&mut run.client, &url).map(|()| {
            let deadline = Instant::now() + PAGE_PATIENCE;
            loop {
                let heard = server
                    .hits()
                    .iter()
                    .any(|hit| hit.path == "/unasked-frame-in-view");
                if heard || Instant::now() >= deadline {
                    break heard;
                }
                sleep(Duration::from_millis(100));
            }
        });
        run.finish();
        outcome
    });
    match outcome {
        Ok(true) => {},
        Ok(false) => result
            .problems
            .push("the frame never said that its text was in view".to_owned()),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    result
}

/// A page that is left while its frames load does not crash, and the frames that arrive then are
/// still frames of that page (issue #659): after Back, a frame of the page's origin and one of
/// another site see the page as their parent, and `frame-ancestors 'none'` still refuses a frame.
fn check_page_left_while_frames_load(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "frames: a page that is left while its frames load does not crash".to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/left-frames.html");
    let origin = server.url("");
    let wanted = format!("left page: cross sees {origin}; same sees {origin}.");
    let (outcome, refusals) = refusals_caused_by(|| {
        let mut run = Run::start(options)?;
        let outcome = open_page(&mut run.client, &url).map(|()| {
            // The session goes to another page and back by itself. A reading can fail while it
            // does, so only the time ends the wait.
            let deadline = Instant::now() + PAGE_PATIENCE;
            loop {
                let text = run.client.page_text();
                if text.as_ref().is_ok_and(|text| text.contains(&wanted)) ||
                    Instant::now() >= deadline
                {
                    break (text, run.log_tail());
                }
                sleep(Duration::from_millis(100));
            }
        });
        run.finish();
        outcome
    });
    match outcome {
        Ok((Ok(text), _)) if text.contains(&wanted) => {},
        Ok((text, log)) => result.problems.push(format!(
            "expected {wanted:?}, got {:?}; the log ends:\n{log}",
            text.map(|text| text.trim().to_owned())
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// A frame whose response arrives while its page is away runs its scripts once the page is shown
/// again, each once, those of its parser in order, and none while the page is away (issue #736).
/// Nothing is kept of a response that the frame may not show.
fn check_scripts_of_frames_left_while_loading(
    server: &Server,
    options: &LoadOptions,
) -> CheckResult {
    let ran = "ran inline1 blocking inline2 defer module module-src, async 1, while away 0";
    check_left_page(
        server,
        options,
        "frames: the scripts of a frame that loads while its page is away run after Back",
        "/left-scripts.html",
        &format!(
            "left page: held-cross {ran}; held-same {ran}; split-cross {ran}; \
             split-held-same {ran}; refused asked 1."
        ),
    )
}

/// A frame that receives more than is kept of a response while its page is away: its fetch is
/// cancelled, the whole page is loaded again after Back, and the frame is asked for a second time
/// (issue #736).
fn check_frame_larger_than_kept(server: &Server, options: &LoadOptions) -> CheckResult {
    check_left_page(
        server,
        options,
        "frames: a page is loaded again when a frame got more than is kept while it was away",
        "/left-big.html",
        "left big page: loaded again; big-cross ran inline1 blocking inline2 defer module \
         module-src, async 1, request 2, cut off true.",
    )
}

/// A request ends when its document can no longer be shown or throws the rest of the answer
/// away, and a `keepalive` request goes on (issue #795).
fn check_requests_end_with_their_documents(server: &Server, options: &LoadOptions) -> CheckResult {
    check_left_page(
        server,
        options,
        "network: a request ends when its document can no longer be shown",
        "/unending.html",
        "unending: refused true; media document true; stopped true; late true; removed true; \
         quiet true; video true; tab true; picture 1; keepalive true.",
    )
}

/// Opens a page that leaves itself and comes back, and waits for the text that it then shows.
fn check_left_page(
    server: &Server,
    options: &LoadOptions,
    name: &str,
    path: &str,
    wanted: &str,
) -> CheckResult {
    let mut result = CheckResult {
        name: name.to_owned(),
        problems: Vec::new(),
    };
    let url = server.url(path);
    let outcome = Run::start(options).and_then(|mut run| {
        let outcome = open_page(&mut run.client, &url).map(|()| {
            // The session goes to another page and back by itself. A reading can fail while it
            // does, so only the time ends the wait. Twice the usual time: the page takes some
            // seconds by itself, and one frame's response is large.
            let deadline = Instant::now() + 2 * PAGE_PATIENCE;
            loop {
                let text = run.client.page_text();
                if text.as_ref().is_ok_and(|text| text.contains(wanted)) ||
                    Instant::now() >= deadline
                {
                    break (text, run.log_tail());
                }
                sleep(Duration::from_millis(100));
            }
        });
        run.finish();
        outcome
    });
    match outcome {
        Ok((Ok(text), _)) if text.contains(wanted) => {},
        Ok((text, log)) => result.problems.push(format!(
            "expected {wanted:?}, got {:?}; the log ends:\n{log}",
            text.map(|text| text.trim().to_owned())
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    result
}

/// Back over a frame whose first page has to be loaded again, in a new process where no other page
/// keeps the old one: `contentWindow` and `contentDocument` are those of the frame that is shown,
/// before, during and after that load (issue #740), and the `<iframe>` gets one `load` event for
/// each load (issue #792). A new address for the frame during such a load leaves no closed page in
/// the history (issue #793). `first` and `mid` say whether the first page and the later ones are
/// of the page's own origin (`same`) or of another site (`other`).
fn check_back_over_a_frame(
    server: &Server,
    first: &str,
    mid: &str,
    options: &LoadOptions,
) -> CheckResult {
    let result = CheckResult {
        name: format!("frames: Back over a frame, first page {first}, later pages {mid}"),
        problems: Vec::new(),
    };
    let url = server.url(&format!("/back-frames.html?first={first}&mid={mid}"));
    let document = |which: &str, page: &'static str| {
        if which == "same" { page } else { "hidden" }
    };
    let wanted = format!(
        "back frame: before answer 1, document {}; during answer 3, document {}; after answer 1, \
         document {0}; load events 1 1 1 1; one step answer 1, document {0}, load events 1, \
         loaded again 1 times; new address going back during the load, answer 7, document {}, load \
         events 1, Back answer 6, document {}, then answer 5, document {}; going forward during \
         the load, answer 10, document {}, load events 1, Back answer 7, document {}, then answer \
         6, document {}; over a shown page during the load, load events 1; removed during the \
         load, load events 0.",
        document(first, "1"),
        document(mid, "3"),
        document(mid, "7"),
        document(mid, "6"),
        document(mid, "5"),
        document(mid, "10"),
        document(mid, "7"),
        document(mid, "6"),
    );
    check_page_with_one_step_of_history(result, &url, &wanted, options)
}

/// New addresses for two frames while history loads both again: no page that is shown is closed,
/// and Back leads to the pages that were shown (issue #892).
fn check_new_addresses_over_two_frames(server: &Server, options: &LoadOptions) -> CheckResult {
    let result = CheckResult {
        name: "frames: new addresses while history loads two frames again".to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/back-two-frames.html");
    let wanted = "two frames: during the load, c and b2; then c and d; Back c and b2; Back a3 \
                  and b2.";
    check_page_with_one_step_of_history(result, &url, wanted, options)
}

/// Waits for the page at `url` to say what it saw, with one step of history kept, and compares
/// it with `wanted`.
fn check_page_with_one_step_of_history(
    mut result: CheckResult,
    url: &str,
    wanted: &str,
    options: &LoadOptions,
) -> CheckResult {
    let mut options = options.clone();
    // One step of history is kept, so that going back two steps loads the page again.
    options
        .shell
        .preferences
        .push("session_history_max_length=1".to_owned());
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(&options).and_then(|mut run| {
            // The longest of the pages takes about 30 seconds by its own delays and pauses.
            // On Windows each load from `localhost`, the other site, takes some seconds more.
            let page = collect_page_when(&mut run, url, 12 * PAGE_PATIENCE, |page| {
                !page.text.contains("waiting")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) if page.text.contains(wanted) => {},
        Ok(page) => result
            .problems
            .push(format!("expected {wanted:?}, got {:?}", page.text.trim())),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// History in a frame of a page that stays loads the frame's document again, with its
/// `history.state`, and keeps a document that a form was sent to (issue #832). `frame` says
/// whether the frame is of the page's own origin (`same`) or of another site (`other`).
fn check_frame_history(server: &Server, frame: &str, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: format!("frames: history in a frame of {frame} origin"),
        problems: Vec::new(),
    };
    let url = server.url(&format!("/frame-history.html?where={frame}"));
    // Also a frame whose site's process has ended, which is loaded again in another one, has
    // the states of its entries: the first process sends them (issue #1454).
    let another_process = concat!(
        r##"m loaded {"v":"two"} {"v":"two"}#two, 1 load; "##,
        r##"back: m popped {"v":"one"}#one, 0 load; "##,
        r##"forward: m popped {"v":"two"}#two, 0 load; "##,
        r##"back: m popped {"v":"one"}#one, 0 load"##,
    );
    let before = concat!(
        "frame history: b loaded null null, 1 load; length +3; ",
        r##"back: a loaded {"v":"two"} {"v":"two"}#two, 1 load; typed ""; "##,
        r##"back: a popped {"v":"one"}#one, 0 load; "##,
        "back: a popped null, 0 load; ",
        "forward 3: b loaded null null, 1 load; ",
        r##"back 2: a loaded {"v":"one"} {"v":"one"}#one, 1 load; "##,
        "forward 2: b loaded null null, 1 load; ",
        r##"frame's back: a loaded {"v":"two"} {"v":"two"}#two, 1 load; "##,
        "length +3; ",
        "whole page: c marked true, 0 load, 0 loaded again; ",
        "back to the form's answer: 0 load; forward: e loaded null null, 1 load; ",
        "after 204: g still shown; ",
        "moved: moved loaded null null#one, 1 load; ",
    );
    let elsewhere = concat!(
        r##"i loaded {"v":"two"} {"v":"two"}#two, 1 load; "##,
        "k loaded null null, 1 load",
    );
    let wanted = format!(
        "{before}elsewhere: {elsewhere}; another process: {another_process}; \
         q loaded null null, 1 load."
    );
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            // The page pauses after each step for about 25 seconds in all.
            let page = collect_page_when(&mut run, &url, 12 * PAGE_PATIENCE, |page| {
                // The text is empty while the whole page is left for another one.
                page.text.contains("frame history:") && !page.text.contains("waiting")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) if page.text.contains(&wanted) => {},
        Ok(page) => result
            .problems
            .push(format!("expected {wanted:?}, got {:?}", page.text.trim())),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// A page that is loaded again from the history, or reloaded, has the limits that the frame or
/// window that holds it has then, not none (issue #925).
fn check_sandbox_after_back(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "sandbox: Back and reload keep the limits of a frame and of its window".to_owned(),
        problems: Vec::new(),
    };
    let mut options = options.clone();
    // One step of history is kept, so that going back two steps loads the page again.
    options
        .shell
        .preferences
        .push("session_history_max_length=1".to_owned());
    let sandboxed = "null under own";
    let free = "own under own";
    let cases = vec![
        ("no-scripts", "first nothing; back nothing".to_owned()),
        ("scripts", format!("first {sandboxed}; back {sandboxed}")),
        // The attribute is changed after the last load, before Back.
        ("added", format!("first {free}; back {sandboxed}")),
        (
            "removed",
            format!("first {sandboxed}; back {free}; parent reads yes"),
        ),
        (
            "referrer",
            "first own under null; back own under null".to_owned(),
        ),
        (
            "referrer-added",
            format!("first {free}; back own under null"),
        ),
        ("reload", format!("first {free}; reloaded {sandboxed}")),
        (
            "popup",
            "first null under none; back null under none".to_owned(),
        ),
        (
            "popup-escape",
            "first own under none; back own under none".to_owned(),
        ),
        // A frame of another site does not see its own `<iframe>`, so only its parent's page
        // knows the flags, also when the frame asks for itself from another process.
        (
            "reload-other",
            "first other under own; reloaded null under own".to_owned(),
        ),
    ];
    let (outcome, refusals) = refusals_caused_by(|| {
        let mut run = Run::start(&options)?;
        for (case, wanted) in &cases {
            let url = server.url(&format!("/sandbox-back.html?case={case}"));
            let wanted = format!("sandbox back, {case}: {wanted}.");
            match collect_page_when(&mut run, &url, 4 * PAGE_PATIENCE, |page| {
                !page.text.contains("waiting")
            }) {
                Ok(page) if page.text.contains(&wanted) => {},
                Ok(page) => result
                    .problems
                    .push(format!("expected {wanted:?}, got {:?}", page.text.trim())),
                Err(error) => result
                    .problems
                    .push(format!("could not load the page of {case}: {error}")),
            }
        }
        run.finish();
        Ok::<_, Error>(())
    });
    if let Err(error) = outcome {
        result
            .problems
            .push(format!("could not start the browser: {error}"));
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// Frames of other sites inside each other: the last one names every page above it, a page of a
/// third site as well as one of the site at the top, and the first process refuses no question for
/// that (issue #737, check 17 of `docs/design/process-broker.md`). Then the page is left, comes
/// back with Back, and the frames that it makes then see the same.
fn check_ancestors_on_several_levels(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "frames: a frame names the pages above it on several levels, also after Back"
            .to_owned(),
        problems: Vec::new(),
    };
    let port = server.port();
    let url = server.url(&format!(
        "/levels-top.html?third=localhost,{THIRD_SITE}/levels.html\
         &top=localhost,127.0.0.1/levels.html"
    ));
    let seen = format!("http://localhost:{port} http://127.0.0.1:{port}");
    let wanted = format!(
        "levels: again third: {seen}; again top: {seen}; first third: {seen}; first top: {seen}."
    );
    let (outcome, refusals) = refusals_caused_by(|| {
        let mut run = Run::start(options)?;
        let outcome = open_page(&mut run.client, &url).map(|()| {
            // The session goes to another page and back by itself. A reading can fail while it
            // does, so only the time ends the wait.
            let deadline = Instant::now() + 6 * PAGE_PATIENCE;
            loop {
                let text = run.client.page_text();
                if text.as_ref().is_ok_and(|text| text.contains(&wanted)) ||
                    Instant::now() >= deadline
                {
                    break (text, run.log_tail());
                }
                sleep(Duration::from_millis(100));
            }
        });
        run.finish();
        outcome
    });
    match outcome {
        Ok((Ok(text), _)) if text.contains(&wanted) => {},
        Ok((text, log)) => result.problems.push(format!(
            "expected {wanted:?}, got {:?}; the log ends:\n{log}",
            text.map(|text| text.trim().to_owned())
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// How often the page of two sites that hold frames of each other is loaded. Where one script
/// thread asked the other, about every second load stopped for good.
const EACH_OTHER_LOADS: usize = 25;

/// Pages of two sites that hold frames of each other, all opened at once: every load ends, and the
/// last frame of each chain names the pages above it (issue #1260). One engine loads the page
/// again and again; the first load that does not end, ends the check.
fn check_frames_of_each_other(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: format!(
            "frames: two sites that hold frames of each other answer, {EACH_OTHER_LOADS} times"
        ),
        problems: Vec::new(),
    };
    let wanted = "each other: all 6 right.";
    let (outcome, refusals) = refusals_caused_by(|| {
        let mut run = Run::start(options)?;
        let outcome = (1..=EACH_OTHER_LOADS).try_for_each(|load| {
            let url = server.url(&format!("/each-other.html?load={load}"));
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                !page.text.contains("waiting")
            })
            .map_err(|error| Error::new(format!("load {load}: {error}")))?;
            if page.text.contains(wanted) {
                return Ok(());
            }
            Err(Error::new(format!(
                "load {load}: expected {wanted:?}, got {:?}; the log ends:\n{}",
                page.text.trim(),
                run.log_tail()
            )))
        });
        run.finish();
        outcome
    });
    if let Err(error) = outcome {
        result.problems.push(error.to_string());
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// The origin of a sandboxed frame is opaque. A frame below it that says `frame-ancestors 'self'`
/// is refused, and asking does not crash the engine (issue #659).
fn check_frame_below_a_sandboxed_frame(server: &Server, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "frames: frame-ancestors refuses a frame below a sandboxed frame".to_owned(),
        problems: Vec::new(),
    };
    let url = server.url("/opaque-top.html");
    let wanted = "opaque ancestor: the frame was refused.";
    let (page, refusals) = refusals_caused_by(|| {
        Run::start(options).and_then(|mut run| {
            let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
                !page.text.contains("waiting")
            });
            run.finish();
            page
        })
    });
    match page {
        Ok(page) if page.text.contains(wanted) => {},
        Ok(page) => result
            .problems
            .push(format!("expected {wanted:?}, got {:?}", page.text.trim())),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !refusals.is_empty() {
        result
            .problems
            .push(format!("the first process refused: {refusals:?}"));
    }
    result
}

/// The options with [`PAGE_LOG`] as the `RUST_LOG` of every engine, unless the person who runs
/// the test has set one. A check with a log of its own sets it after this one, and that counts.
fn with_page_log(options: &SmokeOptions, rust_log_is_set: bool) -> SmokeOptions {
    let mut options = options.clone();
    if !rust_log_is_set {
        options
            .load
            .shell
            .environment
            .push(("RUST_LOG".to_owned(), PAGE_LOG.to_owned()));
    }
    options
}

/// Adds to a check that failed what the logs of its engines say of trouble (issue #1882): a check
/// that says "no such window" does not say what closed the window. A check that passed says
/// nothing.
fn add_trouble(result: &mut CheckResult, trouble: Vec<String>) {
    if !result.passed() {
        result.problems.extend(
            trouble
                .into_iter()
                .map(|line| format!("servoshell log: {line}")),
        );
    }
}

/// The time since `since`, which becomes `now`: the next time is counted from here.
fn lap(since: &mut Instant, now: Instant) -> Duration {
    now.duration_since(std::mem::replace(since, now))
}

/// The line of a check, with the time that it took.
fn result_line(result: &CheckResult, took: Duration) -> String {
    let mark = if result.passed() { "ok  " } else { "FAIL" };
    format!("{mark}  {} ({:.1} s)", result.name, took.as_secs_f32())
}

fn print_problems(result: &CheckResult) {
    for problem in &result.problems {
        println!("        {problem}");
    }
}

/// The names (without extension) of the pages in a directory, sorted.
fn list_pages(dir: &Path) -> Result<Vec<String>> {
    let entries =
        fs::read_dir(dir).context(format!("cannot read the pages directory {}", dir.display()))?;
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "html")
        })
        .filter_map(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    if names.is_empty() {
        return Err(Error::new(format!(
            "no .html pages in {}: a smoke test that tests nothing must not pass",
            dir.display()
        )));
    }
    Ok(names)
}

/// The pages that were asked for, each with or without `.html`.
fn named_pages(pages: &[String], wanted: &[String]) -> Result<Vec<String>> {
    wanted
        .iter()
        .map(|given| {
            let name = given.strip_suffix(".html").unwrap_or(given);
            pages
                .iter()
                .find(|page| *page == name)
                .cloned()
                .ok_or_else(|| Error::new(format!("there is no page {given:?}")))
        })
        .collect()
}

fn check_page(server: &Server, name: &str, options: &SmokeOptions) -> CheckResult {
    let mut result = CheckResult {
        name: format!("{name}.html"),
        problems: Vec::new(),
    };
    let expectation = match fs::read_to_string(options.pages_dir.join(format!("{name}.expect")))
        .map_err(Error::from)
        .and_then(|source| Expectation::parse(&source))
    {
        Ok(expectation) => expectation,
        Err(error) => {
            result.problems.push(format!("{name}.expect: {error}"));
            return result;
        },
    };
    if expectation.skipped_here() {
        // Said in the name, so that a log shows which pages did not run (F38 in the design).
        result.name = format!("{name}.html (skipped on {})", std::env::consts::OS);
        return result;
    }
    // A page may finish after its load event (fetch.html does): read it until its rules hold.
    let url = server.url(&format!("/{name}.html"));
    let loaded = Run::start(&options.load).and_then(|mut run| {
        let page = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
            expectation
                .check(&page.text, &page.screenshot_png)
                .is_empty()
        });
        run.finish();
        page
    });
    let page = match loaded {
        Ok(page) => page,
        Err(error) => {
            result
                .problems
                .push(format!("could not load the page: {error}"));
            return result;
        },
    };
    if let Some(out_dir) = &options.out_dir {
        let _ = fs::write(out_dir.join(format!("{name}.png")), &page.screenshot_png);
        let _ = fs::write(out_dir.join(format!("{name}.txt")), &page.text);
    }
    result.problems = expectation.check(&page.text, &page.screenshot_png);
    // Say what was read instead: "still waiting" and "failed" call for different repairs.
    if result
        .problems
        .iter()
        .any(|problem| problem.starts_with("the page text"))
    {
        result
            .problems
            .push(format!("the page text was {:?}", shortened(&page.text)));
    }
    result
}

/// The text with its whitespace squashed, and cut after 200 characters.
fn shortened(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let text = words.join(" ");
    // Long enough for a page that names the waits it has open (media-reclaim.js, issue #1855).
    if text.chars().count() <= 1000 {
        return text;
    }
    let mut cut: String = text.chars().take(1000).collect();
    cut.push('…');
    cut
}

/// An engine that cannot have the port of its WebDriver server must be reported as not started.
/// The one that has the port answers there, and whoever took that answer for its own engine would
/// drive another run's, and break it (issue #1371).
fn check_taken_port(options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "webdriver: an engine whose port is taken is not taken for the one that has it"
            .to_owned(),
        problems: Vec::new(),
    };
    let first = match Shell::start(&options.shell) {
        Ok(shell) => shell,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    let mut taken = options.shell.clone();
    taken.port = Some(first.port());
    match Shell::start(&taken) {
        Ok(_) => result.problems.push(format!(
            "a second engine on port {} was reported as ready",
            first.port()
        )),
        Err(error)
            if error
                .to_string()
                .contains("could not start its WebDriver server") => {},
        Err(error) => result
            .problems
            .push(format!("the second engine failed in another way: {error}")),
    }
    result
}

/// A port on the loopback address where nothing listens, for as long as the socket lives. It is
/// bound, so that no server that asks for a free port is given it (issue #2295).
fn nobody_there() -> std::io::Result<(Socket, u16)> {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None)?;
    socket.bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into())?;
    let address = socket.local_addr()?.as_socket();
    let port = address.ok_or_else(|| std::io::Error::other("not an internet address"))?;
    Ok((socket, port.port()))
}

/// A page that cannot be loaded must be reported as an error, not as a page: nothing listens on
/// the address, and the engine's own "could not load" page must not pass for a result.
fn check_unreachable(options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "a page that cannot be loaded is reported as an error".to_owned(),
        problems: Vec::new(),
    };
    let (_held, port) = match nobody_there() {
        Ok(held) => held,
        Err(error) => {
            result.problems.push(format!(
                "cannot find a port that nothing listens on: {error}"
            ));
            return result;
        },
    };
    let mut options = options.clone();
    options
        .shell
        .environment
        .push(("RUST_LOG".to_owned(), UNREACHABLE_LOG.to_owned()));
    let mut run = match Run::start(&options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    // Nothing listens on the port, so the connection is refused.
    let page = collect_page(&mut run, &format!("http://127.0.0.1:{port}/"));
    let log = run.log_tail();
    run.finish();
    match page {
        Ok(page) => result.problems.push(format!(
            "loading an address nothing listens on gave a page (title {:?}, text {:?}) instead of an error",
            page.title, page.text
        )),
        Err(error) if error.to_string().contains("could not be loaded") => {},
        Err(error) => result
            .problems
            .push(format!("expected \"could not be loaded\", got: {error}")),
    }
    if !result.problems.is_empty() {
        result
            .problems
            .push(format!("servoshell's output ends with:\n{log}"));
    }
    result
}

/// In the default mode, a page must really run in a content process: servoshell also starts
/// when it cannot do that, and the pages would pass all the same. And when the engine is
/// stopped, its content processes must go with it.
fn check_multiprocess(server: &Server, page: &str, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "multi-process: the page runs in a content process, and none is left behind"
            .to_owned(),
        problems: Vec::new(),
    };
    let mut run = match Run::start(options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    let found = collect_page(&mut run, &server.url(&format!("/{page}.html")))
        .and_then(|_| run.content_processes());
    run.finish();
    let content = match found {
        Ok(content) => content,
        Err(error) => {
            result
                .problems
                .push(format!("could not look for content processes: {error}"));
            return result;
        },
    };
    if content.is_empty() {
        result.problems.push(
            "servoshell was started with --multiprocess, but it has no content process: the \
             page ran in the servoshell process itself"
                .to_owned(),
        );
        return result;
    }
    // The engine has been asked to stop, and has. Give its content processes a moment.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match running_content_processes(&content) {
            Ok(left) if left.is_empty() => break,
            Ok(left) if Instant::now() >= deadline => {
                result.problems.push(format!(
                    "content process(es) {left:?} were still running 5 s after the engine stopped"
                ));
                break;
            },
            Ok(_) => sleep(Duration::from_millis(100)),
            Err(error) => {
                result.problems.push(format!(
                    "could not look for content processes left behind: {error}"
                ));
                break;
            },
        }
    }
    result
}

/// The first process's limit on open descriptors in several processes (#511, review round 1). The
/// bounds of what the first process holds for a content process, and the limit that a child is
/// given, are for the 8,192 that the first process raises its own limit to when it starts. A
/// program that is started the way a desktop starts it (1,024) must still end up with that limit
/// in the first process, and its children with a lower one; and a page of 400 fetches in flight
/// at once (`gallery.html`) must load, which at 1,024 it does not if the first process holds three
/// descriptors for each of them and has not raised its limit.
#[cfg(target_os = "linux")]
fn check_first_process_raises_its_descriptor_limit(
    server: &Server,
    options: &LoadOptions,
) -> CheckResult {
    let mut result = CheckResult {
        name:
            "multi-process: the first process raises its limit on descriptors, and a page of 400 \
               fetches loads from a start with 1,024"
                .to_owned(),
        problems: Vec::new(),
    };
    let mut options = options.clone();
    options.shell.descriptor_limit = Some(1024);
    let mut run = match Run::start(&options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    let earlier = server.hits().len();
    let page = collect_page_when(
        &mut run,
        &server.url("/gallery.html"),
        PAGE_PATIENCE,
        |page| page.text.contains("400 of 400"),
    );
    let engine = run.engine_process();
    let content = run.content_processes();
    // Look at the limits while the processes still run.
    let first = engine.map(crate::shell::open_files_limit);
    let children: Vec<_> = content
        .iter()
        .flatten()
        .map(|pid| (*pid, crate::shell::open_files_limit(*pid)))
        .collect();
    run.finish();
    match page {
        Ok(page) if page.text.contains("400 of 400 fetched, 0 failed") => {},
        Ok(page) => result.problems.push(format!(
            "the page of 400 fetches does not say that all arrived: {:?}",
            page.text.trim()
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    if !result.problems.is_empty() {
        result
            .problems
            .push(gallery_requests(&server.hits()[earlier..]));
    }
    match first {
        Some(Ok((Some(soft), Some(hard)))) => {
            let wanted = hard.min(8192);
            if soft < wanted {
                result.problems.push(format!(
                    "the first process has {soft} descriptors (hard limit {hard}), and the bounds \
                     of the first process assume {wanted}"
                ));
            }
            for (pid, limit) in &children {
                match limit {
                    Ok((Some(child), _)) if *child < soft => {},
                    other => result.problems.push(format!(
                        "content process {pid} has {other:?} descriptors, which is not below the \
                         first process's {soft}"
                    )),
                }
            }
            if children.is_empty() {
                result
                    .problems
                    .push("the page ran in no content process".to_owned());
            }
        },
        Some(Ok(other)) => result
            .problems
            .push(format!("the first process has no limit to read: {other:?}")),
        Some(Err(error)) => result
            .problems
            .push(format!("could not read the first process's limit: {error}")),
        None => result
            .problems
            .push("the engine has no process id".to_owned()),
    }
    result
}

/// Several frames of other sites that are heavy at once (issue #532): all content
/// processes together take from one budget of descriptors of the first process, and honest
/// heavy pages must fit in it. Each frame is `gallery.html` on a loopback address of its own, so
/// in a process of its own.
#[cfg(target_os = "linux")]
fn check_heavy_frames_of_other_sites(
    server: &Server,
    pages_dir: &Path,
    options: &LoadOptions,
    what: &str,
    query: &str,
    totals: &[usize],
) -> CheckResult {
    let mut result = CheckResult {
        name: format!(
            "multi-process: {} frames of other sites with {what} each load at once",
            totals.len()
        ),
        problems: Vec::new(),
    };
    let sites: Result<Vec<Server>> = (2..)
        .take(totals.len())
        .map(|host| Server::start_on(Ipv4Addr::new(127, 0, 0, host), pages_dir))
        .collect();
    let sites = match sites {
        Ok(sites) => sites,
        Err(error) => {
            result
                .problems
                .push(format!("could not serve the frames: {error}"));
            return result;
        },
    };
    let frames: Vec<String> = sites
        .iter()
        .map(|site| site.url(&format!("/gallery.html?{query}")))
        .collect();
    let url = server.url(&format!("/gallery-frames.html#{}", frames.join(",")));
    // The load event waits for every frame's images, and three frames can take a debug build
    // longer than one page may take. The check is that all arrive, not how fast.
    let options = LoadOptions {
        page_load_timeout: HEAVY_PATIENCE,
        ..options.clone()
    };
    let mut run = match Run::start(&options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    let all = format!("{0} of {0} fetched, 0 failed", totals[0]);
    let all_say = |text: &str| text.matches(&all).count() == totals.len();
    let done = |text: &str| galleries_ended(text, totals[0]) == totals.len();
    // (The load event has a bound of its own, `page_load_timeout`, set above.)
    let progress = || {
        let frames: Vec<String> = sites
            .iter()
            .zip(totals)
            .enumerate()
            .map(|(index, (site, total))| {
                let hits = site.hits();
                let asked = hits.iter().any(|hit| hit.path == "/gallery.html");
                format!(
                    "frame {} ({}asked for): {}",
                    index + 1,
                    if asked { "" } else { "not " },
                    request_counts(&hits, *total)
                )
            })
            .collect();
        frames.join("; ")
    };
    let page = collect_heavy_text(&mut run, &url, &result.name, progress, done);
    if !page.as_ref().is_ok_and(|text| all_say(text)) {
        let hits: Vec<Hit> = sites.iter().flat_map(Server::hits).collect();
        result
            .problems
            .push(how_far(&hits, totals.iter().sum(), &mut run));
    }
    let content = run.content_processes();
    run.finish();
    let loaded = page.is_ok();
    match page {
        Ok(text) if all_say(&text) => {},
        Ok(text) => result.problems.push(format!(
            "not every frame says that all its fetches arrived: {:?}",
            text.trim()
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    // The page's own process and one for each of the four sites.
    match content {
        Ok(content) if content.len() > totals.len() || !loaded => {},
        Ok(content) => result.problems.push(format!(
            "the page and its frames ran in only {} content processes",
            content.len()
        )),
        Err(error) => result
            .problems
            .push(format!("could not list the content processes: {error}")),
    }
    result
}

/// Heavy pages (issue #532), each of which asks for more at once than the first process answers
/// into for one process (1,024): all of it arrives, because the content process has at most 100
/// requests under way and the others wait in it.
#[cfg(target_os = "linux")]
fn check_heavy_pages(server: &Server, options: &LoadOptions, report: &mut impl FnMut(CheckResult)) {
    [
        ("1,500 fetches", "total=1500&delay=500", 1500),
        ("1,500 images", "load=images&total=1500&delay=500", 1500),
        (
            "1,500 keepalive fetches",
            "load=keepalive&total=1500&delay=500",
            1500,
        ),
    ]
    .into_iter()
    .for_each(|(what, query, total)| {
        let name = format!("multi-process: a page of {what} at once loads them all");
        let url = server.url(&format!("/gallery.html?{query}"));
        // Each is reported before the next runs: what the logs say belongs to it.
        report(check_all_arrive(server, options, name, &url, total, 1));
    });
}

/// Load `url` and wait until it says `frames` times that all `total` arrived.
#[cfg(target_os = "linux")]
fn check_all_arrive(
    server: &Server,
    options: &LoadOptions,
    name: String,
    url: &str,
    total: usize,
    frames: usize,
) -> CheckResult {
    let mut result = CheckResult {
        name,
        problems: Vec::new(),
    };
    let mut run = match Run::start(options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    let all = format!("{total} of {total} fetched, 0 failed");
    let all_say = |text: &str| text.matches(&all).count() == frames;
    // Up to 100 rounds, and the work of a debug build.
    let before = server.hits().len();
    let started = Instant::now();
    let progress = || request_counts(&server.hits().split_off(before), total * frames);
    let done = |text: &str| galleries_ended(text, total) == frames;
    let page = collect_heavy_text(&mut run, url, &result.name, progress, done);
    println!("        {}: {} s", result.name, started.elapsed().as_secs());
    if !page.as_ref().is_ok_and(|text| all_say(text)) {
        let hits = server.hits().split_off(before);
        result
            .problems
            .push(how_far(&hits, total * frames, &mut run));
    }
    run.finish();
    match page {
        Ok(text) if all_say(&text) => {},
        Ok(text) => result.problems.push(format!(
            "the page does not say that all arrived: {:?}",
            text.trim()
        )),
        Err(error) => result
            .problems
            .push(format!("could not load the page: {error}")),
    }
    result
}

/// How many galleries of `total` say in `text` that every request has ended, arrived or failed.
/// A heavy check waits for this and no longer: a page where one request failed never says that
/// all arrived, and the check would stand until its limit without saying so (issue #1656).
#[cfg(target_os = "linux")]
fn galleries_ended(text: &str, total: usize) -> usize {
    text.split("Gallery: ")
        .skip(1)
        .filter(|says| {
            // "N of T fetched, M failed"
            let words: Vec<&str> = says
                .split([' ', ',', ';', '\n'])
                .filter(|word| !word.is_empty())
                .take(5)
                .collect();
            let number = |at: usize| words.get(at).and_then(|word| word.parse::<usize>().ok());
            matches!(
                (number(0), number(4)),
                (Some(fetched), Some(failed)) if fetched + failed == total
            )
        })
        .count()
}

/// [`collect_text_when`] for a heavy page, watched: when `progress` stands still, and at the
/// limit, the check `name` says how far the page came and what the engine's threads do, and at
/// the limit the engine is ended (issue #1656).
#[cfg(target_os = "linux")]
fn collect_heavy_text(
    run: &mut Run,
    url: &str,
    name: &str,
    progress: impl Fn() -> String + Send,
    finished: impl Fn(&str) -> bool,
) -> Result<String> {
    let engine = run.engine_process();
    // What the page said last: the report of a page that stands needs it, and it cannot be read
    // any more once the engine is ended.
    let seen = std::sync::Mutex::new(String::new());
    let said = &seen;
    let (page, ended) = watched(
        HEAVY_WATCH,
        move || with_page_text(progress(), &said.lock().unwrap()),
        move || engine.map_or_else(String::new, |pid| threads_of(&processes_of_engine(pid))),
        |line| println!("        {name}: {line}"),
        move || {
            if let Some(pid) = engine {
                end_engine(pid);
            }
        },
        || {
            collect_text_when(run, url, HEAVY_PATIENCE, |text| {
                *seen.lock().unwrap() = text.to_owned();
                finished(text)
            })
        },
    );
    if ended {
        return Err(Error::new(format!(
            "the page had not finished after {} s, and the engine was ended",
            HEAVY_WATCH.limit.as_secs()
        )));
    }
    page
}

/// `progress` of a heavy page with the start of what the page said last: its count of what
/// arrived stands near the top.
#[cfg(target_os = "linux")]
fn with_page_text(progress: String, text: &str) -> String {
    let says: String = text.chars().take(300).collect();
    format!("{progress}; the page said {says:?}")
}

/// How far a heavy page that did not get everything came (issue #1656): what it says now (a load
/// that timed out leaves the session, so the page can still be read), and what became of its
/// requests.
#[cfg(target_os = "linux")]
fn how_far(hits: &[Hit], total: usize, run: &mut Run) -> String {
    let says = match run.client.page_text() {
        Ok(text) => format!("{:?}", text.lines().next().unwrap_or_default()),
        Err(error) => format!("nothing ({error})"),
    };
    format!("{}; the page says {says}", request_counts(hits, total))
}

/// Of the `total` requests of a heavy page: how many the server has answered, how many are open
/// (it got them and has not written its answer), and how many it never got, because they wait
/// for their turn in the content process or were lost on the way.
#[cfg(target_os = "linux")]
fn request_counts(hits: &[Hit], total: usize) -> String {
    let asked: Vec<&Hit> = hits
        .iter()
        .filter(|hit| matches!(hit.path.as_str(), "/data.json" | "/cross-site/pixel.png"))
        .filter(|hit| hit.query.split('&').any(|part| part.starts_with("n=")))
        .collect();
    let answered = asked.iter().filter(|hit| hit.answered).count();
    format!(
        "of {total} requests {answered} were answered, {} are open and {} never reached the \
         server",
        asked.len() - answered,
        total.saturating_sub(asked.len())
    )
}

/// What the server saw of the 400 fetches of `gallery.html`: which of them never reached it, and
/// which it got and did not answer. With what the page says, that tells on which side of the
/// server a missing fetch was lost (issue #1067).
#[cfg(target_os = "linux")]
fn gallery_requests(hits: &[Hit]) -> String {
    let fetches: Vec<(usize, bool)> = hits
        .iter()
        .filter(|hit| hit.path == "/data.json")
        .filter_map(|hit| {
            let number = hit
                .query
                .split('&')
                .find_map(|part| part.strip_prefix("n="))?;
            Some((number.parse().ok()?, hit.answered))
        })
        .collect();
    let never_asked: Vec<usize> = (0..400)
        .filter(|number| !fetches.iter().any(|(asked, _)| asked == number))
        .collect();
    let not_answered: Vec<usize> = fetches
        .iter()
        .filter(|(_, answered)| !answered)
        .map(|(number, _)| *number)
        .collect();
    format!(
        "the server got {} of the 400 fetches; never got: {never_asked:?}; got and did not \
         answer: {not_answered:?}",
        400 - never_asked.len()
    )
}

/// How long the content processes are given to end after the engine has been killed. Step 9 of
/// the probe looks after 1 second; a loaded runner is given more.
const KILL_PATIENCE: Duration = Duration::from_secs(5);

/// A killed engine must take its content processes with it: servoshell is killed (not asked to
/// exit), and none of the content processes it started may be running afterwards. On Linux that
/// is the parent-death signal, on Windows a job object that kills its processes when the engine's
/// handle to it closes (`components/constellation/process_lifetime.rs`).
fn check_killed_engine(server: &Server, page: &str, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "multi-process: killing the engine leaves no content process behind".to_owned(),
        problems: Vec::new(),
    };
    let mut run = match Run::start(options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    let found = collect_page(&mut run, &server.url(&format!("/{page}.html")))
        .and_then(|_| run.content_processes());
    let content = match found {
        Ok(content) if !content.is_empty() => content,
        Ok(_) => {
            run.finish();
            result.problems.push(
                "servoshell was started with --multiprocess, but it has no content process: the \
                 page ran in the servoshell process itself"
                    .to_owned(),
            );
            return result;
        },
        Err(error) => {
            run.finish();
            result
                .problems
                .push(format!("could not look for content processes: {error}"));
            return result;
        },
    };
    println!("        content processes before the kill: {content:?}");
    run.kill_engine();
    let started = Instant::now();
    loop {
        match running_content_processes(&content) {
            Ok(left) if left.is_empty() => {
                println!(
                    "        no content process left {:.1} s after servoshell was killed",
                    started.elapsed().as_secs_f32()
                );
                break;
            },
            Ok(left) if started.elapsed() >= KILL_PATIENCE => {
                result.problems.push(format!(
                    "content process(es) {left:?} were still running {} s after servoshell was killed",
                    KILL_PATIENCE.as_secs()
                ));
                end_content_processes(&left);
                break;
            },
            Ok(_) => sleep(Duration::from_millis(100)),
            Err(error) => {
                result.problems.push(format!(
                    "could not look for content processes left behind: {error}"
                ));
                end_content_processes(&content);
                break;
            },
        }
    }
    result
}

/// With `--sandbox` on Windows, the content processes must run under the pieces of the Windows
/// lockdown that are turned on (issue #270, docs/design/process-lockdown-windows.md). The engine
/// checks this itself when it starts a content process; here Windows is asked from outside, by a
/// program that is no part of the engine, for what it tells anybody about a process: its integrity
/// level, which must be that of the pieces and below servoshell's, which is what stops it from
/// opening servoshell; and its mitigation policies, of which every one that a piece turns on must
/// be on.
///
/// The job of a content process cannot be asked about from here: Windows gives a job's limits
/// to the process itself or to whoever holds the job's handle. The probe of `preck-process` is
/// where the job is read.
///
/// That every page of the test passed in such a process is the other half: handles reach it
/// through servoshell.
#[cfg(windows)]
fn check_windows_pieces(server: &Server, page: &str, options: &LoadOptions) -> CheckResult {
    use crate::shell::{
        WINDOWS_PIECES_TURNED_ON, integrity_level, loaded_libraries, policies_that_are_on,
        window_system_in, windows_level_under, windows_policies_under,
    };

    let mut result = CheckResult {
        name: "lockdown: Windows reports the level and the policies of the pieces for each \
               content process, below servoshell"
            .to_owned(),
        problems: Vec::new(),
    };
    let pieces = WINDOWS_PIECES_TURNED_ON;
    let expected_level = windows_level_under(pieces);
    let expected_policies = windows_policies_under(pieces);

    let mut run = match Run::start(options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    // Windows is asked while the engine runs: a process that has ended has no token.
    let read = collect_page(&mut run, &server.url(&format!("/{page}.html"))).and_then(|_| {
        let engine = run
            .engine_process()
            .ok_or_else(|| Error::new("servoshell is not running"))?;
        let engine_level = integrity_level(engine)?;
        let mut content = Vec::new();
        for pid in run.content_processes()? {
            content.push((pid, integrity_level(pid)?, policies_that_are_on(pid)?));
            result
                .problems
                .extend(window_system_in(pid, &loaded_libraries(pid)?));
        }
        Ok((engine_level, content))
    });
    run.finish();
    let (engine_level, content) = match read {
        Ok(read) => read,
        Err(error) => {
            result.problems.push(format!(
                "could not read the integrity levels and the policies: {error}"
            ));
            return result;
        },
    };
    println!("        pieces: {pieces}");
    println!(
        "        integrity levels: servoshell {engine_level:#x}, content processes [{}]",
        content
            .iter()
            .map(|&(_, level, _)| format!("{level:#x}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for (pid, _, policies) in &content {
        println!(
            "        policies that are on for content process {pid}: {}",
            if policies.is_empty() {
                "none of those that a piece turns on".to_owned()
            } else {
                policies.join("; ")
            }
        );
    }
    if content.is_empty() {
        result.problems.push(
            "servoshell was started with --sandbox, but it has no content process to look at"
                .to_owned(),
        );
    }
    for (pid, level, policies) in content {
        if level != expected_level {
            result.problems.push(format!(
                "content process {pid} runs at integrity level {level:#x}, not at \
                 {expected_level:#x}: it is not under the pieces \"{pieces}\""
            ));
        }
        if level >= engine_level {
            result.problems.push(format!(
                "content process {pid} (level {level:#x}) is not below servoshell (level \
                 {engine_level:#x}), so the level does not stop it from opening servoshell"
            ));
        }
        for policy in &expected_policies {
            if !policies.contains(policy) {
                result.problems.push(format!(
                    "Windows does not report the policy \"{policy}\" as on for content process \
                     {pid}, and a piece of \"{pieces}\" turns it on"
                ));
            }
        }
    }
    result
}

/// What a content process of servoshell may hold a handle of besides what is on the written
/// list of `preck-process` (`windows_handle_list.rs`), which is that of the probe's child: what
/// the engine itself holds when it has drawn a page.
#[cfg(windows)]
const MORE_OF_SERVOSHELLS_CONTENT_PROCESS: &[(&str, &str, u32)] = &[
    // The engine's own threads. A thread of another process is not covered.
    ("Thread", "of its own", 0x1f_ffff),
    ("Mutant", "", 0x1f_0001),
    // Memory with no name, which the engine shares to pass large data.
    ("Section", "", 0xf_0007),
    ("WaitCompletionPacket", "(cannot be copied)", 0xf_0001),
    // Besides the right of the list's entry, which a packet of the engine's has more than.
    ("WaitCompletionPacket", "", 0xf_0001),
    // What is left of a channel of the engine whose receiving end is gone.
    ("File", "(a pipe whose other end is closed)", 0x12_019f),
];

/// What such a process may hold that is an object of servoshell too, besides the directories
/// that the written list names.
#[cfg(windows)]
const MORE_SHARED_WITH_SERVOSHELL: &[(&str, &str)] = &[
    // The engine's channels: an end that sends is copied from one process to the other.
    ("File", r"\Device\NamedPipe\rust-ipc-*"),
    // Such a copy when the receiving end is closed: Windows gives no name for it then.
    ("File", "(a pipe whose other end is closed)"),
    ("Section", ""),
];

/// The handles of the content processes of servoshell at one moment.
#[cfg(windows)]
struct Look {
    /// Each process with the listings of its handles, compared with those of servoshell.
    content: Vec<(u32, Vec<Vec<Held>>)>,
    /// Each pair of processes with the handles of the second, compared with those of the first.
    between: Vec<(u32, u32, Vec<Held>)>,
}

#[cfg(windows)]
fn look_at_the_handles(engine: u32, pids: &[u32]) -> Result<Look> {
    let mut content = Vec::new();
    let mut between = Vec::new();
    // The other process's handles are listed before the content process's. A channel end that is
    // on its way there at that moment looks shared, so what looks wrongly shared is listed
    // again.
    let held_with = |pid, first, other: &str| {
        looked_at_again_if_wrongly_shared(other, MORE_SHARED_WITH_SERVOSHELL, || {
            handles_held(pid, first)
        })
    };
    for (number, &pid) in pids.iter().enumerate() {
        content.push((pid, held_with(pid, engine, "the first process")?));
        for &other in &pids[..number] {
            let name = format!("content process {other}");
            // Only what is shared counts here, and the last listing says that.
            if let Some(held) = held_with(pid, other, &name)?.pop() {
                between.push((other, pid, held));
            }
        }
    }
    Ok(Look { content, between })
}

/// With `--sandbox` on Windows, every handle that a content process of servoshell holds is on
/// the written list (issue #945): a handle that is already open gives a process what its token
/// would refuse it. They are looked at when a page is drawn, and again after a navigation to a
/// page with a frame of another site, when the content processes are also compared with each
/// other (issue #1566). The whole list of each is printed.
#[cfg(windows)]
fn check_windows_handles(server: &Server, page: &str, options: &LoadOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "lockdown: every handle of each content process is on the written list".to_owned(),
        problems: Vec::new(),
    };
    let mut run = match Run::start(options) {
        Ok(run) => run,
        Err(error) => {
            result
                .problems
                .push(format!("could not start the engine: {error}"));
            return result;
        },
    };
    let looks = collect_page(&mut run, &server.url(&format!("/{page}.html"))).and_then(|_| {
        let first = look_at_servoshells_handles(&run)?;
        let url = server.url("/cross-site-frame.html");
        let shown = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
            !page.text.contains("waiting")
        })?;
        if !shown.text.contains("the frame of another site loaded") {
            return Err(Error::new("the frame of another site did not load"));
        }
        Ok([first, look_at_servoshells_handles(&run)?])
    });
    run.finish();
    let looks = match looks {
        Ok(looks) => looks,
        Err(error) => {
            result
                .problems
                .push(format!("could not read the handles: {error}"));
            return result;
        },
    };
    // The frame of another site is in a process that the first look cannot have seen. There
    // are several processes already at the first look, so their number says nothing.
    let [first, second] = &looks;
    if second
        .content
        .iter()
        .all(|(pid, _)| first.content.iter().any(|(seen, _)| seen == pid))
    {
        result.problems.push(
            "with a frame of another site servoshell has no content process that it did not \
             have before"
                .to_owned(),
        );
    }
    if second.between.is_empty() {
        result
            .problems
            .push("with a frame of another site no two content processes were compared".to_owned());
    }
    for (number, look) in (1..).zip(looks) {
        judge_the_look(
            number,
            look,
            MORE_OF_SERVOSHELLS_CONTENT_PROCESS,
            &mut result,
        );
    }
    result
}

#[cfg(windows)]
fn look_at_servoshells_handles(run: &Run) -> Result<Look> {
    let engine = run
        .engine_process()
        .ok_or_else(|| Error::new("servoshell is not running"))?;
    look_at_the_handles(engine, &run.content_processes()?)
}

/// What one [`Look`] shows that is not as the written list has it, added to `result`. `more` is
/// what such a content process may hold besides the list.
#[cfg(windows)]
fn judge_the_look(number: u32, look: Look, more: &[(&str, &str, u32)], result: &mut CheckResult) {
    if look.content.is_empty() {
        result.problems.push(format!(
            "look {number}: there is no content process to look at"
        ));
    }
    for (pid, listings) in look.content {
        for (listing, held) in (1..).zip(&listings) {
            for handle in held {
                println!(
                    "        handle|look {number}.{listing}|{pid}|{}|{}|{:#x}|{}|{:?}|{:?}",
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
        }
        let under = format!("look {number}, content process {pid}");
        // The questions work: the process has its pipes, a directory of Windows that
        // the first process has open too, and a sending end of a channel to it.
        if !listings.last().is_some_and(|held| {
            held.iter().any(|held| held.kind == "File") &&
                held.iter().any(|held| {
                    !held.shared_with.is_empty() && held.pipe_end == Some(PipeEnd::Client)
                })
        }) {
            result.problems.push(format!(
                "{under}: the list of its handles shows no file, or no sending end of a \
                 channel to the first process"
            ));
        }
        result.problems.extend(not_on_the_list_of_each(
            &under,
            &listings,
            more,
            MORE_SHARED_WITH_SERVOSHELL,
        ));
    }
    for (first, pid, held) in look.between {
        let under = format!("look {number}, content process {pid}");
        let other = format!("content process {first}");
        // The comparison works: the two hold a directory of Windows that is one object.
        if !held.iter().any(|held| !held.shared_with.is_empty()) {
            result.problems.push(format!(
                "{under}: nothing is seen to be held by {other} too"
            ));
        }
        result.problems.extend(wrongly_shared(
            &under,
            &held,
            &other,
            MORE_SHARED_WITH_SERVOSHELL,
        ));
    }
}

/// How long the window has to show its page and the frame of another site in it.
#[cfg(windows)]
const WINDOW_PATIENCE: Duration = Duration::from_secs(120);

/// The same check with the browser's own window, `program` (`preck-shell --sandbox`), whose
/// content processes also hold the pipe for their crash trace (issue #2946). The window is
/// started on a page with a frame of another site, looked at once, and ended.
#[cfg(windows)]
pub fn check_window_handles(program: &Path) -> Result<CheckResult> {
    let mut result = CheckResult {
        name:
            "lockdown: every handle of each content process of preck-shell is on the written list"
                .to_owned(),
        problems: Vec::new(),
    };
    let folder = tempfile::tempdir().context("cannot make a folder for the check")?;
    let server = Server::start(folder.path())?;
    let mut window = Command::new(program)
        .arg("--sandbox")
        .arg("--profile")
        .arg(folder.path().join("profile"))
        .arg(server.url("/cross-site-frame.html"))
        .spawn()
        .context(format!("cannot start {}", program.display()))?;
    let engine = window.id();
    let started = Instant::now();
    let look = loop {
        if server
            .hits()
            .iter()
            .any(|hit| hit.path.starts_with("/cross-site-frame-child.html"))
        {
            // The frame's process has its page by now, or has it soon.
            sleep(Duration::from_secs(5));
            break content_processes_of(engine).and_then(|pids| look_at_the_handles(engine, &pids));
        }
        if started.elapsed() > WINDOW_PATIENCE {
            break Err(Error::new(
                "the window did not ask for the frame of another site",
            ));
        }
        sleep(Duration::from_millis(100));
    };
    let left = content_processes_of(engine).unwrap_or_default();
    let _ = window.kill();
    let _ = window.wait();
    end_content_processes(&left);
    let more = [
        MORE_OF_SERVOSHELLS_CONTENT_PROCESS,
        &[THE_PIPE_FOR_THE_CRASH_TRACE],
    ]
    .concat();
    match look {
        Ok(look) => {
            // The standard output, the standard error and the pipe for the trace: with fewer
            // the check would say nothing of that pipe.
            for (pid, listings) in &look.content {
                let unnamed = listings.last().map_or(0, |held| {
                    held.iter()
                        .filter(|held| {
                            held.kind == "File" &&
                                ["(cannot be asked)", "(no answer)"].contains(&&*held.name)
                        })
                        .count()
                });
                if unnamed != 3 {
                    result.problems.push(format!(
                        "content process {pid} holds {unnamed} files that cannot be named, and \
                         not its standard output, its standard error and the pipe for its trace"
                    ));
                }
            }
            judge_the_look(1, look, &more, &mut result);
        },
        Err(error) => result
            .problems
            .push(format!("could not read the handles: {error}")),
    }
    Ok(result)
}

/// A page of text is drawn the same, to the byte, without `--sandbox` and under the pieces
/// that are turned on, in which the content process can open no file and load no library
/// (issues #943 and #945). The page's rules must hold in both runs, so that two empty pictures
/// do not pass, and each content process of the second run must be at untrusted integrity, so
/// that two runs without the lockdown do not pass either.
#[cfg(windows)]
fn check_text_under_the_lockdown(
    server: &Server,
    name: &str,
    options: &SmokeOptions,
) -> CheckResult {
    use crate::shell::{UNTRUSTED_INTEGRITY, integrity_level, loaded_libraries, window_system_in};

    let mut result = CheckResult {
        name: format!("lockdown: {name}.html is drawn the same as without the lockdown"),
        problems: Vec::new(),
    };
    let expectation = match fs::read_to_string(options.pages_dir.join(format!("{name}.expect")))
        .map_err(Error::from)
        .and_then(|source| Expectation::parse(&source))
    {
        Ok(expectation) => expectation,
        Err(error) => {
            result.problems.push(format!("{name}.expect: {error}"));
            return result;
        },
    };
    let url = server.url(&format!("/{name}.html"));
    let load = |sandbox: bool| -> Result<_> {
        let mut load = options.load.clone();
        load.shell.sandbox = sandbox;
        let mut run = Run::start(&load)?;
        let read = collect_page_when(&mut run, &url, PAGE_PATIENCE, |page| {
            expectation
                .check(&page.text, &page.screenshot_png)
                .is_empty()
        })
        .and_then(|page| {
            let mut levels = Vec::new();
            let mut windows = Vec::new();
            for pid in run.content_processes()? {
                levels.push(integrity_level(pid)?);
                windows.extend(window_system_in(pid, &loaded_libraries(pid)?));
            }
            Ok((page, levels, windows))
        });
        run.finish();
        read
    };
    let (plain, locked) = match (load(false), load(true)) {
        (Ok((plain, ..)), Ok((locked, levels, windows))) => {
            result.problems.extend(windows);
            if levels.is_empty() || levels.iter().any(|&level| level != UNTRUSTED_INTEGRITY) {
                result.problems.push(format!(
                    "the content processes of the second run are not under the lockdown: \
                     integrity levels {levels:x?}"
                ));
            }
            (plain, locked)
        },
        (plain, locked) => {
            for (which, run) in [
                ("without the lockdown", plain),
                ("under the lockdown", locked),
            ] {
                if let Err(error) = run {
                    result
                        .problems
                        .push(format!("could not load the page {which}: {error}"));
                }
            }
            return result;
        },
    };
    if let Some(out_dir) = &options.out_dir {
        let _ = fs::write(
            out_dir.join(format!("{name}-lockdown.png")),
            &locked.screenshot_png,
        );
    }
    for problem in expectation.check(&locked.text, &locked.screenshot_png) {
        result
            .problems
            .push(format!("under the lockdown: {problem}"));
    }
    if locked.text != plain.text {
        result.problems.push(format!(
            "the text differs: {:?} under the lockdown, {:?} without it",
            shortened(&locked.text),
            shortened(&plain.text)
        ));
    }
    if locked.screenshot_png != plain.screenshot_png {
        result
            .problems
            .push("the picture differs from the one without the lockdown".to_owned());
    }
    result
}

/// `name=value` lines of the probe page's text.
fn parse_state(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect()
}

fn check_isolation(server: &Server, options: &SmokeOptions) -> CheckResult {
    let mut result = CheckResult {
        name: "isolation: a second run shares no cookies, storage or cache".to_owned(),
        problems: Vec::new(),
    };
    let probe = server.url("/isolation.html");
    let marks = ["cookie", "localStorage", "sessionStorage"];

    // Run 1: a fresh engine. Visit twice: the first visit finds nothing and leaves marks, the
    // second (the control) must find them.
    server.set_run(1);
    let (first, control) = match visit_twice(&probe, &options.load) {
        Ok(states) => states,
        Err(error) => {
            result.problems.push(format!("run 1 failed: {error}"));
            return result;
        },
    };
    for mark in marks {
        if value(&first, mark) != "none" {
            result.problems.push(format!(
                "run 1, first visit: {mark} was \"{}\", expected \"none\" (the profile was not clean)",
                value(&first, mark)
            ));
        }
        if value(&control, mark) != "seen" {
            result.problems.push(format!(
                "control: {mark} was \"{}\" on the second visit of run 1, expected \"seen\" (the probe cannot see its own marks, so the test proves nothing)",
                value(&control, mark)
            ));
        }
    }

    // Run 2: another new engine process, on the same server and the same address.
    server.set_run(2);
    let second = match load_page(&probe, &options.load) {
        Ok(page) => parse_state(&page.text),
        Err(error) => {
            result.problems.push(format!("run 2 failed: {error}"));
            return result;
        },
    };
    for mark in marks {
        if value(&second, mark) != "none" {
            result.problems.push(format!(
                "run 2 found {mark} = \"{}\" left by run 1, expected \"none\"",
                value(&second, mark)
            ));
        }
    }
    if value(&second, "cachedScript") != "loaded" {
        result
            .problems
            .push("run 2: the cached script did not load at all".to_owned());
    }

    let hits = server.hits();
    let script_hits = |run: usize| -> Vec<_> {
        hits.iter()
            .filter(|hit| hit.run == run && hit.path == "/cached.js")
            .collect()
    };
    if script_hits(1).is_empty() {
        result
            .problems
            .push("run 1 never asked for the cached script".to_owned());
    }
    let run_2 = script_hits(2);
    if run_2.is_empty() {
        result.problems.push(
            "run 2 did not ask for the cached script: it was served from a cache kept by run 1"
                .to_owned(),
        );
    } else if run_2.iter().any(|hit| hit.conditional) {
        result.problems.push(
            "run 2 asked to revalidate the cached script: it held a copy from run 1".to_owned(),
        );
    }
    result
}

/// The value of one line of the probe's state, or `(missing)`.
fn value<'a>(state: &'a BTreeMap<String, String>, name: &str) -> &'a str {
    state.get(name).map_or("(missing)", String::as_str)
}

fn visit_twice(
    probe: &str,
    options: &LoadOptions,
) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>)> {
    let mut run = Run::start(options)?;
    let states = (|| -> Result<_> {
        let first = parse_state(&collect_page(&mut run, probe)?.text);
        let second = parse_state(&collect_page(&mut run, probe)?.text);
        Ok((first, second))
    })();
    run.finish();
    states
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_how_long_its_own_check_took() {
        let start = Instant::now();
        let mut since = start;
        let first = lap(&mut since, start + Duration::from_millis(1500));
        let second = lap(&mut since, start + Duration::from_millis(1750));
        let mut result = CheckResult {
            name: "a.html".to_owned(),
            problems: Vec::new(),
        };
        assert_eq!(result_line(&result, first), "ok    a.html (1.5 s)");
        result.problems.push("broken".to_owned());
        assert_eq!(result_line(&result, second), "FAIL  a.html (0.2 s)");
    }

    #[test]
    fn a_failed_check_says_what_the_logs_say_of_trouble() {
        let trouble = || vec!["WARN lost".to_owned()];
        let mut result = CheckResult {
            name: "a".to_owned(),
            problems: Vec::new(),
        };
        add_trouble(&mut result, trouble());
        assert!(result.passed());
        result.problems.push("no such window".to_owned());
        add_trouble(&mut result, trouble());
        assert_eq!(
            result.problems,
            ["no such window", "servoshell log: WARN lost"]
        );
    }

    #[test]
    fn every_engine_logs_who_closes_a_window_unless_a_log_is_asked_for() {
        let options = SmokeOptions {
            load: LoadOptions::default(),
            pages_dir: PathBuf::new(),
            out_dir: None,
            only_pages: Vec::new(),
            skip_isolation: false,
        };
        let added = |set| with_page_log(&options, set).load.shell.environment;
        assert_eq!(added(false), [("RUST_LOG".to_owned(), PAGE_LOG.to_owned())]);
        assert!(added(true).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_fetch_of_the_gallery_is_named() {
        let hit = |path: &str, number: usize, answered| Hit {
            run: 0,
            path: path.to_owned(),
            query: format!("delay=1500&n={number}"),
            answered,
            conditional: false,
            part_from: None,
        };
        let mut hits: Vec<Hit> = (0..400)
            .filter(|number| *number != 17)
            .map(|number| hit("/data.json", number, number != 230))
            .collect();
        // Another address with a number does not count.
        hits.push(hit("/other.json", 17, true));
        assert_eq!(
            gallery_requests(&hits),
            "the server got 399 of the 400 fetches; never got: [17]; got and did not answer: [230]"
        );
    }

    #[test]
    fn parses_probe_state() {
        let state = parse_state("cookie=none\nlocalStorage=seen\n");
        assert_eq!(state["cookie"], "none");
        assert_eq!(state["localStorage"], "seen");
    }

    #[test]
    fn an_empty_pages_directory_is_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(list_pages(dir.path()).is_err());
    }

    #[test]
    fn pages_that_are_asked_for_by_name() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pages");
        let pages = list_pages(&dir).expect("the pages of the smoke test");
        let wanted = [
            "media-reclaim.html".to_owned(),
            "media-reclaim-waits".to_owned(),
        ];
        assert_eq!(
            named_pages(&pages, &wanted).expect("both pages"),
            ["media-reclaim", "media-reclaim-waits"]
        );
        assert!(named_pages(&pages, &["media-reclai".to_owned()]).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_report_of_a_heavy_page_has_the_start_of_what_it_said() {
        let text = format!("Gallery: 1400 of 1500 fetched{}", "x".repeat(1000));
        let says = super::with_page_text("counts".to_owned(), &text);
        assert!(says.starts_with("counts; the page said \"Gallery: 1400 of 1500 fetched"));
        assert!(says.len() < 350, "{}", says.len());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_gallery_with_a_failed_request_has_ended() {
        let ended = |text| super::galleries_ended(text, 1500);
        assert_eq!(ended("Gallery: waiting"), 0);
        assert_eq!(ended("Gallery: 1400 of 1500 fetched, 0 failed"), 0);
        assert_eq!(ended("Gallery: 1500 of 1500 fetched, 0 failed"), 1);
        assert_eq!(
            ended("Gallery: 1499 of 1500 fetched, 1 failed; first failure: 7, TypeError"),
            1
        );
        assert_eq!(
            ended(
                "frame 1: Gallery: 1500 of 1500 fetched, 0 failed\n\
                 frame 2: Gallery: 1498 of 1500 fetched, 2 failed; first failure: 3, failed"
            ),
            2
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_heavy_page_that_stops_says_what_became_of_its_requests() {
        let hit = |path: &str, query: &str, answered| Hit {
            run: 0,
            path: path.to_owned(),
            query: query.to_owned(),
            answered,
            conditional: false,
            part_from: None,
        };
        let hits = [
            hit("/data.json", "n=0", true),
            hit("/cross-site/pixel.png", "delay=500&n=1", true),
            hit("/cross-site/pixel.png", "delay=500&n=2", false),
            // Not among the page's requests: the page itself, and the same file without a number.
            hit("/gallery.html", "n=3", true),
            hit("/data.json", "delay=500", true),
        ];
        assert_eq!(
            request_counts(&hits, 5),
            "of 5 requests 2 were answered, 1 are open and 2 never reached the server"
        );
    }

    #[test]
    fn long_page_text_is_cut_for_the_report() {
        assert_eq!(
            shortened("  Waiting for\n data.json "),
            "Waiting for data.json"
        );
        let long = "ü".repeat(1100);
        let cut = shortened(&long);
        assert_eq!(cut.chars().count(), 1001);
        assert!(cut.ends_with('…'));
    }
}
