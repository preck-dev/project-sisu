// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page tests of a private window (`docs/design/ux/windows.md`), in real windows.
//!
//! `preck-shell --check-private WORD` is the run of rule PV7: Ctrl+Shift+N opens a private
//! window, whose page holds WORD in its address, title, content, cookie and storage. The window
//! is closed, a second private window finds nothing of it (PV4), nor does the ordinary window,
//! and the program ends. `etc/ci/check_private_session.py` then looks for WORD in every file and
//! every line of output. `--check-private-control WORD` visits the same page in the ordinary
//! window instead, so that the script can show that it finds the word where one is kept. Nothing
//! here ever prints the word or a title.
//!
//! `--check-private-look` opens a private window with two tabs, looks at its mark, title and
//! tree (PM1 and PM4) and closes the ordinary window. With `--screenshot FILE` it saves a
//! picture in each palette, in high contrast and with large text, and ends; without it the
//! private window stays, to be read by a screen reader's interface.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use super::check::{beside, key, ok, picture_of, titled};
use super::*;
use crate::cli::PrivateCheck;
use crate::look::{Choice, Scheme, Variant};

/// What is drawn for the pictures: a name, a palette and a variant.
const LOOKS: [(&str, Scheme, Variant); 8] = [
    ("fjord-light", Scheme::Fjord, Variant::Light),
    ("fjord-dark", Scheme::Fjord, Variant::Dark),
    ("birch-light", Scheme::Birch, Variant::Light),
    ("birch-dark", Scheme::Birch, Variant::Dark),
    ("aurora-light", Scheme::Aurora, Variant::Light),
    ("aurora-dark", Scheme::Aurora, Variant::Dark),
    ("kaamos-dark", Scheme::Kaamos, Variant::Dark),
    ("high-contrast", Scheme::Fjord, Variant::HighContrast),
];

/// How many looks pass before a picture, so that the window has drawn what it now is.
const SETTLE: u8 = 5;

#[derive(Clone, Copy, Debug)]
enum Step {
    /// The first window is shown.
    First,
    /// There is a private window, with its mark.
    Opened,
    /// The private window of `--check-private-look` has a second tab.
    Tabbed,
    /// The ordinary window of `--check-private-look` is going, before the first picture.
    Alone,
    /// Picture `n` is drawn after `wait` more looks. The one after the last of [`LOOKS`] is
    /// that with large text.
    Draw { n: usize, wait: u8 },
    /// Picture `n` is taken.
    Taken(usize),
    /// The window stays open to be read.
    Stays,
    /// The page has stored the word, in the window in this place.
    Stored(usize),
    /// The private window is gone.
    Closed,
    /// There is a second private window.
    Again,
    /// Its page has looked for what the first one stored.
    Read,
    /// It is gone, and the ordinary window looks too.
    Ordinary,
}

pub(super) struct Run {
    which: PrivateCheck,
    step: Step,
    /// The address of the server, ending with a slash.
    server: String,
    pictures: Option<PathBuf>,
}

impl Run {
    pub(super) fn start(which: PrivateCheck, pictures: Option<PathBuf>) -> Run {
        // Every way of ending other than the last step is a failure.
        EXIT_CODE.store(1, Ordering::Relaxed);
        let word = match &which {
            PrivateCheck::Private(word) | PrivateCheck::Control(word) => word.clone(),
            PrivateCheck::Look => String::new(),
        };
        Run {
            which,
            step: Step::First,
            server: serve(word),
            pictures,
        }
    }
}

/// The page that holds `word` everywhere a site can put it. Its title says `stored WORD` once
/// all of it is stored.
fn storing_page(word: &str) -> String {
    format!(
        r#"<!doctype html><title>{word}</title><p>{word}</p>
<script src="/{word}-missing.js"></script><script>
const word = '{word}';
const done = (request) => new Promise((yes, no) => {{
  request.onsuccess = () => yes(request.result);
  request.onerror = () => no(request.error);
}});
(async () => {{
  localStorage.setItem('k', word);
  sessionStorage.setItem('k', word);
  if (window.indexedDB) {{
    const open = indexedDB.open(word, 1);
    open.onupgradeneeded = () => open.result.createObjectStore('s');
    const db = await done(open);
    await done(db.transaction('s', 'readwrite').objectStore('s').put(word, word));
  }}
  if (window.caches) {{
    const cache = await caches.open(word);
    await cache.put('/' + word, new Response(word));
  }}
  document.title = 'stored ' + word;
}})().catch(() => document.title = 'failed');
</script>"#
    )
}

/// A server on the loopback address. `start` leads to the address that holds `word`, so that the
/// word is never typed into the window. The title of `read` says what its page finds.
fn serve(word: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let address = listener.local_addr().expect("the port");
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let word = word.clone();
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
                let path = request.split(' ').nth(1).unwrap_or_default();
                let (status, headers, body) = if path == "/start" {
                    (
                        "302 Found",
                        format!("Location: /{word}?q={word}\r\n"),
                        String::new(),
                    )
                } else if path == "/read" {
                    (
                        "200 OK",
                        "Cache-Control: no-store\r\n".to_owned(),
                        "<title>no script</title><script>document.title='read:'+document.cookie+\
                         (localStorage.getItem('k')||'')</script>"
                            .to_owned(),
                    )
                } else if !word.is_empty() && path.starts_with(&format!("/{word}?")) {
                    (
                        "200 OK",
                        format!(
                            "Set-Cookie: w={word}; Max-Age=3600; Path=/\r\n\
                             Cache-Control: max-age=3600\r\n"
                        ),
                        storing_page(&word),
                    )
                } else {
                    ("404 Not Found", String::new(), String::new())
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{headers}Content-Type: text/html\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    format!("http://{address}/")
}

/// Whether the window has the mark, the title and the tree of a private window, with the mark
/// inside the window (PM1 and PM4).
fn marked(app: &App) -> bool {
    let inside = app
        .access
        .parts
        .get(&Part::PrivateMark)
        .is_some_and(|mark| {
            mark.x0 >= 0.0 && mark.x1 > mark.x0 && mark.x1 <= f64::from(app.window_width)
        });
    let tree = access::build(&app.access_state(), &Layout::default());
    let first = tree
        .nodes
        .iter()
        .find(|(id, _)| *id == access::WINDOW)
        .and_then(|(_, window)| window.children().first().copied());
    inside && first == Some(access::PRIVATE_MARK) && app.title() == strings::private::WINDOW
}

impl Windows {
    /// Has the window in this place go to the page `name` of the server.
    fn private_check_opens(&mut self, at: usize, name: &str) -> Task<Routed> {
        let Some(server) = self.private_check.as_ref().map(|run| run.server.clone()) else {
            return Task::none();
        };
        let Some(id) = self.open.get(at).map(|(id, _)| *id) else {
            return Task::none();
        };
        let typed = self.one(id, Message::AddressEdited(format!("{server}{name}")));
        let go = self.one(id, Message::Command(Command::GoToAddress));
        Task::batch([typed, go])
    }

    /// Ends the run: every step did what it should. The last window is closed.
    fn private_check_passes(&mut self) -> Task<Routed> {
        println!("preck-shell: the check passed");
        EXIT_CODE.store(0, Ordering::Relaxed);
        self.private_check = None;
        match self.first() {
            Some((id, _)) => self.one(id, key('w', true)),
            None => Task::none(),
        }
    }

    pub(super) fn private_check_picture(&mut self, picture: &Screenshot) -> Task<Routed> {
        let Some(run) = self.private_check.as_mut() else {
            return Task::none();
        };
        let (Step::Taken(n), Some(path)) = (run.step, run.pictures.as_deref()) else {
            return Task::none();
        };
        let name = LOOKS.get(n).map_or("large", |look| look.0);
        match save_screenshot(&beside(path, &format!("private-{name}")), picture) {
            Ok(line) => println!("ok: {line}"),
            Err(why) => return self.check_fails(&why),
        }
        if n == LOOKS.len() {
            // PM1 holds at the largest text as well.
            if !self.open.first().is_some_and(|(_, app)| marked(app)) {
                return self.check_fails("the mark is not in the window with large text");
            }
            ok("the mark is there with large text");
            return self.private_check_passes();
        }
        self.private_check_draws(n + 1)
    }

    /// Changes the private window to look `n` of the pictures.
    fn private_check_draws(&mut self, n: usize) -> Task<Routed> {
        let Some((_, app)) = self.open.first_mut() else {
            return self.check_fails("the private window is gone");
        };
        if let Some((_, palette, variant)) = LOOKS.get(n) {
            app.options.palette = Some(*palette);
            app.options.colours = Choice::Variant(*variant);
            app.restyle();
        } else {
            app.options.palette = None;
            app.options.colours = Choice::System;
            let large = crate::settings::profile::change(
                &app.context,
                &app.loaded.borrow().profile,
                "appearance.text_size",
                "200",
            )
            .after;
            app.apply_profile(&large);
        }
        if let Some(run) = self.private_check.as_mut() {
            run.step = Step::Draw { n, wait: SETTLE };
        }
        Task::none()
    }

    /// Has every window look where its parts are. A window does that by itself only while a
    /// screen reader or another tool watches it.
    fn private_check_looks(&mut self) -> Task<Routed> {
        Task::batch(
            self.open
                .iter_mut()
                .map(|(id, app)| scoped(*id, app.survey())),
        )
    }

    pub(super) fn private_check_step(&mut self) -> Task<Routed> {
        let looks = self.private_check_looks();
        let Some(run) = self.private_check.as_ref() else {
            return Task::none();
        };
        let (step, which, pictures) = (run.step, run.which.clone(), run.pictures.is_some());
        let word = match &which {
            PrivateCheck::Private(word) | PrivateCheck::Control(word) => word.as_str(),
            PrivateCheck::Look => "",
        };
        let stored = format!("stored {word}");
        // What a page of `read` says when it finds something.
        let found = |app: &App| {
            app.tabs
                .active()
                .page
                .title
                .as_deref()
                .is_some_and(|title| title.starts_with("read:") && title != "read:")
        };
        let (next, task) = match (step, &self.open[..]) {
            (_, [(_, a), ..]) if a.problem.is_some() => {
                return self.check_fails("the engine did not start");
            },
            (Step::First, [(id, a)]) if a.shown && !a.access.parts.is_empty() => {
                if a.access.parts.contains_key(&Part::PrivateMark) {
                    return self.check_fails("an ordinary window has the private mark");
                }
                let id = *id;
                if matches!(which, PrivateCheck::Control(_)) {
                    (Step::Stored(0), self.private_check_opens(0, "start"))
                } else {
                    (Step::Opened, self.one(id, key('n', true)))
                }
            },
            (Step::Opened, [(_, a), (id, b)])
                if b.shown && marked(b) && !a.access.parts.is_empty() =>
            {
                if a.access.parts.contains_key(&Part::PrivateMark) {
                    return self.check_fails("the ordinary window got the private mark");
                }
                if b.tabs.len() != 1 ||
                    b.tabs.active().content != Content::Start(StartPage::NewTab) ||
                    b.focus != Focus::Address
                {
                    return self.check_fails(
                        "the private window is not one new tab with the address field",
                    );
                }
                ok("Ctrl+Shift+N opened a private window with its mark, title and first page");
                let id = *id;
                if which == PrivateCheck::Look {
                    (Step::Tabbed, self.one(id, key('t', false)))
                } else {
                    (Step::Stored(1), self.private_check_opens(1, "start"))
                }
            },
            (Step::Tabbed, [(first, _), (_, b)]) if b.tabs.len() == 2 => {
                let first = *first;
                let closed = self.one(first, key('w', true));
                if pictures {
                    (Step::Alone, closed)
                } else {
                    (Step::Stays, closed)
                }
            },
            (Step::Stays, [(_, a)]) if marked(a) => {
                println!("preck-shell: the check passed");
                EXIT_CODE.store(0, Ordering::Relaxed);
                self.private_check = None;
                return Task::none();
            },
            (Step::Alone, [_]) => return self.private_check_draws(0),
            (Step::Draw { n, wait: 0 }, [(id, _)]) => (Step::Taken(n), picture_of(*id)),
            (Step::Draw { n, wait }, _) => (
                Step::Draw {
                    n,
                    wait: wait.saturating_sub(1),
                },
                Task::none(),
            ),
            (Step::Stored(at), _)
                if self
                    .open
                    .get(at)
                    .is_some_and(|(_, app)| titled(app, &stored)) =>
            {
                ok("the page stored the word in its cookie and storage");
                if at == 0 {
                    return self.private_check_passes();
                }
                let id = self.open[at].0;
                (Step::Closed, self.one(id, key('w', true)))
            },
            (Step::Closed, [(id, _)]) => (Step::Again, self.one(*id, key('n', true))),
            (Step::Again, [_, (_, b)]) if b.shown => {
                (Step::Read, self.private_check_opens(1, "read"))
            },
            (Step::Read, [_, (id, b)]) => {
                if found(b) {
                    return self.check_fails("a new private window found what the last one stored");
                }
                if !titled(b, "read:") {
                    return Task::none();
                }
                ok("a new private window finds nothing of the last one");
                let id = *id;
                (Step::Ordinary, {
                    let closed = self.one(id, key('w', true));
                    Task::batch([closed, self.private_check_opens(0, "read")])
                })
            },
            (Step::Ordinary, [(_, a)]) => {
                if found(a) {
                    return self.check_fails("the ordinary window found what was private");
                }
                if !titled(a, "read:") {
                    return Task::none();
                }
                ok("the ordinary window finds nothing of the private one");
                return self.private_check_passes();
            },
            _ => return looks,
        };
        if let Some(run) = self.private_check.as_mut() {
            run.step = next;
        }
        Task::batch([looks, task])
    }
}
