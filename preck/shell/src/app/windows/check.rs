// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of a second window, `preck-shell --check-windows` (rules WN1, WN2, WN7 and
//! WN9 of `docs/design/ux/windows.md`), in real windows: a page of the first sets a cookie and
//! is bookmarked, Ctrl+N opens a second window with one tab, whose page reads the cookie,
//! Ctrl+Shift+W closes it, the first goes on, and its page is told when its window loses the
//! focus and gets it back, and not when the menu of a tab opens and closes. Then rule WN5: a
//! new tab's field is typed into, the tab's menu moves it to a new window and back, its page
//! still holds what was typed, and the server counts one request. Ctrl+Shift+W ends the
//! program. With `--screenshot FILE` it saves a picture of the second window (`…-second.png`),
//! of the menu of the tab (`…-tab-menu.png`), of the window the tab moved to (`…-moved.png`)
//! and of the menu of the first (`…-menu.png`).

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;

use super::*;
use crate::commands::{Key, Shortcut};
use crate::group_row::Entry;
use crate::tab_menu::Stop;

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
    /// The page of the first window is given the keyboard, and is asked.
    Focused,
    /// The first window is told that it lost the focus, and its page is asked.
    Unfocused,
    /// It is told that it has the focus again, and its page is asked.
    Refocused,
    /// The page notes every `focus` and `blur` from now on.
    Noting,
    /// The menu of its tab was opened and closed, and the page is asked what it noted.
    Noted,
    /// A new tab of the first window loads a page with a field.
    Field,
    /// Something is typed into the field.
    Typed,
    /// The menu of that tab is open, and this many more looks pass before its picture.
    TabMenu(u8),
    /// The picture of that menu is taken.
    TabMenuPicture,
    /// The tab is in a window of its own.
    Out,
    /// Its page has said what its field holds.
    ReadOut,
    /// The picture of its window is taken, after this many more looks.
    BeforeMoved(u8),
    MovedPicture,
    /// The tab is back in the first window.
    Back,
    /// Its page has said what its field holds.
    ReadBack,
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
    /// How often the server was asked for the page with the field.
    fields: Arc<AtomicUsize>,
    /// How often the page was asked again whether it has the focus.
    asked_again: u32,
}

impl Run {
    pub(super) fn start(pictures: Option<PathBuf>) -> Run {
        // Every way of ending other than the last step is a failure.
        EXIT_CODE.store(1, Ordering::Relaxed);
        let fields = Arc::<AtomicUsize>::default();
        Run {
            step: Step::First,
            server: serve(fields.clone()),
            pictures,
            fields,
            asked_again: 0,
        }
    }
}

/// A server on the loopback address: `set` sets a cookie, and the title of `read` says which
/// cookies its page has; `field` has a field, and `fields` counts the requests for it.
fn serve(fields: Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let address = listener.local_addr().expect("the port");
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let fields = fields.clone();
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
                    Some("/field") => {
                        fields.fetch_add(1, Ordering::SeqCst);
                        ("200 OK", "", "<title>field</title><input>")
                    },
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

/// Types into the field of `/field` and leaves a mark that a page loaded again would not have.
const TYPE: &str = "window.kept = 'same'; document.querySelector('input').value = 'typed'; 'set'";
/// Whether the page has the focus, as text.
const HAS_FOCUS: &str = "String(document.hasFocus())";
/// Makes the page note every `focus` and `blur` of its window.
const NOTE: &str = "window.heard = []; \
    for (const kind of ['focus', 'blur']) addEventListener(kind, () => heard.push(kind)); \
    'noting'";
/// What the page noted.
const NOTED: &str = "'noted:' + heard.join()";
/// What the field and the mark hold.
const HELD: &str = "document.querySelector('input').value + ':' + window.kept";

/// The shown page of `app` is asked to run `script`.
fn ask(app: &App, script: &str) {
    if let Some(engine) = &app.engine {
        engine.read(script);
    }
}

/// Whether the page has answered `answer`.
fn answered(app: &App, answer: &str) -> bool {
    app.engine
        .as_ref()
        .is_some_and(|engine| engine.take_read().iter().any(|read| read == answer))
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
        note!("preck-shell: the check failed: {why}");
        exit()
    }

    /// Presses the right button on the tab in this place of the window in that one.
    fn check_opens_tab_menu(&mut self, at: usize, place: usize) -> Task<Routed> {
        let Some((id, app)) = self.open.get(at) else {
            return Task::none();
        };
        let id = *id;
        let strip = app.strip_now();
        let Some(tab) = strip
            .items
            .iter()
            .find(|item| matches!(item.entry, Entry::Tab { index, .. } if index == place))
        else {
            return self.check_fails("the tab is not on the row");
        };
        let x = tab.x + tab.width / 2.0 - app.tab_scroll;
        let moved = self.one(id, Message::TabsMoved(Point::new(x, 10.0)));
        let pressed = self.one(id, Message::TabsContext);
        Task::batch([moved, pressed])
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
            Step::TabMenuPicture => "tab-menu",
            Step::MovedPicture => "moved",
            _ => return Task::none(),
        };
        let Some(path) = run.pictures.as_deref() else {
            return Task::none();
        };
        match save_screenshot(&beside(path, what), picture) {
            Ok(line) => println!("ok: {line}"),
            Err(why) => return self.check_fails(&why),
        }
        match what {
            "menu" => self.check_passes(),
            "tab-menu" => self.check_moves_out(),
            "moved" => self.check_moves_back(),
            _ => {
                run.step = Step::Closed;
                match self.open.last().map(|(id, _)| *id) {
                    Some(second) => self.one(second, key('w', true)),
                    None => Task::none(),
                }
            },
        }
    }

    /// Chooses "Move to a new window" in the open menu of the first window.
    fn check_moves_out(&mut self) -> Task<Routed> {
        if let Some(run) = self.check.as_mut() {
            run.step = Step::Out;
        }
        match self.first() {
            Some((id, _)) => self.one(id, Message::TabMenuPressed(Stop::MoveToNew)),
            None => Task::none(),
        }
    }

    /// Chooses "Move to window: ..." in the menu of the only tab of the second window.
    fn check_moves_back(&mut self) -> Task<Routed> {
        let [(_, a), (second, _)] = &self.open[..] else {
            return self.check_fails("there are not two windows");
        };
        let (number, second) = (a.number, *second);
        if let Some(run) = self.check.as_mut() {
            run.step = Step::Back;
        }
        let menu = self.check_opens_tab_menu(1, 0);
        let pressed = self.one(second, Message::TabMenuPressed(Stop::MoveTo(number)));
        Task::batch([menu, pressed])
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
                // The system may not have given the focus back to this window (a server with no
                // window manager), and the address field may have the keyboard: both are said,
                // as by a click on the page.
                let window = self.one(id, Message::WindowFocused);
                let keyboard = self.one(id, Message::AddressFocused(false));
                let page = Task::batch([window, keyboard]);
                if let [(_, a)] = &self.open[..] {
                    ask(a, HAS_FOCUS);
                }
                (Step::Focused, page)
            },
            (Step::Focused, [(id, a)]) if answered(a, "true") => {
                ok("the page in front has the focus");
                let id = *id;
                let lost = self.one(id, Message::WindowUnfocused);
                if let [(_, a)] = &self.open[..] {
                    ask(a, HAS_FOCUS);
                }
                (Step::Unfocused, lost)
            },
            (Step::Unfocused, [(id, a)]) if answered(a, "false") => {
                ok("the page has no focus when its window has none");
                let id = *id;
                let back = self.one(id, Message::WindowFocused);
                if let [(_, a)] = &self.open[..] {
                    ask(a, HAS_FOCUS);
                }
                (Step::Refocused, back)
            },
            (Step::Refocused, [(id, a)]) if answered(a, "true") => {
                ok("the page is told when its window loses the focus and gets it back");
                let id = *id;
                ask(a, NOTE);
                (Step::Noting, Task::none())
            },
            (Step::Noting, [(id, a)]) if answered(a, "noting") => {
                let id = *id;
                let menu = self.check_opens_tab_menu(0, 0);
                if !matches!(&self.open[..], [(_, a)] if a.tab_menu_data().is_some()) {
                    return self.check_fails("the menu of the tab did not open");
                }
                let closed = self.one(id, Message::CloseTabMenu);
                if let [(_, a)] = &self.open[..] {
                    ask(a, NOTED);
                }
                (Step::Noted, Task::batch([menu, closed]))
            },
            (Step::Noted, [(id, a)]) => {
                let noted = a.engine.as_ref().and_then(|engine| {
                    let read = engine.take_read();
                    read.into_iter().find(|read| read.starts_with("noted:"))
                });
                let Some(noted) = noted else {
                    return Task::none();
                };
                if noted != "noted:" {
                    return self.check_fails(&format!(
                        "the menu of a tab told the page of the focus ({noted})"
                    ));
                }
                ok("the page keeps the focus while the menu of a tab is open");
                let id = *id;
                let opened = self.one(id, Message::Command(Command::NewTab));
                (
                    Step::Field,
                    Task::batch([opened, self.check_opens(0, "field")]),
                )
            },
            // The engine tells the page on another thread: it is asked until it answers as
            // expected, or the time of the check is over.
            (Step::Focused | Step::Unfocused | Step::Refocused, [(_, a)]) => {
                ask(a, HAS_FOCUS);
                let (focused, keyboard) = (a.focused, a.page_has_keyboard());
                if let Some(run) = self.check.as_mut() {
                    run.asked_again += 1;
                    // Once, for whoever reads of a run that hung here.
                    if run.asked_again == 100 {
                        note!(
                            "preck-shell: the page still answers otherwise: window focused \
                             {focused}, page has the keyboard {keyboard}"
                        );
                    }
                }
                return Task::none();
            },
            (Step::Field, [(_, a)]) if a.tabs.len() == 2 && titled(a, "field") => {
                ask(a, TYPE);
                (Step::Typed, Task::none())
            },
            (Step::Typed, [(_, a)]) if answered(a, "set") => {
                let menu = self.check_opens_tab_menu(0, 1);
                if self.wants_pictures() {
                    (Step::TabMenu(5), menu)
                } else {
                    let moved = self.check_moves_out();
                    (Step::Out, Task::batch([menu, moved]))
                }
            },
            (Step::TabMenu(0), [(id, a)]) => {
                if a.tab_menu_data().is_none() {
                    return self.check_fails("the menu of the tab did not stay open");
                }
                (Step::TabMenuPicture, picture_of(*id))
            },
            (Step::TabMenu(looks), _) => (Step::TabMenu(looks - 1), Task::none()),
            (Step::Out, [(_, a), (_, b)]) if b.shown && titled(b, "field") => {
                if a.tabs.len() != 1 || b.tabs.len() != 1 {
                    return self.check_fails("the tab is not alone in the second window");
                }
                ask(b, HELD);
                (Step::ReadOut, Task::none())
            },
            (Step::ReadOut, [_, (_, b)]) if answered(b, "typed:same") => {
                ok("\"Move to a new window\" moved the page with what was typed in it");
                if self.wants_pictures() {
                    (Step::BeforeMoved(5), Task::none())
                } else {
                    let moved = self.check_moves_back();
                    (Step::Back, moved)
                }
            },
            (Step::BeforeMoved(0), [_, (id, _)]) => (Step::MovedPicture, picture_of(*id)),
            (Step::BeforeMoved(looks), _) => (Step::BeforeMoved(looks - 1), Task::none()),
            (Step::Back, [(_, a)]) if a.tabs.len() == 2 && titled(a, "field") => {
                ask(a, HELD);
                (Step::ReadBack, Task::none())
            },
            (Step::ReadBack, [(id, a)]) if answered(a, "typed:same") => {
                let asked = self
                    .check
                    .as_ref()
                    .map_or(0, |run| run.fields.load(Ordering::SeqCst));
                if asked != 1 {
                    return self.check_fails(&format!("the server was asked {asked} times"));
                }
                ok(
                    "the tab went back, the second window closed, and the server counted one request",
                );
                let id = *id;
                let closed = self.one(id, Message::Command(Command::CloseTab));
                if !self.wants_pictures() {
                    let passed = self.check_passes();
                    return Task::batch([closed, passed]);
                }
                let menu = self.one(id, Message::MenuButton);
                (Step::Menu(5), Task::batch([closed, menu]))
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
