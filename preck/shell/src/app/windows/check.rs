// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of a second window, `preck-shell --check-windows` (rules WN1, WN2, WN7 and
//! WN9 of `docs/design/ux/windows.md`), in real windows: a page of the first sets a cookie and
//! is bookmarked, Ctrl+N opens a second window with one tab, whose page reads the cookie,
//! Ctrl+Shift+W closes it, the first goes on, and Ctrl+Shift+W there ends the program. With
//! `--screenshot FILE` it saves a picture of the second window (`…-second.png`) and of the menu
//! of the first (`…-menu.png`).

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use super::*;
use crate::commands::{Key, Shortcut};

/// What is waited for next.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// The first window is shown.
    First,
    /// Its page has set a cookie.
    Set,
    /// There is a second window.
    Second,
    /// Its page has read the cookie.
    Read,
    /// The page of the second window has been read, and this many more looks pass before its
    /// picture, for the same reason as before that of the menu (`Menu`).
    BeforeSecond(u8),
    /// The picture of the second window is taken.
    SecondPicture,
    /// The second window is gone.
    Closed,
    /// The first window loads a page after that.
    Still,
    /// The menu is open, and this many more looks pass before its picture: a picture is of
    /// what the window drew last, which is not yet the menu when the button is pressed.
    Menu(u8),
    /// The picture of the menu is taken.
    MenuPicture,
}

pub(super) struct Run {
    step: Step,
    /// The address of the server, ending with a slash.
    server: String,
    /// What the names of the pictures are made of, if they are asked for.
    pictures: Option<PathBuf>,
}

impl Run {
    pub(super) fn start(pictures: Option<PathBuf>) -> Run {
        // Every way of ending other than the last step is a failure.
        EXIT_CODE.store(1, Ordering::Relaxed);
        Run {
            step: Step::First,
            server: serve(),
            pictures,
        }
    }
}

/// A server on the loopback address: `set` sets a cookie, and the title of `read` says which
/// cookies its page has.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let address = listener.local_addr().expect("the port");
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let Ok(reading) = stream.try_clone() else {
                    return;
                };
                let mut lines = BufReader::new(reading).lines();
                let Some(Ok(request)) = lines.next() else {
                    return;
                };
                while lines
                    .next()
                    .is_some_and(|line| line.is_ok_and(|line| !line.is_empty()))
                {}
                let (status, cookie, body) = match request.split(' ').nth(1) {
                    Some("/set") => (
                        "200 OK",
                        "Set-Cookie: a=1; Path=/\r\n",
                        "<title>set</title>",
                    ),
                    Some("/read") => (
                        "200 OK",
                        "",
                        "<title>no script</title><script>document.title='read:'+document.cookie\
                         </script>",
                    ),
                    _ => ("404 Not Found", "", ""),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{cookie}Content-Type: text/html\r\n\
                     Cache-Control: no-store\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    format!("http://{address}/")
}

pub(super) fn key(key: char, shift: bool) -> Message {
    Message::Key(Shortcut {
        ctrl: true,
        alt: false,
        shift,
        key: Key::Char(key),
    })
}

pub(super) fn titled(app: &App, title: &str) -> bool {
    app.tabs.active().page.title.as_deref() == Some(title)
}

/// The name of the picture `what`: `shell.png` gives `shell-second.png`.
pub(super) fn beside(path: &Path, what: &str) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}-{what}.png"))
}

pub(super) fn picture_of(id: window::Id) -> Task<Routed> {
    window::screenshot(id).map(Routed::Picture)
}

pub(super) fn ok(line: &str) {
    println!("ok: {line}");
    // Said for the time limit, which names the step that hung.
    limit::step(line);
}

impl Windows {
    /// Types the address of the page `name` of the server in the window in this place and
    /// presses Go.
    fn check_opens(&mut self, at: usize, name: &str) -> Task<Routed> {
        let Some(server) = self.check.as_ref().map(|run| run.server.clone()) else {
            return Task::none();
        };
        let Some(id) = self.open.get(at).map(|(id, _)| *id) else {
            return Task::none();
        };
        let typed = self.one(id, Message::AddressEdited(format!("{server}{name}")));
        let go = self.one(id, Message::Command(Command::GoToAddress));
        Task::batch([typed, go])
    }

    pub(super) fn check_fails(&mut self, why: &str) -> Task<Routed> {
        eprintln!("preck-shell: the check failed: {why}");
        exit()
    }

    /// Ends the run: every step did what it should.
    fn check_passes(&mut self) -> Task<Routed> {
        println!("preck-shell: the check passed");
        EXIT_CODE.store(0, Ordering::Relaxed);
        self.check = None;
        match self.first() {
            Some((id, _)) => self.one(id, key('w', true)),
            None => Task::none(),
        }
    }

    fn wants_pictures(&self) -> bool {
        self.check
            .as_ref()
            .is_some_and(|run| run.pictures.is_some())
    }

    pub(super) fn check_picture(&mut self, picture: &Screenshot) -> Task<Routed> {
        let Some(run) = self.check.as_mut() else {
            return Task::none();
        };
        let what = match run.step {
            Step::SecondPicture => "second",
            Step::MenuPicture => "menu",
            _ => return Task::none(),
        };
        let Some(path) = run.pictures.as_deref() else {
            return Task::none();
        };
        match save_screenshot(&beside(path, what), picture) {
            Ok(line) => println!("ok: {line}"),
            Err(why) => return self.check_fails(&why),
        }
        if what == "menu" {
            return self.check_passes();
        }
        run.step = Step::Closed;
        match self.open.last().map(|(id, _)| *id) {
            Some(second) => self.one(second, key('w', true)),
            None => Task::none(),
        }
    }

    pub(super) fn check_step(&mut self) -> Task<Routed> {
        let Some(step) = self.check.as_ref().map(|run| run.step) else {
            return Task::none();
        };
        let (next, task) = match (step, &self.open[..]) {
            (Step::First, [(_, a)]) if a.problem.is_some() => {
                return self.check_fails("the engine did not start");
            },
            (Step::First, [(_, a)]) if a.shown => (Step::Set, self.check_opens(0, "set")),
            (Step::Set, [(id, a)]) if titled(a, "set") => {
                let id = *id;
                (Step::Second, self.one(id, key('n', false)))
            },
            (Step::Second, [(first, _), (_, b)]) if b.shown => {
                if b.tabs.len() != 1 ||
                    b.tabs.active().content != Content::Start(StartPage::NewTab) ||
                    b.focus != Focus::Address
                {
                    return self.check_fails(
                        "the second window is not one new tab with the address field",
                    );
                }
                ok("Ctrl+N opened a second window with one tab on the new tab page");
                let first = *first;
                let kept = self.one(first, Message::Command(Command::BookmarkPage));
                let [(_, a), (_, b)] = &self.open[..] else {
                    return self.check_fails("a window is gone");
                };
                let page = a.tabs.active().page.url.clone().unwrap_or_default();
                if b.bookmarks.kept_at(&page).is_none() {
                    return self.check_fails("the second window does not have the bookmark");
                }
                ok("a bookmark made in the first window is in the second");
                (Step::Read, Task::batch([kept, self.check_opens(1, "read")]))
            },
            (Step::Read, [_, (id, b)]) if titled(b, "read:a=1") => {
                ok("a cookie set in the first window is read in the second");
                let id = *id;
                if self.wants_pictures() {
                    (Step::BeforeSecond(5), Task::none())
                } else {
                    (Step::Closed, self.one(id, key('w', true)))
                }
            },
            (Step::BeforeSecond(0), [_, (id, _)]) => (Step::SecondPicture, picture_of(*id)),
            (Step::BeforeSecond(looks), _) => (Step::BeforeSecond(looks - 1), Task::none()),
            (Step::Closed, [_]) => {
                ok("Ctrl+Shift+W closed the second window, and the program goes on");
                (Step::Still, self.check_opens(0, "read"))
            },
            (Step::Still, [(id, a)]) if titled(a, "read:a=1") => {
                ok("the first window loads a page after that");
                let id = *id;
                if !self.wants_pictures() {
                    return self.check_passes();
                }
                (Step::Menu(5), self.one(id, Message::MenuButton))
            },
            (Step::Menu(0), [(id, a)]) => {
                if !a.menu_is_open() {
                    return self.check_fails("the menu did not stay open");
                }
                (Step::MenuPicture, picture_of(*id))
            },
            (Step::Menu(looks), _) => (Step::Menu(looks - 1), Task::none()),
            _ => return Task::none(),
        };
        if let Some(run) = self.check.as_mut() {
            run.step = next;
        }
        task
    }
}
