// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `preck-shell` command line.

// On Windows the program that people get is one for the desktop: Windows opens no console window
// beside it, which could hold the keyboard in the browser's place (issue #2256). A debug build
// stays a console program, so that a shell waits for a check and has its exit code.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};

use preck_shell::cli::{self, Command, Options};
use preck_shell::data_folder::{self, Held, Nothing, Opened};
use preck_shell::{
    address, card_list, card_start, content_process, drawing, first_run, licences, limit,
};

/// The folder of this run, or why there is none. Looking writes nothing.
fn folder_of(options: &Options) -> Result<PathBuf, Nothing> {
    if options.no_profile || (options.profile.is_none() && options.has_time_limit()) {
        return Err(Nothing::Asked);
    }
    options
        .profile
        .clone()
        .or_else(|| data_folder::default_folder(|name| std::env::var_os(name)))
        .ok_or(Nothing::NoPlace)
}

/// Whether the person turned the card off in Settings, or the file beside the program did.
fn card_turned_off(folder: &Path) -> bool {
    use preck_shell::settings::window;
    let fixed = window::fixed_file_beside_the_program();
    let loaded = window::load(Some(folder), fixed.as_deref(), &Default::default());
    !window::draws_on_card(&loaded.profile, &window::context())
}

/// Whether the person turned content processes off in Settings. Read at the start, from the
/// folder that this run is asked to use.
fn content_processes_turned_off(options: &Options) -> bool {
    use preck_shell::settings::window;
    let Ok(folder) = folder_of(options) else {
        return false;
    };
    let fixed = window::fixed_file_beside_the_program();
    let loaded = window::load(Some(&folder), fixed.as_deref(), &Default::default());
    !window::runs_pages_apart(&loaded.profile, &window::context())
}

/// What the first-run screen asks before the window, if anything (`first_run::due`).
fn first_run_due(options: &Options) -> Option<first_run::Due> {
    use preck_shell::settings::window;
    let folder = folder_of(options).ok();
    let fixed = window::fixed_file_beside_the_program();
    let engine_fixed = window::load(None, fixed.as_deref(), &Default::default())
        .profile
        .fixed
        .contains_key("search.engine");
    first_run::due(options, folder.as_deref(), engine_fixed)
}

/// Runs the screen as a program of its own, with the same command line, and waits for it. Until
/// it has ended with a mode, this program writes nothing, starts no engine and sends nothing
/// (rule FR2). With how it ended come the addresses that later starts brought while it was
/// open (rule FR12).
fn show_first_run() -> std::io::Result<(std::process::ExitStatus, Vec<String>)> {
    // A screen that is open already is another program's, and this start asks it to the front.
    preck_shell::first_run_window::allow_the_next_window_to_the_front();
    let mut screen = std::process::Command::new(std::env::current_exe()?)
        .args(std::env::args_os().skip(1))
        .arg(first_run::SCREEN_OPTION)
        .stdout(Stdio::piped())
        .spawn()?;
    let mut kept = Vec::new();
    if let Some(output) = screen.stdout.take() {
        for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            match first_run::kept_of_line(&line) {
                Some(addresses) => kept = addresses,
                // What else the screen prints is passed on.
                None => {
                    let _ = writeln!(std::io::stdout(), "{line}");
                },
            }
        }
    }
    Ok((screen.wait()?, kept))
}

/// Takes the folder that this run keeps things in (rules DF1 to DF9), and tells `options` which
/// it is, or why there is none. `None`: another window has the folder and took the address, and
/// this program has nothing left to do. That window is then also given `kept`, the addresses
/// that later starts brought to the first-run screen.
fn take_folder(options: &mut Options, kept: &[String]) -> Option<Option<Held>> {
    let opened = match folder_of(options) {
        Ok(folder) => {
            let own = options.stays_here();
            // A path is read from this program's working directory, so the first window is
            // given the whole address. What is no address is given as typed, to be refused.
            let typed = options.address.clone().unwrap_or_default();
            let whole = address::parse_address(&typed).map_or(typed, |url| url.to_string());
            data_folder::open(
                &folder,
                (!own).then_some(whole.as_str()),
                data_folder::HAND_OVER_WAIT,
            )
        },
        Err(why) => Opened::Nothing(why),
    };
    match opened {
        Opened::Use(held) => {
            // Traces of a crash go into this folder from here on (issue #2797).
            preck_shell::crash::keep_in(&held.folder);
            options.profile = Some(held.folder.clone());
            options.takes_second_starts = true;
            Some(Some(held))
        },
        Opened::HandedOver => {
            if let Ok(folder) = folder_of(options) {
                for address in kept {
                    data_folder::open(&folder, Some(address), data_folder::HAND_OVER_WAIT);
                }
            }
            None
        },
        Opened::Nothing(why) => {
            options.profile = None;
            if let Some(said) = why.said() {
                eprintln!("preck-shell: {said}");
            }
            options.keeps_nothing = Some(why);
            Some(None)
        },
    }
}

fn main() -> ExitCode {
    let code = std::panic::catch_unwind(run).unwrap_or_else(|panic| {
        // A panic of this thread that ends the program is a crash too (issue #2797).
        preck_shell::crash::ended_by_panic();
        std::panic::resume_unwind(panic)
    });
    preck_shell::error_output::flush();
    // A check fails when a thread panicked while it ran (`panics.rs`).
    preck_shell::panics::verdict(code)
}

fn run() -> ExitCode {
    // For every process of the browser: pages can run in this one and in those it starts.
    #[cfg(all(feature = "window", feature = "media-gstreamer", target_os = "linux"))]
    // SAFETY: this is the start of the process, before anything makes a thread.
    unsafe {
        servo::choose_playback_pipeline()
    };

    // Before anything else: a program that was started to run pages for another one opens no
    // window and no profile, and reads no other argument (`content_process.rs`).
    if let Some(code) = content_process::run_if_asked() {
        return code;
    }

    // The process that only tries the card for another one (`drawing.rs`).
    if let Some(code) = drawing::run_probe_if_asked() {
        return code;
    }

    // For the window's own process; a child has installed its own above (issue #2797).
    preck_shell::crash::install(preck_shell::crash::Process::Window);

    // A program for the desktop is given no console: what it writes goes to the one that it was
    // started from, if there is one. Output that was sent to a file or a pipe stays there. Not
    // for a content process, which is to have no console.
    #[cfg(target_os = "windows")]
    // SAFETY: the call takes a number; it fails where there is no console to join, or where the
    // program has one already, and nothing depends on it.
    let _ = unsafe {
        windows::Win32::System::Console::AttachConsole(
            windows::Win32::System::Console::ATTACH_PARENT_PROCESS,
        )
    };

    // Before any child is started. Pages run in this process unless asked otherwise, and a
    // library may then start one itself, such as the file window (issue #1269).
    preck_process::take_back_child_signal();

    let mut options = match cli::parse(std::env::args().skip(1)) {
        Ok(Command::Run(options)) => options,
        Ok(Command::Help) => {
            print!("{}", cli::USAGE);
            return ExitCode::SUCCESS;
        },
        Ok(Command::Version) => {
            println!("preck-shell {}", preck_shell::version::version());
            return ExitCode::SUCCESS;
        },
        Err(message) => {
            eprintln!("preck-shell: {message}\n\n{}", cli::USAGE);
            return ExitCode::from(2);
        },
    };

    // Before any other thread starts, so that no panic of a check is missed.
    if options.has_time_limit() || options.check_location || options.check_system_location {
        preck_shell::panics::watch();
    }

    // Before anything else is done, written or started (`first_run.rs`).
    let mut finished = None;
    let mut kept = Vec::new();
    if !options.first_run_screen &&
        let Some(due) = first_run_due(&options)
    {
        // Without the screen's terms nothing may start. A screen that only asks for the search
        // engine keeps nobody from the browser when it fails.
        match show_first_run() {
            Ok((status, addresses)) => match status.code().and_then(first_run::mode_of_exit) {
                Some(mode) => (finished, kept) = (Some(mode), addresses),
                None if status.code() == Some(first_run::SEARCH_ONLY_CODE.into()) => {
                    kept = addresses;
                },
                // The person quit: an address that was given is dropped (rule FN10). Or the
                // screen is another start's, which was asked to the front (rule FR12).
                None if status.success() => return ExitCode::SUCCESS,
                None => {
                    eprintln!("preck-shell: the first-run screen ended with {status}");
                    if due.legal {
                        return ExitCode::from(2);
                    }
                },
            },
            Err(error) => {
                eprintln!("preck-shell: the first-run screen could not be started: {error}");
                if due.legal {
                    return ExitCode::from(2);
                }
            },
        }
    }

    // What draws the window, which Iced reads from the environment.
    // SAFETY: the program has started no thread yet.
    unsafe { drawing::choose(options.software) };
    if options.stats {
        drawing::measure_pictures();
    }

    // The runs that open no window of the browser keep no folder of their own.
    let opens_window = !options.first_run_screen &&
        !options.check_location &&
        !options.check_system_location &&
        options.write_licences.is_none();

    // `--licences` opens the window on the page: a copy in a folder of its own, which is
    // removed when this function ends.
    let _page = if opens_window && options.licences {
        match licences::Shown::write() {
            Ok(shown) => {
                options.address = Some(shown.path().to_string_lossy().into_owned());
                Some(shown)
            },
            Err(error) => {
                eprintln!("preck-shell: the licences could not be written for the window: {error}");
                return ExitCode::from(2);
            },
        }
    } else {
        None
    };

    // What the engine draws the pages with: before the first display is initialised, which on
    // Linux is when that is settled.
    let fast = drawing::fast_card_preferred();
    let system = card_list::System::this();
    let turned_off = folder_of(&options)
        .ok()
        .filter(|_| !options.has_time_limit() && !options.first_run_screen)
        .as_deref()
        .is_some_and(card_turned_off);
    // On Windows pages run in content processes unless an option or Settings say otherwise
    // (issue #2584).
    options.multiprocess =
        options.runs_content_processes(cfg!(windows), || content_processes_turned_off(&options));
    let asks = options.card_asks(turned_off);
    let (marks, check_smooth) = (!options.has_time_limit(), options.check_smooth);
    // Where this run keeps things, and the lock on that folder, which is held until the window
    // and the engine are gone (`data_folder.rs`); then the mark and the way (`card_start.rs`).
    let take = || {
        if opens_window {
            take_folder(&mut options, &kept)
        } else {
            Some(None)
        }
    };
    // A kept count loads a driver only where the card could be taken (`card_start.rs`).
    let look = card_start::looks_at_driver(card_list::TRIED, system, asks, drawing::PROBE_FIRST);
    let driver = || {
        if !drawing::PROBE_FIRST {
            drawing::driver_beside_the_window()
        } else {
            match drawing::ask_driver(fast) {
                card_list::Asked::Driver(driver) => Some(driver),
                _ => None,
            }
        }
    };
    let start = card_start::start(take, marks, look, driver, |seen, there, before_asking| {
        let asks = card_list::Asks {
            ended_early: seen.ended_early,
            ended_often: seen.ended_often,
            ..asks
        };
        let mut answer = None;
        let way = drawing::pages_on_the_card(
            || {
                let needed = card_list::needs_asking(
                    card_list::TRIED,
                    system,
                    asks,
                    check_smooth,
                    drawing::PROBE_FIRST,
                );
                let asked = if needed {
                    before_asking();
                    // The driver that is asked is that of the adapter that the pages would take.
                    drawing::draw_pages_beside_the_window();
                    drawing::ask_driver(fast)
                } else {
                    there.map_or(card_list::Asked::Not, |there| {
                        card_list::Asked::Driver(there.clone())
                    })
                };
                let way = card_list::decide(card_list::TRIED, system, asks, &asked);
                eprintln!("preck-shell: {way}");
                card_list::keep(card_list::report_lines(&asked, &way));
                if let card_list::Asked::Driver(driver) = asked {
                    answer = Some(driver);
                }
                way
            },
            || {
                // SAFETY: the program has started no thread yet.
                unsafe { servo::SoftwareRenderingContext::ask_for_software_rendering() }
            },
        );
        (way, answer)
    });
    // `None`: the window that is open has the address now.
    let Some(start) = start else {
        eprintln!("preck-shell: the address was given to the window that is open");
        return ExitCode::SUCCESS;
    };
    // The card may be why the last run ended: this one says that the processor draws.
    options.say_of_card = card_start::say(card_list::TRIED, system, asks, &start);
    let card_start::Start {
        held: _held,
        way,
        mark,
        ..
    } = start;
    // Its thread starts after the last change of the environment above.
    #[cfg(windows)]
    if let Some(mark) = &mark {
        preck_shell::session_end::remove_at_the_end_of_the_session(mark.file().to_owned());
    }
    if way.card {
        preck_shell::engine::draw_pages_on_the_card(fast);
        if way.by_the_list {
            preck_shell::engine::follow_only_listed_adapters();
        }
        drawing::draw_pages_beside_the_window();
    }
    // Wherever the card draws, the picture stays on it; where that cannot be done, it is
    // copied as before (`shared_picture.rs`, Windows only).
    if way.card {
        preck_shell::engine::share_the_picture();
    }

    // A check of the window, and a run for a picture, ends by itself if it hangs, and says
    // where it was (`limit.rs`). The limit starts before anything that can wait.
    if options.has_time_limit() {
        limit::start(limit::CHECK_LIMIT, "reading what was asked for");
    }

    if options.first_run_screen {
        // Asked before the folder is put into the options. Nothing due: it was dealt with
        // since this program was started.
        let Some(due) = first_run_due(&options) else {
            return ExitCode::from(first_run::SEARCH_ONLY_CODE);
        };
        options.profile = folder_of(&options).ok();
        options.no_profile = options.profile.is_none();
        return match preck_shell::first_run_window::run(options, due) {
            Ok(code) => ExitCode::from(code),
            Err(error) => {
                eprintln!("preck-shell: the first-run screen could not be opened: {error}");
                ExitCode::from(2)
            },
        };
    }

    // Before the engine starts, whichever of the runs below starts it.
    if options.multiprocess {
        preck_shell::engine::run_pages_in_content_processes(None);
    }
    if options.locks_down_content_processes() {
        preck_shell::engine::lock_down_content_processes();
    }

    // `--check-location` starts the engine with no window and prints what each step showed.
    if options.check_location {
        return match preck_shell::check_location::run() {
            Ok(steps) => {
                for step in steps {
                    println!("ok: {step}");
                }
                println!("preck-shell: the page test of the location passed");
                ExitCode::SUCCESS
            },
            Err(error) => {
                eprintln!("preck-shell: the page test of the location failed: {error}");
                ExitCode::from(1)
            },
        };
    }

    // `--check-system-location` starts the engine with no window and prints what each step showed.
    if options.check_system_location {
        return match preck_shell::check_system_location::run() {
            Ok(steps) => {
                for step in steps {
                    println!("ok: {step}");
                }
                println!("preck-shell: the page test of the system's location service passed");
                ExitCode::SUCCESS
            },
            Err(error) => {
                eprintln!(
                    "preck-shell: the page test of the system's location service failed: {error}"
                );
                ExitCode::from(1)
            },
        };
    }

    // The page is part of the program: writing it needs no window and no engine.
    if let Some(file) = &options.write_licences {
        if file == "-" {
            return match licences::print_page() {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("preck-shell: cannot print the licences: {error}");
                    ExitCode::from(2)
                },
            };
        }
        return match licences::write_page(Path::new(file)) {
            Ok(()) => {
                eprintln!("preck-shell: wrote the licences to the file");
                ExitCode::SUCCESS
            },
            Err(error) => {
                eprintln!("preck-shell: cannot write the licences to the file: {error}");
                ExitCode::from(2)
            },
        };
    }

    // After the screen: the window opens on the welcome page (rule FH1), and an address that was
    // given opens in a second tab, in front (rule FH3). A check of the screen opens what it was
    // given and nothing else.
    options.mode = finished;
    if finished.is_some() && !options.check_first_run {
        options.welcome = true;
        options.then_open.extend(options.address.take());
    }
    // What later starts brought while the screen was open, each in a tab of its own (rule FR12).
    options.then_open.append(&mut kept);

    // Two frames are shown first, so that the loss is one of a window that was being drawn.
    let lose_card = options.lose_card;
    if lose_card {
        preck_shell::panics::card_is_lost_on_purpose();
        iced_wgpu::loss::lose_after(2);
    }
    let lose_pages_card = lose_card && options.card_for_pages;
    if lose_pages_card {
        preck_shell::engine::lose_pages_card();
    }

    limit::step("starting the window");
    if let Err(error) = preck_shell::app::run(options) {
        eprintln!("preck-shell: the window could not be opened: {error}");
        return ExitCode::from(2);
    }
    if let Some(mark) = mark {
        mark.take_away();
    }
    limit::step("ending the program");
    let code = preck_shell::app::exit_code() as u8;
    if lose_card && code == 0 && !iced_wgpu::loss::recovered() {
        eprintln!("preck-shell: no frame was shown after the graphics card was lost");
        return ExitCode::from(1);
    }
    if lose_pages_card && code == 0 && !preck_shell::engine::pages_card_replaced() {
        eprintln!("preck-shell: no page was drawn after its graphics device was lost");
        return ExitCode::from(1);
    }
    ExitCode::from(code)
}
