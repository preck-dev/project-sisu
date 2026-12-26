// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of permission questions (issue #322, section 14.2 to 14.4 of
//! `docs/design/ux/permission-prompts.md`): a page asks for notifications, from a server of its
//! own on the loopback address.
//!
//! * With no click on the page, the request is refused quietly, and the panel has the row "asked,
//!   not answered".
//! * After a click, the question appears, with the label beside the site button, and the page's
//!   own title says what answer it got. A click on "Allow this time" a fifth of a second after the
//!   question appeared changes nothing; one later allows (rule PQ10).
//! * Each of the three answers does what rule PA says: "Block" is refused again at once, with the
//!   label "Notifications blocked"; "Allow this time" is allowed again in the same tab and writes
//!   nothing; "Always allow" is allowed again after the window is started again from the same
//!   profile folder, and "Remove" in the panel forgets it, also in the file.
//!
//! What the window does with the engine is done here by the same code (`Held::step`,
//! `Permissions`, `Loaded`): only the drawing and the keys are not.
//!
//! The engine can be started once in a process, so this is one test. Starting the window again is
//! done as the window does at its start: the profile folder is read again, and a `Permissions`
//! takes what it holds.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use iced::keyboard::{self, key};
use preck_shell::engine::{Engine, Held, PageButton};
use preck_shell::keys::{Decision, Owner, PageKeys};
use preck_shell::permission::world::GUARD_MS;
use preck_shell::permission::{Answer, Kind, Outcome, Permissions, Pressed, Remembered, RowState};
use preck_shell::settings::profile::Context;
use preck_shell::settings::window::{self, Loaded};
use preck_shell::site_state::Seen;
use url::Url;

fn serve(listener: TcpListener, port: u16) {
    for stream in listener.incoming().flatten() {
        thread::spawn(move || answer(stream, port));
    }
}

/// The page: it asks for notifications 800 milliseconds after it loads (`/auto`), or 300
/// milliseconds after a press of the pointer on it (`/click`), and writes the answer it got into
/// its title.
fn page(when: &str) -> String {
    format!(
        "<!doctype html><html><head><title>ready</title></head>\
         <body style=\"margin:0\"><div style=\"width:100vw;height:100vh\"></div><script>\
         function ask() {{ Notification.requestPermission().then(function (r) {{ \
         document.title = 'asked:' + r; }}); }}\
         {when}</script></body></html>"
    )
}

/// A page whose scripts must go on while a question is open: a timer raises a counter every 100
/// milliseconds and writes it into the title, with the answer to the request once there is one
/// (`/ticks`, rule PQ5).
fn ticks_page() -> String {
    "<!doctype html><html><head><title>ready</title></head>\
     <body style=\"margin:0\"><div style=\"width:100vw;height:100vh\"></div><script>\
     var n = 0, r = '';\
     setInterval(function () { n++; document.title = 'ticks:' + n + ':' + r; }, 100);\
     function ask() { Notification.requestPermission().then(function (x) { r = x; }); }\
     document.addEventListener('mousedown', function () { setTimeout(ask, 300); });\
     </script></body></html>"
        .to_owned()
}

/// A page that asks again and again in the one document (`/again`): 800 milliseconds after it
/// loads, with no click, and 300 milliseconds after each press of the pointer. The title names
/// the document, how many answers it has had and the last one, so that a test can tell that it is
/// the same document.
fn again_page() -> String {
    "<!doctype html><html><head><title>ready</title></head>\
     <body style=\"margin:0\"><div style=\"width:100vw;height:100vh\"></div><script>\
     var doc = Math.random().toString(36).slice(2), n = 0;\
     function ask() { Notification.requestPermission().then(function (r) { n++; \
     document.title = 'again:' + doc + ':' + n + ':' + r; }); }\
     setTimeout(ask, 800);\
     document.addEventListener('mousedown', function () { setTimeout(ask, 300); });\
     </script></body></html>"
        .to_owned()
}

/// A page with two frames (`/frame`): the left half is a page of the same origin, the right half
/// one of another host (`127.0.0.2`). Each asks for notifications 300 milliseconds after a press
/// of the pointer in it, and tells the page what it was answered, which the page writes into its
/// title.
fn frame_page(port: u16) -> String {
    format!(
        "<!doctype html><html><head><title>ready</title></head><body style=\"margin:0\">\
         <iframe src=\"/same\" style=\"position:absolute;left:0;top:0;width:400px;height:600px;\
         border:0\"></iframe>\
         <iframe src=\"http://127.0.0.2:{port}/other\" style=\"position:absolute;left:400px;\
         top:0;width:400px;height:600px;border:0\"></iframe>\
         <script>window.addEventListener('message', function (e) {{ \
         document.title = 'frame:' + e.data; }});</script></body></html>"
    )
}

/// What a frame of `/frame` runs: it asks after a press of the pointer, and says what came of it.
fn framed_page(name: &str) -> String {
    format!(
        "<!doctype html><html><head><title>{name}</title></head>\
         <body style=\"margin:0\"><div style=\"width:100vw;height:100vh\"></div><script>\
         function ask() {{ Notification.requestPermission().then(function (r) {{ \
         parent.postMessage('{name}:' + r, '*'); }}); }}\
         document.addEventListener('mousedown', function () {{ setTimeout(ask, 300); }});\
         </script></body></html>"
    )
}

/// A page that writes to the clipboard (`/clipwrite`, issue #334). On a press of the pointer on
/// it, it writes `page-wrote` at once; the first time, it writes `page-late` again 5.6 seconds
/// after that press, when its five seconds are over. The title says what came of each write:
/// `wrote`, or `late:error:` and the name of the error.
fn clip_write_page() -> String {
    "<!doctype html><html><head><title>ready</title></head>\
     <body style=\"margin:0\"><div style=\"width:100vw;height:100vh\"></div><script>\
     function write(tag, text) { navigator.clipboard.writeText(text).then(\
     function () { document.title = tag === 'late' ? 'late:wrote' : 'wrote'; }, \
     function (e) { document.title = tag + ':error:' + e.name; }); }\
     var late = false;\
     document.addEventListener('mousedown', function () { write('click', 'page-wrote'); \
     if (!late) { late = true; setTimeout(function () { write('late', 'page-late'); }, 5600); } });\
     </script></body></html>"
        .to_owned()
}

/// A page that writes to the clipboard 800 milliseconds after it loads, with no click or key
/// press on it (`/clipwriteauto`, issue #334). The title says what came of it.
fn clip_write_auto_page() -> String {
    "<!doctype html><html><head><title>ready</title></head>\
     <body style=\"margin:0\"><script>\
     setTimeout(function () { navigator.clipboard.writeText('page-overwrote').then(\
     function () { document.title = 'auto:wrote'; }, \
     function (e) { document.title = 'auto:error:' + e.name; }); }, 800);\
     </script></body></html>"
        .to_owned()
}

/// A page that reads the clipboard (`/clipread`, issue #334): 800 milliseconds after it loads
/// with no click (`auto`), 300 milliseconds after the first press of the pointer on it
/// (`click`), and, once, 5.6 seconds after that press, when its five seconds are over (`late`).
/// The title says what the read came to: the text, or the name of the error.
fn clip_read_page() -> String {
    "<!doctype html><html><head><title>ready</title></head>\
     <body style=\"margin:0\"><div style=\"width:100vw;height:100vh\"></div><script>\
     function read(tag) { navigator.clipboard.readText().then(function (t) { \
     document.title = tag + ':' + t; }, function (e) { document.title = tag + ':error:' + e.name; }); }\
     var late = false;\
     setTimeout(function () { read('auto'); }, 800);\
     document.addEventListener('mousedown', function () { \
     setTimeout(function () { read('click'); }, 300); \
     if (!late) { late = true; setTimeout(function () { read('late'); }, 5600); } });\
     </script></body></html>"
        .to_owned()
}

/// A page that reads the clipboard in the handler of the first press of the pointer on it, and
/// again from a timer four seconds after that press (`/clipreadtimer`, issue #398, F12): the
/// first is what the click is for, the second is not. Each later press reads once. The title says
/// what each read came to: `first`, `four` or `again`, and the text or the name of the error.
fn clip_read_timer_page() -> String {
    "<!doctype html><html><head><title>ready</title></head>\
     <body style=\"margin:0\"><div style=\"width:100vw;height:100vh\"></div><script>\
     function read(tag) { navigator.clipboard.readText().then(function (t) { \
     document.title = tag + ':' + t; }, function (e) { document.title = tag + ':error:' + e.name; }); }\
     var presses = 0;\
     document.addEventListener('mousedown', function () { presses++; \
     if (presses === 1) { read('first'); setTimeout(function () { read('four'); }, 4000); } \
     else { read('again'); } });\
     </script></body></html>"
        .to_owned()
}

fn answer(mut stream: TcpStream, port: u16) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_owned();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    let (status, body) = match path.as_str() {
        "/auto" => ("200 OK", page("setTimeout(ask, 800);")),
        "/click" => (
            "200 OK",
            page("document.addEventListener('mousedown', function () { setTimeout(ask, 300); });"),
        ),
        // Asks 300 milliseconds after a key goes down on it (issue #331).
        "/key" => (
            "200 OK",
            page("document.addEventListener('keydown', function () { setTimeout(ask, 300); });"),
        ),
        "/ticks" => ("200 OK", ticks_page()),
        "/clipwrite" => ("200 OK", clip_write_page()),
        "/clipwriteauto" => ("200 OK", clip_write_auto_page()),
        "/clipread" => ("200 OK", clip_read_page()),
        "/clipreadtimer" => ("200 OK", clip_read_timer_page()),
        "/again" => ("200 OK", again_page()),
        "/frame" => ("200 OK", frame_page(port)),
        "/same" => ("200 OK", framed_page("same")),
        "/other" => ("200 OK", framed_page("other")),
        _ => ("404 Not Found", String::new()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// The window, as far as permissions go.
struct Window {
    engine: Engine,
    permissions: Permissions,
    held: Held,
    loaded: Loaded,
    context: Context,
    outcomes: Vec<Outcome>,
    /// Who asked, in order: the origin of the document, and whether it is a frame.
    sources: Vec<(String, bool)>,
    /// The folder of the profile, read again by [`Window::start_again`].
    folder: std::path::PathBuf,
    /// The keys that the page was given the press of (`keys.rs`).
    keys: PageKeys,
}

impl Window {
    fn new(engine: Engine, folder: &Path) -> Window {
        let mut window = Window {
            engine,
            permissions: Permissions::new(),
            held: Held::default(),
            loaded: window::load(Some(folder), None, &BTreeSet::new()),
            context: window::context(),
            outcomes: Vec::new(),
            sources: Vec::new(),
            folder: folder.to_owned(),
            keys: PageKeys::default(),
        };
        window.start_again();
        window
    }

    /// The window is started again from the same folder: what lives in memory is gone, and the
    /// profile is read (rule PA8).
    fn start_again(&mut self) {
        self.held.refuse_all();
        self.held = Held::default();
        self.loaded = window::load(Some(&self.folder), None, &BTreeSet::new());
        self.permissions = Permissions::new();
        self.permissions.start(&self.loaded.profile, &self.context);
        self.permissions.keep(&mut self.loaded);
    }

    /// One round of the window's work, as the window's pump does it.
    fn pump(&mut self) {
        self.engine.spin();
        let new_document = self
            .engine
            .take_seen()
            .iter()
            .any(|seen| matches!(seen, Seen::NewDocument(_)));
        let asks = self.engine.take_permission_asks();
        self.sources.extend(
            asks.iter()
                .map(|ask| (ask.origin().to_owned(), ask.is_frame())),
        );
        let page = self.engine.page();
        assert!(page.crashed.is_none(), "{:?}", page.crashed);
        let address = page.url.filter(|url| url != "about:blank");
        let step = self.held.step(
            &mut self.permissions,
            address.as_deref(),
            new_document,
            asks,
        );
        self.outcomes.extend(step.outcomes);
        // What the window does with its pictures: they show the question, if one is open.
        self.permissions.seen(self.permissions.showing());
        self.permissions.keep(&mut self.loaded);
    }

    fn until(&mut self, what: &str, done: impl Fn(&Window) -> bool) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) {
            self.pump();
            if done(self) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "gave up waiting for {what}: title {:?}, outcomes {:?}",
            self.title(),
            self.outcomes
        );
    }

    fn wait(&mut self, milliseconds: u64) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(milliseconds) {
            self.pump();
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn title(&self) -> String {
        self.engine.page().title.unwrap_or_default()
    }

    /// The count that the page of `/ticks` has written into its title.
    fn ticks(&self) -> u32 {
        self.title()
            .strip_prefix("ticks:")
            .and_then(|rest| rest.split(':').next())
            .and_then(|count| count.parse().ok())
            .unwrap_or(0)
    }

    /// The document and the number of answers that the page of `/again` has written into its
    /// title.
    fn again(&self) -> (String, u32) {
        let title = self.title();
        let mut parts = title.strip_prefix("again:").unwrap_or("").split(':');
        let document = parts.next().unwrap_or("").to_owned();
        let count = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        (document, count)
    }

    fn load(&mut self, address: &str) {
        let before = self.engine.page().loads;
        self.outcomes.clear();
        self.engine.load(Url::parse(address).unwrap());
        self.until("the page to load", |w| w.engine.page().loads > before);
        // Let the first document of the new page be seen before anything is asked of it.
        self.wait(300);
    }

    /// A click on the page, as the window does it: the permissions hear of it, and so does the
    /// page.
    fn click(&mut self) {
        self.click_at(100.0, 100.0);
    }

    fn click_at(&mut self, x: f32, y: f32) {
        self.permissions.click_elsewhere();
        self.engine.mouse_button(true, PageButton::Left, x, y);
        self.engine.mouse_button(false, PageButton::Left, x, y);
    }

    /// "Remove" in the panel, as the window does it: the answer is forgotten, in the file too, and
    /// so is it by the document that is open.
    fn remove(&mut self, kind: Kind) {
        self.permissions.remove(kind);
        self.engine.reset_permission(kind);
        self.permissions.keep(&mut self.loaded);
    }

    fn asked(&self) -> bool {
        self.permissions.question().is_some()
    }

    /// A press and a release of a key with the keyboard on the page, as the window does it: the
    /// keys code (`keys.rs`) says whether the page has it, and a press that counts is a click on
    /// the page for the permissions (rule PG1).
    fn key(&mut self, pressed: keyboard::Key, code: key::Code) {
        let press = keyboard::Event::KeyPressed {
            key: pressed.clone(),
            modified_key: pressed.clone(),
            physical_key: key::Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        };
        let release = keyboard::Event::KeyReleased {
            key: pressed.clone(),
            modified_key: pressed,
            physical_key: key::Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
        };
        for event in [press, release] {
            let owner = Owner {
                profile: &self.loaded.profile,
                escape_has_work: false,
            };
            if let Decision::Deliver { event, activation } = self.keys.decide(&event, &owner, true)
            {
                if activation {
                    self.permissions.click_on_page();
                }
                self.engine.key(event);
            }
        }
    }

    fn row(&self, kind: Kind) -> Option<RowState> {
        self.permissions
            .rows()
            .into_iter()
            .find(|row| row.kind == kind)
            .map(|row| row.state)
    }

    /// An answer is pressed, and what the page asked is given or refused, as the window does.
    fn press(&mut self, answer: Answer) -> Pressed {
        let (pressed, closed) = self.permissions.press(answer);
        if let (Pressed::Answered(given), Some(closed)) = (pressed, closed) {
            self.held
                .answered(&mut self.permissions, &closed, Some(given));
            self.permissions.keep(&mut self.loaded);
        }
        pressed
    }

    /// The question is closed without an answer (Escape, a click elsewhere), as the window does.
    fn dismiss(&mut self) {
        let closed = self.permissions.dismiss().expect("a question was open");
        self.held.answered(&mut self.permissions, &closed, None);
        self.permissions.keep(&mut self.loaded);
    }
}

#[test]
fn a_request_with_no_click_is_refused_then_a_click_brings_the_question_and_each_answer_is_kept() {
    // A failed check ends the process at once: with the page waiting for an answer, stopping the
    // engine after a panic does not come back.
    std::panic::set_hook(Box::new(|info| {
        // Straight to standard error, which the test harness does not hold back.
        let _ = writeln!(std::io::stderr(), "{info}");
        std::process::exit(1);
    }));
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    // The same server answers on another address of the loopback range: another host, for a
    // frame of another origin.
    let other = TcpListener::bind(("127.0.0.2", port)).expect("the same port on 127.0.0.2");
    thread::spawn(move || serve(listener, port));
    thread::spawn(move || serve(other, port));
    let auto = format!("http://127.0.0.1:{port}/auto");
    let click = format!("http://127.0.0.1:{port}/click");

    let profile = tempfile::tempdir().expect("a folder for the profile");
    processes::as_asked();
    let engine = Engine::new(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse(&click).unwrap(),
    )
    .expect("the engine starts");
    let mut window = Window::new(engine, profile.path());
    window.until("the first page", |w| w.engine.page().loads >= 1);
    window.wait(500);

    // 1. A page asks with no click first (rule PG3): refused quietly, no question, and the row of
    // the panel says so.
    window.load(&auto);
    window.until("the page's answer", |w| w.title() == "asked:default");
    assert!(!window.asked(), "a question with no click on the page");
    assert!(
        window.outcomes.contains(&Outcome::NoGesture),
        "{:?}",
        window.outcomes
    );
    assert_eq!(window.row(Kind::Notifications), Some(RowState::Asked));
    assert_eq!(window.permissions.blocked_label(), None);

    // 2. After a click the question appears (rule PQ13), and the page goes on (rule PQ5).
    window.load(&click);
    window.wait(1_000);
    // The clock of the rules stands still from before the question appears until after the
    // press of step 3, so that the press is in the half second on a machine of any speed.
    window.permissions.hold_clock();
    window.click();
    window.until("the question", |w| w.asked());
    let question = window.permissions.question().expect("the question");
    assert_eq!(question.label, "Show notifications?");
    assert_eq!(
        question.sentence(),
        format!("127.0.0.1:{port} wants to show you notifications.")
    );
    assert_eq!(window.title(), "ready", "the page has not been answered");

    // 3. A click on "Allow this time" in the first half second changes nothing (rule PQ10), and
    // "Block" acts at once.
    let (pressed, closed) = window.permissions.press(Answer::Once);
    assert_eq!((pressed, closed), (Pressed::Dropped, None));
    assert!(window.asked());
    // The half second, which started again with that press, is over.
    window.permissions.release_clock(GUARD_MS);

    // "Allow this time": the page is given what it asked for; nothing is written (rule PA4).
    assert_eq!(window.press(Answer::Once), Pressed::Answered(Answer::Once));
    window.until("the page's answer", |w| w.title() == "asked:granted");
    assert_eq!(
        window.permissions.remembered(Kind::Notifications),
        Some(Remembered::Once)
    );
    assert!(window.loaded.profile.lists.answers.is_empty());
    assert_eq!(
        window.row(Kind::Notifications),
        Some(RowState::Remembered(Remembered::Once))
    );
    // Again in the same tab, with another document of the same site: no question.
    window.load(&click);
    window.wait(500);
    window.click();
    window.until("the page's answer", |w| w.title() == "asked:granted");
    assert!(!window.asked());
    assert!(window.loaded.profile.lists.answers.is_empty());
    // After a restart it is a question again.
    window.start_again();
    window.load(&click);
    window.wait(500);
    window.click();
    window.until("the question", |w| w.asked());

    // 4. "Block": at once, and refused; remembered, also after a restart (rule PA3); the label
    // stands beside the site button after a click (rule PA6).
    assert_eq!(
        window.press(Answer::Block),
        Pressed::Answered(Answer::Block)
    );
    window.until("the page's answer", |w| w.title() == "asked:denied");
    assert_eq!(window.loaded.profile.lists.answers.len(), 1);
    assert_eq!(window.loaded.profile.lists.answers[0].state, "blocked");
    window.start_again();
    window.load(&click);
    window.wait(500);
    window.click();
    window.until("the page's refusal", |w| w.title() == "asked:denied");
    assert!(!window.asked(), "a question after Block");
    assert_eq!(
        window.permissions.blocked_label().as_deref(),
        Some("Notifications blocked")
    );
    assert_eq!(
        window.row(Kind::Notifications),
        Some(RowState::Remembered(Remembered::Block))
    );

    // 5. "Remove" in the panel forgets it, in the file too (rule PL3): the next click brings the
    // question again.
    window.remove(Kind::Notifications);
    window.permissions.keep(&mut window.loaded);
    assert!(window.loaded.profile.lists.answers.is_empty());
    assert_eq!(window.permissions.blocked_label(), None);
    window.load(&click);
    window.wait(500);
    window.click();
    window.until("the question", |w| w.asked());

    // 6. "Always allow": allowed, written with the day of last use, and allowed again after a
    // restart with no question and no click needed for the answer (rules PA5 and PA8).
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        window.press(Answer::Always),
        Pressed::Answered(Answer::Always)
    );
    window.until("the page's answer", |w| w.title() == "asked:granted");
    let kept = window.loaded.profile.lists.answers.clone();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].host, format!("127.0.0.1:{port}"));
    assert_eq!(kept[0].what, "Show notifications");
    assert_eq!(kept[0].state, "always allowed");
    assert!(kept[0].last_use.is_some());
    window.start_again();
    window.load(&click);
    window.wait(500);
    window.click();
    window.until("the page's answer", |w| w.title() == "asked:granted");
    assert!(!window.asked(), "a question after Always allow");
    assert!(window.outcomes.contains(&Outcome::Allowed));

    // 7. "Remove" on this row, too: after it the page asks again.
    window.remove(Kind::Notifications);
    window.permissions.keep(&mut window.loaded);
    assert!(window.loaded.profile.lists.answers.is_empty());
    assert_eq!(window.permissions.remembered(Kind::Notifications), None);

    // 8. The page is not stopped while the question is open (rule PQ5): a timer of the page goes
    // on rising while the question stands, and goes on after it is answered.
    let ticks = format!("http://127.0.0.1:{port}/ticks");
    window.load(&ticks);
    window.wait(500);
    window.click();
    window.until("the question", |w| w.asked());
    let first = window.ticks();
    window.wait(1_500);
    assert!(window.asked(), "the question closed by itself");
    let later = window.ticks();
    assert!(
        later >= first + 8,
        "the page's timer stopped while the question was open: {first} then {later}"
    );
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        window.press(Answer::Block),
        Pressed::Answered(Answer::Block)
    );
    window.until("the page's answer", |w| w.title().ends_with(":denied"));
    window.remove(Kind::Notifications);

    // 9. A request that is refused quietly is not remembered (rules PG3 and PA7): the same
    // document asks with no click, is refused, and is asked about at its next click, with no
    // reload between. And "Remove" makes the next request in the same document ask again, after
    // each of the answers.
    let again = format!("http://127.0.0.1:{port}/again");
    window.load(&again);
    window.until("the quiet refusal", |w| w.title().ends_with(":default"));
    let (document, answers) = window.again();
    assert_eq!(answers, 1);
    assert!(!window.asked());
    assert_eq!(window.row(Kind::Notifications), Some(RowState::Asked));
    window.click();
    window.until("the question", |w| w.asked());
    thread::sleep(Duration::from_millis(700));
    assert_eq!(window.press(Answer::Once), Pressed::Answered(Answer::Once));
    window.until("the page's answer", |w| w.again().1 == 2);
    assert_eq!(window.again(), (document.clone(), 2));
    assert!(window.title().ends_with(":granted"), "{}", window.title());
    // Again, in the same document: the engine has the answer, and the window is not asked.
    let asked_so_far = window.sources.len();
    window.click();
    window.until("the page's answer", |w| w.again().1 == 3);
    assert_eq!(window.sources.len(), asked_so_far, "the window was asked");
    assert!(!window.asked());
    // "Remove": the same document asks again, and the question comes.
    window.remove(Kind::Notifications);
    window.click();
    window.until("the question", |w| w.asked());
    assert_eq!(window.sources.len(), asked_so_far + 1);
    assert_eq!(window.again().0, document, "the page was reloaded");
    // "Block", then "Remove", then a request: the same.
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        window.press(Answer::Block),
        Pressed::Answered(Answer::Block)
    );
    window.until("the page's answer", |w| w.again().1 == 4);
    assert!(window.title().ends_with(":denied"), "{}", window.title());
    window.click();
    window.until("the page's refusal", |w| w.again().1 == 5);
    assert!(!window.asked(), "a question after Block");
    assert_eq!(window.sources.len(), asked_so_far + 1);
    window.remove(Kind::Notifications);
    window.click();
    window.until("the question", |w| w.asked());
    assert_eq!(window.again().0, document, "the page was reloaded");
    thread::sleep(Duration::from_millis(700));
    assert_eq!(window.press(Answer::Once), Pressed::Answered(Answer::Once));
    window.until("the page's answer", |w| w.again().1 == 6);
    window.remove(Kind::Notifications);
    assert!(window.loaded.profile.lists.answers.is_empty());

    // 10. Who asks (rule PQ7): the page itself says its own origin; a frame of the same origin
    // says so, and is a frame; the question names the page in the address field either way. A
    // frame of another host is refused with no question and the page is told that it was
    // refused: the engine does not say whether the page passed the kind on to it.
    let frame = format!("http://127.0.0.1:{port}/frame");
    window.load(&frame);
    window.wait(1_000);
    window.sources.clear();
    window.click_at(100.0, 100.0);
    window.until("the question of the frame", |w| w.asked());
    assert_eq!(
        window.sources,
        [(format!("http://127.0.0.1:{port}"), true)],
        "who asked"
    );
    assert_eq!(
        window
            .permissions
            .question()
            .expect("the question")
            .sentence(),
        format!("127.0.0.1:{port} wants to show you notifications.")
    );
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        window.press(Answer::Block),
        Pressed::Answered(Answer::Block)
    );
    window.until("the frame's answer", |w| w.title() == "frame:same:denied");
    // "Remove" reaches the frame too: its document asks the window again.
    window.remove(Kind::Notifications);
    window.click_at(100.0, 100.0);
    window.until("the question of the frame again", |w| w.asked());
    thread::sleep(Duration::from_millis(700));
    assert_eq!(window.press(Answer::Once), Pressed::Answered(Answer::Once));
    window.until("the frame's answer", |w| w.title() == "frame:same:granted");
    window.remove(Kind::Notifications);
    window.sources.clear();
    window.outcomes.clear();
    window.click_at(600.0, 100.0);
    window.until("the other frame's answer", |w| {
        w.title() == "frame:other:denied"
    });
    assert!(!window.asked(), "a question for a frame of another host");
    assert_eq!(
        window.sources,
        [(format!("http://127.0.0.2:{port}"), true)],
        "who asked"
    );
    assert_eq!(window.outcomes, [Outcome::FrameOfAnotherHost]);
    assert!(window.loaded.profile.lists.answers.is_empty());

    // 11. A question closed without an answer (Escape, a click elsewhere) tells the page that
    // this request was refused, and nothing is remembered, by the page either (rule PA7): the
    // title says `default`, not `denied`, and the profile holds nothing.
    window.load(&again);
    window.wait(1_500);
    window.click();
    window.until("the question", |w| w.asked());
    window.dismiss();
    window.until("the page's answer", |w| w.again().1 == 2);
    assert!(window.title().ends_with(":default"), "{}", window.title());
    assert!(!window.asked());
    assert!(window.loaded.profile.lists.answers.is_empty());

    // The same document cannot bring the question up again (rule PG6); after a reload the new
    // one can (rule PQ9).
    window.click();
    window.until("the quiet refusal", |w| w.again().1 == 3);
    assert!(!window.asked(), "a second question in one document");
    let (document, _) = window.again();
    window.engine.reload();
    window.until("the reloaded page", |w| {
        let (now, answers) = w.again();
        !now.is_empty() && now != document && answers == 1
    });
    window.wait(500);
    window.click();
    window.until("the question after a reload", |w| w.asked());
    window.dismiss();
    window.until("the page's answer", |w| w.again().1 == 2);

    // 12. A key press on the page is a click for the next request, but Escape, and Shift on its
    // own, are not (rule PG1): a page that asks after one of them is refused quietly.
    let keyed = format!("http://127.0.0.1:{port}/key");
    // The last click on a page was a moment ago: let its five seconds pass.
    thread::sleep(Duration::from_millis(5_200));
    window.load(&keyed);
    window.key(keyboard::Key::Named(key::Named::Escape), key::Code::Escape);
    window.until("the page's answer", |w| w.title() == "asked:default");
    assert!(!window.asked(), "a question after Escape");
    assert!(
        window.outcomes.contains(&Outcome::NoGesture),
        "{:?}",
        window.outcomes
    );
    window.load(&keyed);
    window.key(
        keyboard::Key::Named(key::Named::Shift),
        key::Code::ShiftLeft,
    );
    window.until("the page's answer", |w| w.title() == "asked:default");
    assert!(!window.asked(), "a question after Shift on its own");

    // 13. A key press, not a click, brings the question: the page asks 300 milliseconds after a
    // key went down on it (the section on keys of the specification, rule PG1).
    window.load(&keyed);
    window.key(keyboard::Key::Character("a".into()), key::Code::KeyA);
    window.until("the question", |w| w.asked());
    let question = window.permissions.question().expect("the question");
    assert_eq!(question.label, "Show notifications?");
    assert_eq!(window.title(), "ready", "the page has not been answered");
    // The page waits for the answer, so it is given one before the engine is stopped.
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        window.press(Answer::Block),
        Pressed::Answered(Answer::Block)
    );
    window.until("the page's answer", |w| w.title() == "asked:denied");
    window.remove(Kind::Notifications);

    // 14. Writing to the clipboard after a click works, with no question (issue #334).
    window.load(&format!("http://127.0.0.1:{port}/clipwrite"));
    window.wait(500);
    window.click();
    window.until("the write", |w| w.title() == "wrote");
    assert!(!window.asked(), "a question for a write");
    // A write more than five seconds after the click is refused with `NotAllowedError`
    // (section 3.3 of the design: after a click or key press, and at no other time).
    window.until("the late write", |w| {
        w.title() == "late:error:NotAllowedError"
    });
    assert!(!window.asked(), "a question for a write");
    // A write with no click on the page at all is refused too.
    window.load(&format!("http://127.0.0.1:{port}/clipwriteauto"));
    window.until("the refused write", |w| {
        w.title() == "auto:error:NotAllowedError"
    });
    assert!(!window.asked(), "a question for a write");

    // 15. A read with no click or key press first gets nothing: the page's promise is rejected
    // with `NotAllowedError`, there is no question, and the panel has the row "asked, not
    // answered" (rules PA5 and PG3). The click of step 14 is more than five seconds old.
    window.load(&format!("http://127.0.0.1:{port}/clipread"));
    window.until("the refused read", |w| {
        w.title() == "auto:error:NotAllowedError"
    });
    assert!(!window.asked(), "a question with no click on the page");
    assert!(
        window.outcomes.contains(&Outcome::NoGesture),
        "{:?}",
        window.outcomes
    );
    assert_eq!(window.row(Kind::Clipboard), Some(RowState::Asked));

    // 16. After a click the question comes, and the page waits for the answer. "Allow this
    // time" gives the page the text that the first page wrote after its click: the two refused
    // writes of step 14 (`page-late`, `page-overwrote`) did not replace it.
    window.click();
    window.until("the question", |w| w.asked());
    let question = window.permissions.question().expect("the question");
    assert_eq!(question.label, "Read your clipboard?");
    assert_eq!(
        window.title(),
        "auto:error:NotAllowedError",
        "not answered yet"
    );
    thread::sleep(Duration::from_millis(700));
    assert_eq!(window.press(Answer::Once), Pressed::Answered(Answer::Once));
    window.until("the text", |w| w.title() == "click:page-wrote");

    // 17. Allowed, a read still needs a click in the five seconds before it: the page's second
    // read, 5.6 seconds after the click, is refused with no question (rule PA5).
    window.until("the late read", |w| {
        w.title() == "late:error:NotAllowedError"
    });
    assert!(!window.asked(), "a question for a read that is allowed");
    assert!(
        window.outcomes.contains(&Outcome::AllowedNoGesture),
        "{:?}",
        window.outcomes
    );

    // 18. A click again: the answer "this time" holds in the tab, so the page reads with no
    // question. After "Remove" in the panel the same click asks again, and "Block" refuses it.
    window.click();
    window.until("the text again", |w| w.title() == "click:page-wrote");
    assert!(!window.asked(), "a question for a read that is allowed");
    window.remove(Kind::Clipboard);
    window.click();
    window.until("the question again", |w| w.asked());
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        window.press(Answer::Block),
        Pressed::Answered(Answer::Block)
    );
    window.until("the refused read", |w| {
        w.title() == "click:error:NotAllowedError"
    });
    window.remove(Kind::Clipboard);

    // 19. A read needs the click that it follows, within two seconds, and uses it up (rule PG10,
    // issue #398, F12). The page reads in the handler of its first press, and again from a
    // timer four seconds after it. The first brings the question (nothing is remembered since
    // step 18), and "Allow this time" gives the text; the second, four seconds after the click
    // and in a timer, is refused with no question, though the click still counts for five seconds
    // for any other kind and the read is allowed in this tab. A later press reads once more, with
    // no question: a new click is a new activation.
    window.load(&format!("http://127.0.0.1:{port}/clipreadtimer"));
    window.wait(500);
    window.click();
    window.until("the question", |w| w.asked());
    assert_eq!(
        window.permissions.question().expect("the question").label,
        "Read your clipboard?"
    );
    thread::sleep(Duration::from_millis(700));
    assert_eq!(window.press(Answer::Once), Pressed::Answered(Answer::Once));
    window.until("the text", |w| w.title() == "first:page-wrote");
    window.until("the read in the timer", |w| {
        w.title() == "four:error:NotAllowedError"
    });
    assert!(!window.asked(), "a question for a read in a timer");
    assert!(
        window.outcomes.contains(&Outcome::AllowedNoGesture),
        "{:?}",
        window.outcomes
    );
    window.click();
    window.until("the read of the new click", |w| {
        w.title() == "again:page-wrote"
    });
    assert!(!window.asked(), "a question for a read that is allowed");
    window.remove(Kind::Clipboard);
}
