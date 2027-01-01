// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of stopping a load, in the window (`preck-shell --check-stop`; rules NG1 to NG3
//! of `docs/design/ux/broken-site.md`, and Escape of `docs/design/ux/commands.md`).
//!
//! The window starts on its new tab page and a small server on the loopback address, one of whose
//! addresses is accepted and never answered. The script does what a person does: types that
//! address in a new tab and presses Stop, loads a page to see that the tab still works, types the
//! address again over that page and stops it with the button, with Escape in the address field,
//! with Space on the button, and with Escape with the keyboard on the page. It stops a page that
//! is there and waits for a picture that never comes. A page that uses Escape itself keeps it.
//!
//! This file is the plan and what each step must show; [`crate::check::Script`] runs it. Nothing
//! here knows Iced or the engine.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use socket2::{Domain, Socket, Type};

use crate::check::Action;
use crate::check_end;
use crate::commands::{Command, Key, Shortcut};
use crate::focus::Focus;
use crate::strings::broken as words;

/// The title of the plain page.
pub const PLAIN_TITLE: &str = "a plain page";
/// The title of the page that waits for a picture that never comes.
pub const PICTURE_TITLE: &str = "waits for a picture";
/// The title of the page that uses Escape itself, before and after it was given one.
pub const KEEPER_TITLE: &str = "keeps Escape";
pub const KEEPER_GOT_IT: &str = "kept Escape";

/// The title of the page that is busy in a script when it is given Escape, once it is busy, and
/// once it has had the key.
pub const BUSY_TITLE: &str = "busy";
pub const BUSY_GOT_IT: &str = "saw Escape";
/// How long that page stays busy, in milliseconds: long enough for a new address to be typed.
const BUSY_MILLIS: u64 = 4000;

/// How many times the window is drawn before a page that keeps Escape is taken to be loading
/// still.
pub const QUIET_REDRAWS: u64 = 90;

/// The addresses of the server.
#[derive(Clone, Debug)]
pub struct Server {
    pub plain: String,
    pub never: String,
    pub picture: String,
    pub keeper: String,
    pub busy: String,
    /// Answered, after a moment, with no content: no page comes of it.
    pub empty: String,
    /// The first answer is not HTTP, so the engine shows a page for a failure; it is never
    /// answered after that.
    pub flaky: String,
    /// Nothing listens here, so the engine shows a page for a failure.
    pub refused: String,
}

/// Starts the server, on a port the system chooses on the loopback address. It lives as long as
/// the program does.
pub fn serve() -> std::io::Result<Server> {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    let base = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    // A port that is bound and never listens: a connection is refused, and nothing else that asks
    // for a free port is given it (issue #2295).
    let held = Socket::new(Domain::IPV4, Type::STREAM, None)?;
    held.bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into())?;
    let closed = held
        .local_addr()?
        .as_socket()
        .ok_or_else(|| std::io::Error::other("not an internet address"))?
        .port();
    thread::spawn(move || {
        // As long as the server, which is as long as the program.
        let _held = held;
        let flaky_asked = Arc::new(AtomicBool::new(false));
        for stream in listener.incoming().flatten() {
            let flaky_asked = flaky_asked.clone();
            thread::spawn(move || {
                check_end::answer_and_end(stream, |stream| answer(stream, &flaky_asked))
            });
        }
    });
    Ok(Server {
        plain: format!("{base}/plain"),
        never: format!("{base}/never"),
        picture: format!("{base}/picture"),
        keeper: format!("{base}/keeper"),
        busy: format!("{base}/busy"),
        empty: format!("{base}/empty"),
        flaky: format!("{base}/flaky"),
        refused: format!("http://127.0.0.1:{closed}/"),
    })
}

fn answer(stream: &mut TcpStream, flaky_asked: &AtomicBool) {
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    if path == "/empty" {
        thread::sleep(Duration::from_secs(1));
        let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        return;
    }
    if path == "/flaky" && !flaky_asked.swap(true, Ordering::SeqCst) {
        let _ = stream.write_all(b"this is not HTTP\r\n\r\n");
        return;
    }
    let body = match path {
        "/plain" => format!("<!doctype html><title>{PLAIN_TITLE}</title><p>A plain page."),
        "/busy" => format!(
            "<!doctype html><title>not busy yet</title><p>A page that gets busy.\
             <img src=\"/never-picture\" alt=\"\"><script>addEventListener('keydown', e => {{ \
             if (e.key === 'Escape') document.title = '{BUSY_GOT_IT}'; }}); \
             setTimeout(() => {{ document.title = '{BUSY_TITLE}'; \
             const end = Date.now() + {BUSY_MILLIS}; while (Date.now() < end) {{}} }}, 500)</script>"
        ),
        "/picture" => format!(
            "<!doctype html><title>{PICTURE_TITLE}</title><p>A page whose picture does not \
             come.<img src=\"/never-picture\" alt=\"\">"
        ),
        "/keeper" => format!(
            "<!doctype html><title>{KEEPER_TITLE}</title><p>A page that uses Escape.\
             <img src=\"/never-picture\" alt=\"\"><script>addEventListener('keydown', e => {{ \
             if (e.key === 'Escape') {{ e.preventDefault(); \
             document.title = '{KEEPER_GOT_IT}'; }} }})</script>"
        ),
        // Accepted and never answered: the connection is held until the other side closes it.
        _ => {
            let _ = reader.read_to_end(&mut Vec::new());
            return;
        },
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

/// What the window says of the load.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Facts {
    /// The name of the third button of the toolbar, as the window's tree gives it.
    pub button: String,
    /// What the panel over the page says, which a screen reader is told.
    pub status: Option<String>,
    /// The text of the address field.
    pub field: String,
    /// The title of the page of the web that the tab shows.
    pub title: Option<String>,
    /// The tab shows the new tab page.
    pub new_tab_page: bool,
    /// A page of the window's own for a failure stands in the place of the engine's page.
    pub failed: bool,
    pub focus: Focus,
    /// A load has been seen since the step was asked for, and "Page loaded" after it.
    pub was_loading: bool,
    pub said_loaded: bool,
}

impl Facts {
    /// Carries on what was seen since the step was asked for.
    pub(crate) fn note_since(&mut self, before: &Facts) {
        let loading = self.button == words::LOAD_STOP;
        self.was_loading = before.was_loading || loading;
        self.said_loaded = before.said_loaded ||
            (self.was_loading && self.status.as_deref() == Some(words::LOAD_DONE));
    }
}

/// What a step must find.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Expect {
    /// The new tab page, with no load.
    NewTab,
    /// The page with this title is shown and nothing loads; the field has its address.
    Shown(&'static str),
    /// The address that is never answered is loading: the button is "Stop", the status says so,
    /// and the field has this address.
    Waiting,
    /// The page with this title is there and still loads.
    Loading(&'static str),
    /// The load was stopped in a new tab: the new tab page, the field empty.
    StoppedInNewTab,
    /// The load was stopped, and the page with this title is shown with its address in the field.
    Stopped(&'static str),
    /// The keyboard is in the address field, while the page loads.
    OnAddress,
    /// The keyboard is on the button, which is "Stop".
    OnStop,
    /// As `Stopped`, and the keyboard is still on the button, which is "Reload" again.
    StoppedOnButton(&'static str),
    /// The keyboard is on the page.
    OnPage,
    /// The page for a failure of the address where nothing listens is shown and nothing loads;
    /// the field has its address.
    Failed,
    /// The load was stopped over that page, which is shown again.
    StoppedOnFailed,
    /// The same page for the address that fails once.
    FailedOnce,
    /// That address is asked for again from its page for a failure: the button is "Stop".
    TryingAgain,
    /// The second try was stopped, and the page for a failure is shown.
    StoppedOnFailedOnce,
    /// A load began and ended with no page: "Page loaded" was not said of it.
    NoPage,
    /// The address that is never answered still loads over the busy page, which has had its
    /// Escape, after [`QUIET_REDRAWS`] redraws.
    StillWaiting,
    /// The page had Escape, and after [`QUIET_REDRAWS`] redraws it is still loading.
    Kept,
}

/// One step: what is asked of the window, and what it must show then.
#[derive(Clone, Debug)]
pub struct Step {
    pub ask: Option<Action>,
    pub expect: Expect,
    /// What the report says when it worked.
    pub said: &'static str,
    /// A picture of the window to take when the step has worked, named with this word.
    pub shot: Option<&'static str>,
}

fn step(ask: Action, expect: Expect, said: &'static str) -> Step {
    Step {
        ask: Some(ask),
        expect,
        said,
        shot: None,
    }
}

fn key(shift: bool, key: Key) -> Action {
    Action::Key(Shortcut {
        ctrl: false,
        alt: false,
        shift,
        key,
    })
}

fn ctrl_l() -> Action {
    Action::Key(Shortcut {
        ctrl: true,
        alt: false,
        shift: false,
        key: Key::Char('l'),
    })
}

pub fn plan(server: &Server) -> Vec<Step> {
    let never = || Action::TypeAddress(server.never.clone());
    let pointer = || Action::PressButton(Command::Reload);
    let typed = |address: &String| Action::TypeAddress(address.clone());
    let waiting = |said| step(never(), Expect::Waiting, said);
    let mut steps = vec![
        Step {
            ask: None,
            expect: Expect::NewTab,
            said: "the new tab page is shown",
            shot: None,
        },
        waiting("an address that is never answered loads in a new tab: the button is Stop"),
        step(
            pointer(),
            Expect::StoppedInNewTab,
            "Stop by pointer in a new tab: the new tab page is back",
        ),
        step(
            typed(&server.plain),
            Expect::Shown(PLAIN_TITLE),
            "the tab that was stopped loads a page",
        ),
        Step {
            shot: Some("loading"),
            ..waiting("over the page, the address loads: the button is Stop")
        },
        Step {
            shot: Some("stopped"),
            ..step(
                pointer(),
                Expect::Stopped(PLAIN_TITLE),
                "Stop by pointer: the page stays and its address is back",
            )
        },
        step(
            typed(&server.empty),
            Expect::NoPage,
            "an answer with no content ends the load, and no page is said to have loaded",
        ),
        waiting("it loads again"),
        step(
            ctrl_l(),
            Expect::OnAddress,
            "Ctrl+L puts the keyboard in the address field",
        ),
        step(
            key(false, Key::Escape),
            Expect::Stopped(PLAIN_TITLE),
            "Escape in the address field stops the load",
        ),
        waiting("it loads again"),
        step(
            ctrl_l(),
            Expect::OnAddress,
            "Ctrl+L goes back to the address field",
        ),
        step(
            key(true, Key::Tab),
            Expect::Waiting,
            "Shift+Tab from the address field, to the site button",
        ),
        step(
            key(true, Key::Tab),
            Expect::OnStop,
            "Shift+Tab to the Stop button",
        ),
        step(
            key(false, Key::Space),
            Expect::StoppedOnButton(PLAIN_TITLE),
            "Space stops the load, and the keyboard stays on the button",
        ),
        waiting("it loads again"),
        step(
            ctrl_l(),
            Expect::OnAddress,
            "Ctrl+L goes back to the address field",
        ),
        step(
            key(false, Key::F6),
            Expect::OnPage,
            "F6 puts the keyboard on the page",
        ),
        step(
            Action::PageEscape,
            Expect::Stopped(PLAIN_TITLE),
            "Escape on a page that leaves it alone stops the load",
        ),
        // The keyboard stays on the page through these: a typed address puts it there.
        step(
            typed(&server.busy),
            Expect::Loading(BUSY_TITLE),
            "a page waits for its picture and gets busy",
        ),
        step(
            Action::PageEscape,
            Expect::Loading(BUSY_TITLE),
            "the busy page is given Escape and does not answer yet",
        ),
        waiting("another address is typed before it answers"),
        Step {
            ask: None,
            expect: Expect::StillWaiting,
            said: "the late answer does not stop the new load",
            shot: None,
        },
        step(
            typed(&server.keeper),
            Expect::Loading(KEEPER_TITLE),
            "a page that uses Escape waits for its picture",
        ),
        // The keyboard is on the page since the address was typed.
        step(
            Action::PageEscape,
            Expect::Kept,
            "the page has its Escape, and goes on loading",
        ),
        step(
            pointer(),
            Expect::Stopped(KEEPER_GOT_IT),
            "Stop ends its load",
        ),
        step(
            typed(&server.plain),
            Expect::Shown(PLAIN_TITLE),
            "a plain page is loaded",
        ),
        step(
            typed(&server.picture),
            Expect::Loading(PICTURE_TITLE),
            "a page waits for its picture",
        ),
    ];
    // A page that is left while it loads, and shown again, still loads (issue #1245).
    steps.extend([
        step(
            Action::Back,
            Expect::Shown(PLAIN_TITLE),
            "Back while the page loads: the page before is there, and nothing loads",
        ),
        step(
            Action::Forward,
            Expect::Loading(PICTURE_TITLE),
            "Forward: the page still waits for its picture, and the button is Stop",
        ),
    ]);
    steps.push(step(
        pointer(),
        Expect::Stopped(PICTURE_TITLE),
        "Stop ends the load of a page that is there",
    ));
    steps.extend([
        step(
            typed(&server.refused),
            Expect::Failed,
            "an address where nothing listens gives the page for a failure",
        ),
        waiting("over the page for a failure, the address loads"),
        step(
            pointer(),
            Expect::StoppedOnFailed,
            "Stop brings the page for a failure back",
        ),
        step(
            typed(&server.flaky),
            Expect::FailedOnce,
            "an address that fails once gives the page for a failure",
        ),
        step(
            pointer(),
            Expect::TryingAgain,
            "Reload over it: the button is Stop",
        ),
        step(
            pointer(),
            Expect::StoppedOnFailedOnce,
            "Stop ends the second try, and the page for a failure stays",
        ),
    ]);
    steps
}

/// Whether the window shows what the step expects. `waited` is how many times it has been drawn
/// since the step was asked for.
pub fn holds(step: &Step, server: &Server, facts: &Facts, waited: u64) -> bool {
    let loading = facts.button == words::LOAD_STOP;
    let stopped = !loading && facts.status.as_deref() == Some(words::LOAD_STOPPED);
    let titled = |title: &str| facts.title.as_deref() == Some(title);
    // The address of the page with this title, as the field is to show it.
    let address = |title: &str| match title {
        PICTURE_TITLE => &server.picture,
        KEEPER_TITLE | KEEPER_GOT_IT => &server.keeper,
        BUSY_TITLE | BUSY_GOT_IT => &server.busy,
        _ => &server.plain,
    };
    let on = |title: &str| titled(title) && facts.field == *address(title);
    match step.expect {
        Expect::NewTab => facts.new_tab_page && !loading,
        Expect::Shown(title) => on(title) && !loading,
        Expect::Waiting => {
            loading &&
                facts.field == server.never &&
                facts
                    .status
                    .as_deref()
                    .is_some_and(|said| said.starts_with("Loading 127.0.0.1"))
        },
        Expect::Loading(title) => loading && on(title),
        Expect::StoppedInNewTab => stopped && facts.new_tab_page && facts.field.is_empty(),
        Expect::Stopped(title) => stopped && on(title),
        Expect::OnAddress => loading && facts.focus == Focus::Address,
        Expect::OnStop => loading && facts.focus == Focus::Button(Command::Reload),
        Expect::StoppedOnButton(title) => {
            stopped && on(title) && facts.focus == Focus::Button(Command::Reload)
        },
        Expect::OnPage => loading && facts.focus == Focus::Page,
        Expect::Failed => !loading && facts.failed && facts.field == server.refused,
        Expect::StoppedOnFailed => stopped && facts.failed && facts.field == server.refused,
        Expect::FailedOnce => !loading && facts.failed && facts.field == server.flaky,
        Expect::TryingAgain => {
            loading &&
                facts.field == server.flaky &&
                facts
                    .status
                    .as_deref()
                    .is_some_and(|said| said.starts_with("Loading 127.0.0.1"))
        },
        Expect::StoppedOnFailedOnce => stopped && facts.failed && facts.field == server.flaky,
        Expect::NoPage => facts.was_loading && !loading && !facts.said_loaded,
        Expect::StillWaiting => {
            loading && facts.field == server.never && titled(BUSY_GOT_IT) && waited >= QUIET_REDRAWS
        },
        Expect::Kept => loading && titled(KEEPER_GOT_IT) && waited >= QUIET_REDRAWS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        Server {
            plain: "plain".to_owned(),
            never: "never".to_owned(),
            picture: "picture".to_owned(),
            keeper: "keeper".to_owned(),
            busy: "busy".to_owned(),
            empty: "empty".to_owned(),
            flaky: "flaky".to_owned(),
            refused: "refused".to_owned(),
        }
    }

    fn found(expect: Expect, facts: &Facts, waited: u64) -> bool {
        let step = Step {
            ask: None,
            expect,
            said: "",
            shot: None,
        };
        holds(&step, &server(), facts, waited)
    }

    #[test]
    fn a_stop_counts_only_with_its_words_its_button_and_its_address() {
        let stopped = Facts {
            button: "Reload".to_owned(),
            status: Some(words::LOAD_STOPPED.to_owned()),
            field: "plain".to_owned(),
            title: Some(PLAIN_TITLE.to_owned()),
            new_tab_page: false,
            failed: false,
            focus: Focus::Page,
            ..Facts::default()
        };
        assert!(found(Expect::Stopped(PLAIN_TITLE), &stopped, 0));
        for wrong in [
            Facts {
                button: words::LOAD_STOP.to_owned(),
                ..stopped.clone()
            },
            Facts {
                status: Some(words::LOAD_DONE.to_owned()),
                ..stopped.clone()
            },
            Facts {
                field: "never".to_owned(),
                ..stopped
            },
        ] {
            assert!(!found(Expect::Stopped(PLAIN_TITLE), &wrong, 0), "{wrong:?}");
        }
    }

    #[test]
    fn a_page_that_keeps_escape_is_waited_on() {
        let facts = Facts {
            button: words::LOAD_STOP.to_owned(),
            title: Some(KEEPER_GOT_IT.to_owned()),
            ..Facts::default()
        };
        assert!(!found(Expect::Kept, &facts, QUIET_REDRAWS - 1));
        assert!(found(Expect::Kept, &facts, QUIET_REDRAWS));
    }
}
