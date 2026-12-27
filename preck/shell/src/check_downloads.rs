// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of downloads in the window (`preck-shell --check-downloads`; rules DL1, DL5 to
//! DL8 and DL13 of `docs/design/ux/downloads.md`).
//!
//! The window starts a small server on the loopback address, loads a page from it, and then does
//! what a person does: types the address of a file, finds that the button appears and the file
//! arrives with the right bytes in the folder it was given, reaches the button with the keyboard
//! and opens the panel, closes it with Escape, opens the page with Ctrl+J, reaches "Clear the
//! list" with Tab, presses it, and leaves the page with Back. This file is the plan and what each
//! step must show; [`crate::check::Script`] runs it. Nothing here knows Iced or the engine, so the
//! tests of the plan run against a model, with no window.

use std::fmt::Display;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::thread;
use std::time::Duration;

use crate::check::Action;
use crate::check_end;
use crate::commands::{Key, Shortcut};
use crate::focus::Focus;

/// The title of the page that the server sends, which does not change from run to run.
pub const PAGE_TITLE: &str = "Downloads check";
/// The name of the file, and how long it is.
pub const FILE_NAME: &str = "check.bin";
pub const FILE_SIZE: usize = 300_000;
const PIECE: usize = 20_000;

/// The byte of the file at a place: the same for every request.
fn byte_at(place: usize) -> u8 {
    ((place * 17 + 3) % 253) as u8
}

/// The bytes the server sends.
pub fn file_bytes() -> Vec<u8> {
    (0..FILE_SIZE).map(byte_at).collect()
}

/// Where the server is, so that the plan can name the two addresses.
#[derive(Clone, Debug)]
pub struct Server {
    pub page: String,
    pub file: String,
}

/// Starts the server, on a port the system chooses on the loopback address. It lives as long as
/// the program does.
pub fn serve() -> std::io::Result<Server> {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    let port = listener.local_addr()?.port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || {
                let ended = check_end::answer_and_end(stream, answer);
                failed("the end", ended);
            });
        }
    });
    Ok(Server {
        page: format!("http://127.0.0.1:{port}/page"),
        file: format!("http://127.0.0.1:{port}/{FILE_NAME}"),
    })
}

/// Says what the server saw, in the tests only. The test harness shows it with a failure, so
/// that a reset connection names its side (issue #1355).
fn seen(what: impl Display) {
    if cfg!(test) {
        eprintln!("server: {what}");
    }
}

/// Says that a write of the server failed, and whether it did.
fn failed(what: &str, result: std::io::Result<()>) -> bool {
    result
        .inspect_err(|error| seen(format_args!("{what}: {error:?}")))
        .is_err()
}

fn answer(stream: &mut TcpStream) {
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader);
    let mut request_line = String::new();
    let first = reader.read_line(&mut request_line);
    if !matches!(first, Ok(1..)) {
        seen(format_args!("no request line: {first:?}"));
        return;
    }
    // The headers are read and left.
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line);
        if !matches!(read, Ok(1..)) {
            seen(format_args!(
                "the headers of {request_line:?} stopped: {read:?}"
            ));
            break;
        }
        if line.trim().is_empty() {
            break;
        }
    }
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    if path == "/page" {
        let body = format!("<!doctype html><title>{PAGE_TITLE}</title><p>A page.</p>");
        failed(
            "the page",
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        );
    } else if path == format!("/{FILE_NAME}") {
        failed(
            "the head of the file",
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {FILE_SIZE}\r\nConnection: close\r\n\r\n"
            ),
        );
        let bytes = file_bytes();
        for piece in bytes.chunks(PIECE) {
            let sent = stream.write_all(piece).and_then(|()| stream.flush());
            if failed("a piece of the file", sent) {
                return;
            }
            // Slowly enough that the progress is seen on its way.
            thread::sleep(Duration::from_millis(30));
        }
    } else {
        failed(
            "the 404",
            write!(
                stream,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        );
    }
    failed("the flush", stream.flush());
    seen(format_args!(
        "done with {request_line:?}, socket error {:?}",
        stream.take_error()
    ));
}

/// What the window says of one row of its list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RowFact {
    pub name: String,
    /// The words of the state: "Finished" and so on.
    pub finished: bool,
    pub received: u64,
}

/// What the window says of downloads.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Facts {
    /// The title of the page of the web that the tab is on, if it is on one.
    pub title: Option<String>,
    /// The downloads button is there, and its panel is open.
    pub button: bool,
    pub panel_open: bool,
    /// The panel has this many rows.
    pub panel_rows: usize,
    /// The tab shows the page of downloads, with this many rows.
    pub on_page: bool,
    pub page_rows: usize,
    pub rows: Vec<RowFact>,
    /// The words the page's tree gives the button.
    pub button_name: Option<String>,
    pub focus: Option<Focus>,
    /// The address field says the address of the page that the tab is on, and the person has
    /// not typed in it since (rule DL1).
    pub field_is_page: bool,
}

/// What a step must find.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Expect {
    /// The page of the server is shown, and there is no button yet (rule DL5).
    PageNoButton,
    /// The file was taken: the button is there, a row is named for the file, and the tab is still
    /// on its page, with the page's address in the field (rules DL1 and DL5).
    Taken,
    /// The file is finished, in the folder, with the bytes the server sent and no `.part` beside
    /// it (rules DL2 and DL4).
    Finished,
    /// The keyboard is on this control.
    OnAddress,
    /// The keyboard is on the star of the bookmarks, which stands between the field and the
    /// downloads button on a page of the web.
    OnStar,
    OnButton,
    /// The panel is open, with the keyboard on its first button and the row in it (rule DL6).
    PanelOpen,
    PanelClosed,
    /// The page of downloads is shown with the row, and the keyboard in its search field, its
    /// first stop (DL7).
    OnPage,
    /// The keyboard is on the stop of the page with this number.
    OnStop(usize),
    /// The list is empty, and the file is still where it was (rule DL13).
    Cleared,
    /// The page of the web is shown again and the page of downloads is gone.
    BackOnPage,
}

/// One step: what is done, and what the window must then show.
#[derive(Clone, Debug)]
pub struct Step {
    pub ask: Option<Action>,
    pub expect: Expect,
    /// What the report says when it worked.
    pub said: &'static str,
    /// A picture of the window to take when the step has worked, named with this word (the final
    /// picture's name with the word added: `shell.png` gives `shell-panel.png`).
    pub shot: Option<&'static str>,
}

fn key(ctrl: bool, alt: bool, key: Key) -> Option<Action> {
    Some(Action::Key(Shortcut {
        ctrl,
        alt,
        shift: false,
        key,
    }))
}

fn step(ask: Option<Action>, expect: Expect, said: &'static str) -> Step {
    Step {
        ask,
        expect,
        said,
        shot: None,
    }
}

/// The steps. `server` names the page and the file.
pub fn plan(server: &Server) -> Vec<Step> {
    let mut steps = vec![
        step(
            None,
            Expect::PageNoButton,
            "the page loaded, and there is no downloads button before a download",
        ),
        step(
            Some(Action::TypeAddress(server.file.clone())),
            Expect::Taken,
            "the address of a file was typed: the button appeared, the file has a row, and the tab stayed on its page",
        ),
        step(
            None,
            Expect::Finished,
            "the file arrived in the chosen folder with the bytes the server sent",
        ),
        step(
            key(true, false, Key::Char('l')),
            Expect::OnAddress,
            "Ctrl+L put the keyboard in the address field",
        ),
        step(
            key(false, false, Key::Tab),
            Expect::OnStar,
            "Tab went from the address field to the star of the bookmarks",
        ),
        step(
            key(false, false, Key::Tab),
            Expect::OnButton,
            "Tab went from the star to the downloads button",
        ),
        step(
            key(false, false, Key::Enter),
            Expect::PanelOpen,
            "Enter opened the panel, with the file in it and the keyboard on its first button",
        ),
        step(
            key(false, false, Key::Escape),
            Expect::PanelClosed,
            "Escape closed the panel and the keyboard went back to the button",
        ),
        step(
            key(true, false, Key::Char('j')),
            Expect::OnPage,
            "Ctrl+J opened the page of downloads in this tab, with the file in it",
        ),
        step(
            key(false, false, Key::Tab),
            Expect::OnStop(1),
            "Tab went from the search field to \"Clear the list\"",
        ),
        step(
            key(false, false, Key::Enter),
            Expect::Cleared,
            "Enter on \"Clear the list\" emptied the list, and the file stayed",
        ),
        step(
            key(false, true, Key::Left),
            Expect::BackOnPage,
            "Back left the page of downloads for the page the tab was on",
        ),
    ];
    // A picture while the panel is open and while the page is shown (the final one is of the end).
    for step in &mut steps {
        step.shot = match step.expect {
            Expect::PanelOpen => Some("panel"),
            Expect::OnPage => Some("page"),
            _ => None,
        };
    }
    steps
}

/// Whether the file is in the folder, whole, with the right bytes, and nothing of it is left
/// beside it.
fn file_is_right(folder: &Path) -> bool {
    std::fs::read(folder.join(FILE_NAME)).is_ok_and(|bytes| bytes == file_bytes()) &&
        !folder.join(format!("{FILE_NAME}.part")).exists()
}

/// Whether the window shows what `step` must show.
pub fn holds(step: &Step, facts: &Facts, folder: &Path) -> bool {
    let one_row = facts.rows.len() == 1 && facts.rows[0].name == FILE_NAME;
    let on_its_page = facts.title.as_deref() == Some(PAGE_TITLE);
    match step.expect {
        Expect::PageNoButton => on_its_page && !facts.button && facts.rows.is_empty(),
        Expect::Taken => {
            facts.button && one_row && on_its_page && !facts.on_page && facts.field_is_page
        },
        Expect::Finished => {
            one_row &&
                facts.rows[0].finished &&
                facts.rows[0].received == FILE_SIZE as u64 &&
                file_is_right(folder)
        },
        Expect::OnAddress => facts.focus == Some(Focus::Address),
        Expect::OnStar => facts.focus == Some(Focus::Star),
        Expect::OnButton => {
            facts.focus == Some(Focus::Downloads) &&
                !facts.panel_open &&
                facts.button_name.as_deref() == Some(crate::strings::downloads::BUTTON)
        },
        Expect::PanelOpen => {
            facts.panel_open && facts.panel_rows == 1 && facts.focus == Some(Focus::Download(0))
        },
        Expect::PanelClosed => {
            !facts.panel_open && facts.focus == Some(Focus::Downloads) && !facts.on_page
        },
        Expect::OnPage => {
            facts.on_page && facts.page_rows == 1 && facts.focus == Some(Focus::Stop(0))
        },
        Expect::OnStop(index) => facts.on_page && facts.focus == Some(Focus::Stop(index)),
        Expect::Cleared => {
            facts.on_page &&
                facts.page_rows == 0 &&
                facts.rows.is_empty() &&
                folder.join(FILE_NAME).is_file()
        },
        Expect::BackOnPage => !facts.on_page && on_its_page,
    }
}

/// What the window said, for the message of a step that never came true.
pub fn found(facts: &Facts) -> String {
    format!(
        "title {:?}, button {}, panel {} with {} rows, page {} with {} rows, list {:?}, keyboard {:?}, field is the page's address {}",
        facts.title,
        facts.button,
        facts.panel_open,
        facts.panel_rows,
        facts.on_page,
        facts.page_rows,
        facts
            .rows
            .iter()
            .map(|row| (row.name.as_str(), row.finished, row.received))
            .collect::<Vec<_>>(),
        facts.focus,
        facts.field_is_page,
    )
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    /// All that comes until the other side closes, or a report of the error and of how much had
    /// come before it (issue #1355).
    fn read_answer(mut from: impl Read, path: &str) -> Result<Vec<u8>, String> {
        let mut answer = Vec::new();
        match from.read_to_end(&mut answer) {
            Ok(_) => Ok(answer),
            Err(error) => Err(format!(
                "read of /{path}: {:?} after {} bytes: {error}",
                error.kind(),
                answer.len()
            )),
        }
    }

    fn server() -> Server {
        Server {
            page: "http://127.0.0.1:1/page".to_string(),
            file: "http://127.0.0.1:1/check.bin".to_string(),
        }
    }

    fn row(finished: bool, received: u64) -> RowFact {
        RowFact {
            name: FILE_NAME.to_string(),
            finished,
            received,
        }
    }

    #[test]
    fn the_plan_ends_where_it_began_and_every_step_says_what_it_found() {
        let steps = plan(&server());
        assert_eq!(
            steps.first().map(|step| step.expect),
            Some(Expect::PageNoButton)
        );
        assert_eq!(
            steps.last().map(|step| step.expect),
            Some(Expect::BackOnPage)
        );
        assert!(steps.iter().all(|step| !step.said.is_empty()));
    }

    #[test]
    fn a_taken_file_needs_the_button_the_row_and_the_page_it_was_on() {
        let steps = plan(&server());
        let taken = &steps[1];
        let folder = Path::new("/nonexistent");
        let mut facts = Facts {
            title: Some(PAGE_TITLE.to_string()),
            button: true,
            rows: vec![row(false, 10)],
            field_is_page: true,
            ..Facts::default()
        };
        assert!(holds(taken, &facts, folder));
        facts.button = false;
        assert!(!holds(taken, &facts, folder), "no button, no download");
        facts.button = true;
        facts.title = None;
        assert!(!holds(taken, &facts, folder), "the page must stay");
        facts.title = Some(PAGE_TITLE.to_string());
        facts.field_is_page = false;
        assert!(
            !holds(taken, &facts, folder),
            "the field must say the page's address, not the file's"
        );
    }

    #[test]
    fn a_file_is_finished_only_with_every_byte_in_the_folder() {
        let steps = plan(&server());
        let finished = &steps[2];
        let folder = tempfile::tempdir().expect("a folder");
        let facts = Facts {
            title: Some(PAGE_TITLE.to_string()),
            button: true,
            rows: vec![row(true, FILE_SIZE as u64)],
            ..Facts::default()
        };
        assert!(
            !holds(finished, &facts, folder.path()),
            "nothing is in the folder yet"
        );
        let mut bytes = file_bytes();
        std::fs::write(folder.path().join(FILE_NAME), &bytes).expect("written");
        assert!(holds(finished, &facts, folder.path()));
        bytes[100] ^= 1;
        std::fs::write(folder.path().join(FILE_NAME), &bytes).expect("written");
        assert!(
            !holds(finished, &facts, folder.path()),
            "one wrong byte is a wrong file"
        );
        std::fs::write(folder.path().join(FILE_NAME), file_bytes()).expect("written");
        std::fs::write(folder.path().join(format!("{FILE_NAME}.part")), b"x").expect("written");
        assert!(
            !holds(finished, &facts, folder.path()),
            "a part file left beside it"
        );
    }

    #[test]
    fn a_failed_read_reports_its_kind_and_the_bytes_that_came() {
        struct Reset;
        impl Read for Reset {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::ConnectionReset.into())
            }
        }
        let came = &b"HTTP"[..];
        let report = read_answer(came.chain(Reset), "page").expect_err("cut");
        assert!(
            report.starts_with("read of /page: ConnectionReset after 4 bytes"),
            "{report}"
        );
    }

    #[test]
    fn the_server_sends_the_page_and_the_file() {
        let server = serve().expect("a port on the loopback address");
        let get = |address: &str| -> Vec<u8> {
            let rest = address.trim_start_matches("http://");
            let (host, path) = rest.split_once('/').expect("a path");
            let mut stream = TcpStream::connect(host).expect("connected");
            write!(
                stream,
                "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
            )
            .expect("sent");
            read_answer(stream, path).unwrap_or_else(|report| {
                // Time for the server to say its part.
                thread::sleep(Duration::from_secs(2));
                panic!("{report}");
            })
        };
        let page = String::from_utf8(get(&server.page)).expect("text");
        assert!(page.contains(PAGE_TITLE));
        let file = get(&server.file);
        assert!(
            file.ends_with(&file_bytes()),
            "the file's bytes come last, in {} bytes",
            file.len()
        );
    }
}
