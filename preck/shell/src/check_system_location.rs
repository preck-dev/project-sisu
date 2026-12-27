// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the system's location service (`preck-shell --check-system-location`; issue
//! #376, test LT6 and the part of LT2 that concerns the system of `docs/design/location.md`).
//!
//! The engine runs with no window and with a stand-in for the system's service
//! ([`StandIn`], which answers what it is told to and counts how often it was asked). A small
//! server on the loopback address (`127.0.0.1`, and `127.0.0.2`, which is another host) serves a
//! page that asks for the position after a click, and a page that watches. What the window does
//! with the engine is done here by the same code as in the window (`Held::step_in`,
//! `Permissions`, `Engine::set_source`): only the drawing and the keys are not. The test
//! checks:
//!
//! * with the usual value (the place), nothing is asked of the system, however often a page asks
//!   and whatever it is allowed (LS3, LT2);
//! * choosing the system's service asks it nothing either, and a site that was allowed under the
//!   place is asked again, with the line for the system in its question (LO5, LS2); nothing is
//!   asked of the service until a site is allowed under this source and asks (LS3);
//! * "Allow this time" under the system gives the page what the stand-in answers, and not the
//!   place that is also set (LO4);
//! * a refusal, and a service that finds nothing, give the page the answer that no position is
//!   available, although a place is set (LO4, LS4), and the window can tell which (rule LS4: the
//!   panel says so);
//! * an answer is carried out only under the source it was given under, and holds again when the
//!   setting is changed back; an "Always allow" is written into the profile with the source it
//!   was given under (LO5);
//! * a page that watches under the system is told what the stand-in answers, and nothing more
//!   after the setting is changed back;
//! * a page that watches under the system, and is left for another page of the tab, is no longer
//!   watching and the service is not asked again for it, however long it is left; with the usual
//!   value a page that watches does not reach the service either (LS3, LT2);
//! * the engine's own source, which is armed with a test position, is never reached (LT2).
//!
//! On Windows the real service is asked once as well: the runner has no location service that
//! is on, so the answer is a refusal or no position, and what this shows is that the call to
//! Windows is made, is answered and is understood. The engine starts once in a process, so this
//! is one run.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use url::Url;

use crate::check_end;
use crate::engine::{Engine, Held, PageButton, WATCH_EVERY};
use crate::permission::location::{Found, Place, Position, Source, StandIn, System, Trouble};
use crate::permission::{Answer, Kind, Outcome, Permissions, Pressed, Remembered, RowState};
use crate::settings::profile::Context;
use crate::settings::window::{self, Loaded};
use crate::site_state::Seen;
use crate::strings::permission as words;

type Step = Result<(), String>;

/// What the engine's own source would tell, with the test position that it is armed with: no page
/// may be told it (LT2).
const ENGINES_OWN: &str = "-37.0675,-12.3111";

/// What the stand-in answers while it gives a position, and what a page is then told.
const STAND_IN: Position = Position {
    latitude: 60.1699,
    longitude: 24.9384,
    accuracy: 40.0,
};
const TOLD_STAND_IN: &str = "told:60.1699,24.9384,40";

/// What the place Tampere, Finland tells a page.
const TOLD_TAMPERE: &str = "told:61.4978,23.761,10000";

/// The page that asks once, 300 milliseconds after a press of the pointer on it, and writes what
/// it was told into its title.
const ASK_PAGE: &str = "<!doctype html><html><head><title>ready</title></head>\
    <body style=\"margin:0\"><div style=\"width:100vw;height:100vh\"></div><script>\
    function ask() { navigator.geolocation.getCurrentPosition(\
    function (p) { document.title = 'told:' + [p.coords.latitude, p.coords.longitude, \
    p.coords.accuracy].join(','); }, \
    function (e) { document.title = 'error:' + e.code; }); }\
    document.addEventListener('mousedown', function () { setTimeout(ask, 300); });\
    </script></body></html>";

/// The page that starts to watch the position 300 milliseconds after a press of the pointer on
/// it, and writes how many times it was told, and what, into its title.
const WATCH_PAGE: &str = "<!doctype html><html><head><title>ready</title></head>\
    <body style=\"margin:0\"><div style=\"width:100vw;height:100vh\"></div><script>\
    var count = 0; var started = false;\
    function say(what) { count++; document.title = count + ':' + what; }\
    function watch() { if (started) { return; } started = true;\
    navigator.geolocation.watchPosition(\
    function (p) { say('told:' + [p.coords.latitude, p.coords.longitude, p.coords.accuracy]\
    .join(',')); }, function (e) { say('error:' + e.code); }); }\
    document.addEventListener('mousedown', function () { setTimeout(watch, 300); });\
    </script></body></html>";

fn serve(listener: TcpListener) {
    for stream in listener.incoming().flatten() {
        thread::spawn(move || check_end::answer_and_end(stream, answer));
    }
}

fn answer(stream: &mut TcpStream) {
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
    let target = request_line.split_whitespace().nth(1).unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/");
    let (status, body) = match path {
        "/ask" => ("200 OK", ASK_PAGE),
        "/watch" => ("200 OK", WATCH_PAGE),
        _ => ("404 Not Found", ""),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// The second line of the question for the location with the system's service, in the words of
/// the system that this is.
fn system_line(system: System) -> &'static str {
    match system {
        System::Windows => words::Q_MORE_LOCATION_WINDOWS,
        System::Linux => words::Q_MORE_LOCATION_LINUX,
    }
}

/// The window, as far as the question for the location and the source go.
struct Window {
    engine: Engine,
    permissions: Permissions,
    held: Held,
    loaded: Loaded,
    outcomes: Vec<Outcome>,
    stand_in: Arc<StandIn>,
    system: System,
}

impl Window {
    fn pump(&mut self) -> Step {
        self.engine.spin();
        let new_document = self
            .engine
            .take_seen()
            .iter()
            .any(|seen| matches!(seen, Seen::NewDocument(_)));
        let asks = self.engine.take_permission_asks();
        let page = self.engine.page();
        if let Some(crashed) = page.crashed {
            return Err(format!("the page crashed: {crashed}"));
        }
        let address = page.url.filter(|url| url != "about:blank");
        let step = self.held.step_in(
            &mut self.permissions,
            address.as_deref(),
            new_document,
            asks,
            true,
        );
        self.outcomes.extend(step.outcomes);
        // What the window does with its pictures: they show the question, if one is open.
        self.permissions.seen(self.permissions.showing());
        self.permissions.keep(&mut self.loaded);
        Ok(())
    }

    fn title(&self) -> String {
        self.engine.page().title.unwrap_or_default()
    }

    /// Works until `done` is true, for at most a minute.
    fn until(&mut self, what: &str, done: impl Fn(&Window) -> bool) -> Step {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) {
            self.pump()?;
            if done(self) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err(format!(
            "gave up waiting for {what}: the title is {:?}, the outcomes {:?}, the stand-in was \
             asked {} times",
            self.title(),
            self.outcomes,
            self.stand_in.asked()
        ))
    }

    fn wait(&mut self, milliseconds: u64) -> Step {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(milliseconds) {
            self.pump()?;
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn load(&mut self, address: &str) -> Step {
        let before = self.engine.page().loads;
        self.outcomes.clear();
        self.engine
            .load(Url::parse(address).map_err(|error| error.to_string())?);
        self.until("the page to load", |w| w.engine.page().loads > before)?;
        // Let the first document of the new page be seen before anything is asked of it.
        self.wait(300)
    }

    /// A click on the page, as the window does it.
    fn click(&mut self) {
        self.permissions.click_elsewhere();
        self.engine
            .mouse_button(true, PageButton::Left, 100.0, 100.0);
        self.engine
            .mouse_button(false, PageButton::Left, 100.0, 100.0);
    }

    /// The person chose this place in Settings, as `App::apply_place` does it.
    fn choose_place(&mut self, place: Option<Place>) {
        self.permissions.set_place(place.as_ref().map(Place::shown));
        self.engine.set_place(place);
    }

    /// The person chose where the position comes from in Settings, as `App::apply_source` does
    /// it: the permission rules and the engine are told.
    fn choose_source(&mut self, source: Source) {
        self.permissions.set_source(source, Some(self.system));
        self.engine.set_source(source);
    }

    /// An answer is pressed, and what the page asked is given or refused, as the window does it.
    fn press(&mut self, answer: Answer) -> Result<Pressed, String> {
        let (pressed, closed) = self.permissions.press(answer);
        if let (Pressed::Answered(given), Some(closed)) = (pressed, closed) {
            self.held
                .answered(&mut self.permissions, &closed, Some(given));
            self.permissions.keep(&mut self.loaded);
        }
        if pressed == Pressed::Answered(answer) {
            Ok(pressed)
        } else {
            Err(format!("{answer:?} was pressed and came to {pressed:?}"))
        }
    }

    /// The question is closed without an answer (Escape), as the window does it.
    fn close_question(&mut self) -> Step {
        let Some(closed) = self.permissions.dismiss() else {
            return Err("there was no question to close".to_owned());
        };
        self.held.answered(&mut self.permissions, &closed, None);
        self.permissions.keep(&mut self.loaded);
        Ok(())
    }

    fn lines(&self) -> Vec<String> {
        self.permissions
            .question()
            .map(|question| question.lines)
            .unwrap_or_default()
    }

    /// Clicks, and waits for the question to appear.
    fn click_for_the_question(&mut self) -> Step {
        self.click();
        self.until("the question", |w| w.permissions.question().is_some())
    }

    /// Answers the question after the half second in which the answers that allow wait (rule
    /// PQ10).
    fn answer(&mut self, answer: Answer) -> Step {
        thread::sleep(Duration::from_millis(700));
        self.press(answer).map(|_| ())
    }

    fn row(&self) -> Option<RowState> {
        self.permissions
            .rows()
            .into_iter()
            .find(|row| row.kind == Kind::Location)
            .map(|row| row.state)
    }

    fn asked(&self) -> usize {
        self.stand_in.asked()
    }

    /// The title is `want` once the page has been told.
    fn page_told(&mut self, want: &str) -> Step {
        self.until(&format!("the page to be told {want:?}"), |w| {
            w.title() == want
        })
        .and_then(|()| self.engine_own_not_told())
    }

    /// No page was told the engine's own test position (LT2).
    fn engine_own_not_told(&self) -> Step {
        if self.title().contains(ENGINES_OWN) {
            Err(format!(
                "a page was told the position of the engine's own source: {:?}",
                self.title()
            ))
        } else {
            Ok(())
        }
    }

    /// Works for a while, and says that the title is still `want` and the stand-in was asked
    /// `asked` times: nothing was told, and nothing was asked.
    fn stays(&mut self, want: &str, asked: usize, why: &str) -> Step {
        self.wait(800)?;
        self.engine_own_not_told()?;
        if self.title() != want {
            return Err(format!(
                "{why}: the title was {want:?} and became {:?}",
                self.title()
            ));
        }
        if self.asked() != asked {
            return Err(format!(
                "{why}: the system's service was asked {} times, not {asked}",
                self.asked()
            ));
        }
        Ok(())
    }
}

fn check(what: &str, condition: bool) -> Step {
    if condition {
        Ok(())
    } else {
        Err(what.to_owned())
    }
}

/// Runs the whole test. It returns what each step showed, or the first step that did not show
/// what it should.
pub fn run() -> Result<Vec<String>, String> {
    let mut said = Vec::new();
    // On Windows the real service is asked once, from a thread of its own, as the engine asks
    // it: the runner has no location service that is on.
    if let Some(answer) = crate::engine::ask_the_real_service_once() {
        let found = answer.map_err(|error| format!("the call to the system failed: {error}"))?;
        said.push(match found {
            Found::Position(position) => format!(
                "the system's real service gave a position ({}, {})",
                position.latitude, position.longitude
            ),
            Found::Refused => "the system's real service refused this program".to_owned(),
            Found::Nothing => "the system's real service found no position".to_owned(),
        });
    }
    let Some(system) = System::this() else {
        said.push("this system has no location service to ask: nothing more to check".to_owned());
        return Ok(said);
    };

    let first = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("no port to listen on: {error}"))?;
    let port = first
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    // The same server answers on another address of the loopback range, which is another host,
    // so that another site asks.
    let other = TcpListener::bind(("127.0.0.2", port))
        .map_err(|error| format!("no port on 127.0.0.2: {error}"))?;
    thread::spawn(move || serve(first));
    thread::spawn(move || serve(other));
    let host_a = format!("http://127.0.0.1:{port}");
    let host_b = format!("http://127.0.0.2:{port}");

    let profile =
        tempfile::tempdir().map_err(|error| format!("no folder for a profile: {error}"))?;
    let engine = Engine::new(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse(&format!("{host_a}/ask")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.0)?;
    // The engine's own source answers with a test position if it is ever reached.
    engine.arm_the_engines_own_source();
    let stand_in = Arc::new(StandIn::answering(Found::Position(STAND_IN)));
    engine.set_system_service(stand_in.clone());
    let context: Context = window::context();
    let loaded = window::load(Some(profile.path()), None, &BTreeSet::new());
    let mut permissions = Permissions::new();
    permissions.start(&loaded.profile, &context);
    let mut w = Window {
        engine,
        permissions,
        held: Held::default(),
        loaded,
        outcomes: Vec::new(),
        stand_in: stand_in.clone(),
        system,
    };
    w.until("the first page", |w| w.engine.page().loads >= 1)?;
    w.wait(500)?;
    let tampere = Place::from_list("Tampere, Finland", 61.4978, 23.761);
    w.choose_place(Some(tampere));
    let place_line = "It will be told the place you chose: Tampere, Finland. You can change the place in \
         Settings.";
    let host_line = |host: &str| format!("{host} wants to know your location.");
    let a = format!("127.0.0.1:{port}");
    let b = format!("127.0.0.2:{port}");

    // 1. The usual value (LO2, LS3): the question names the place, "Always allow" gives the page
    // the place, and the system's service is not asked.
    w.click_for_the_question()?;
    check(
        "the question for the place is not the one of rule LQ1",
        w.lines() == [host_line(&a), place_line.to_owned()],
    )?;
    w.answer(Answer::Always)?;
    w.page_told(TOLD_TAMPERE)?;
    w.click();
    w.stays(TOLD_TAMPERE, 0, "with the place")?;
    check(
        "the engine's own source or the system was reached with the usual value",
        w.asked() == 0,
    )?;
    said.push("the place: the page is told the place; the system's service is not asked".into());

    // 1b. A page that watches with the usual value (LS3, LT2): told the place, and the system's
    // service is not asked for a watch either, then or later.
    w.load(&format!("{host_a}/watch"))?;
    w.click();
    w.until("the watch to be told the place", |w| {
        w.title() == format!("1:{TOLD_TAMPERE}")
    })?;
    check("the watch is not kept", w.engine.is_watching())?;
    w.stays(
        &format!("1:{TOLD_TAMPERE}"),
        0,
        "a page that watches with the place",
    )?;
    check(
        "the system's service was asked for a watch with the usual value",
        w.asked() == 0,
    )?;
    w.load(&format!("{host_a}/ask"))?;
    w.click();
    w.page_told(TOLD_TAMPERE)?;
    said.push(
        "the place: a page that watches is told the place; the system's service is not asked \
         for the watch"
            .into(),
    );

    // 2. The person chooses the system's service (LS1, LS3, LO5): nothing is asked of the system
    // because of that, a site that was allowed under the place is asked again, and the line says
    // who finds the position.
    w.choose_source(Source::System);
    w.stays(TOLD_TAMPERE, 0, "choosing the system's service")?;
    check(
        "the allowance for the place still shows as one",
        !matches!(w.row(), Some(RowState::Remembered(_))),
    )?;
    w.click_for_the_question()?;
    check(
        "the question with the system's service is not the line of rule LS2",
        w.lines() == [host_line(&a), system_line(system).to_owned()],
    )?;
    check(
        "the system's service was asked before the site was allowed under it",
        w.asked() == 0,
    )?;
    w.answer(Answer::Once)?;
    w.page_told(TOLD_STAND_IN)?;
    check(
        "the system's service was not asked once for one request",
        w.asked() == 1,
    )?;
    check(
        "no trouble is told after a position",
        w.engine.system_trouble().is_none(),
    )?;
    said.push(format!(
        "the system's service: asked again after the change, nothing was asked before the \
         answer; the page is told {TOLD_STAND_IN}, and not the place that is also set"
    ));

    // 3. A refusal and a service that finds nothing (LS4, LO4): the page is told that no position
    // is available although a place is set, and the window can say why.
    for (found, trouble) in [
        (Found::Refused, Trouble::Refused),
        (Found::Nothing, Trouble::Nothing),
    ] {
        stand_in.answer_with(found);
        let asked = w.asked();
        w.click();
        w.until("the page to be told that no position is available", |w| {
            w.title() == "error:2" && w.engine.system_trouble() == Some(trouble)
        })?;
        check(
            "the system was not asked once for the request",
            w.asked() == asked + 1,
        )?;
        check(
            "a second question was asked",
            w.permissions.question().is_none(),
        )?;
        w.engine_own_not_told()?;
    }
    said.push(
        "a refusal and a service that finds nothing: error 2, and the window can tell which".into(),
    );
    stand_in.answer_with(Found::Position(STAND_IN));
    w.click();
    w.until("the page to be told the position again", |w| {
        w.title() == TOLD_STAND_IN && w.engine.system_trouble().is_none()
    })?;

    // 4. The setting is changed back (LO5): what was allowed "this time" under the system is not
    // carried out, and the site is asked again; "Always allow" under the place is given.
    w.choose_source(Source::Place);
    let asked = w.asked();
    w.click_for_the_question()?;
    check(
        "the question after the change back is not the line of the place",
        w.lines() == [host_line(&a), place_line.to_owned()],
    )?;
    w.answer(Answer::Always)?;
    w.page_told(TOLD_TAMPERE)?;
    check(
        "the system was asked while the place was the source",
        w.asked() == asked,
    )?;
    said.push("changed back to the place: asked again with the line of the place".into());

    // 5. Another site, "Always allow" under the system, and what is kept (LO5).
    w.load(&format!("{host_b}/ask"))?;
    w.choose_source(Source::System);
    w.click_for_the_question()?;
    check(
        "the question of the other site is not the line of the system",
        w.lines() == [host_line(&b), system_line(system).to_owned()],
    )?;
    w.answer(Answer::Always)?;
    w.page_told(TOLD_STAND_IN)?;
    let kept: Vec<(String, Option<String>)> = w
        .loaded
        .profile
        .lists
        .answers
        .iter()
        .filter(|line| line.what == "Use your location")
        .map(|line| (line.host.clone(), line.source.clone()))
        .collect();
    check(
        &format!("the profile does not say which source each answer was given under: {kept:?}"),
        kept.contains(&(a, None)) && kept.contains(&(b.clone(), Some("system".to_owned()))),
    )?;
    // Back to the place: the allowance is not carried out, and is not deleted.
    w.choose_source(Source::Place);
    w.click_for_the_question()?;
    check(
        "the question after the change back is not the line of the place",
        w.lines() == [host_line(&b), place_line.to_owned()],
    )?;
    w.close_question()?;
    check(
        "the answer that was waiting was deleted when a question was closed",
        w.loaded
            .profile
            .lists
            .answers
            .iter()
            .any(|line| line.host == b && line.source.as_deref() == Some("system")),
    )?;
    // And holds again when the setting is changed back: a new document, no question.
    w.choose_source(Source::System);
    w.load(&format!("{host_b}/ask"))?;
    let asked = w.asked();
    w.click();
    w.page_told(TOLD_STAND_IN)?;
    check(
        "a second question was asked for an answer that holds again",
        w.permissions.question().is_none(),
    )?;
    check(
        "the system was not asked for the request",
        w.asked() == asked + 1,
    )?;
    check(
        "the row of the panel does not show the allowance that holds again",
        w.row() == Some(RowState::Remembered(Remembered::Always)),
    )?;
    said.push(
        "an answer holds for the source it was given under, is kept with it, and holds again \
         when the setting is changed back"
            .into(),
    );

    // 6. A page that watches under the system's service (LS3, LP3): told what the stand-in says
    // when it is on screen, and nothing more once the setting is changed back.
    w.load(&format!("{host_b}/watch"))?;
    check("a watch before the click", !w.engine.is_watching())?;
    w.click();
    w.until("the watch to be told", |w| {
        w.title() == format!("1:{TOLD_STAND_IN}")
    })?;
    check("the watch is not kept", w.engine.is_watching())?;
    w.choose_source(Source::Place);
    check(
        "a page was still watching after the setting was changed",
        !w.engine.is_watching(),
    )?;
    w.choose_place(Some(Place::from_list("Lima, Peru", -12.0464, -77.0428)));
    w.stays(
        &format!("1:{TOLD_STAND_IN}"),
        w.asked(),
        "a watch after the change",
    )?;
    said.push(
        "a page that watches is told what the service says, and nothing more after the change"
            .into(),
    );

    // 7. A new document has been told nothing yet (LS4).
    w.choose_source(Source::System);
    w.load(&format!("{host_a}/ask"))?;
    check(
        "a new document starts with trouble",
        w.engine.system_trouble().is_none(),
    )?;
    said.push("a new document starts with no trouble".into());

    // 7b. A page that watches under the system's service is left (LS3): another page is loaded
    // in the same tab. Servo keeps the old document in the tab's history and does not say that its
    // page has gone, so the window ends the watch itself; the system is then asked nothing more,
    // however long it is left.
    w.load(&format!("{host_b}/watch"))?;
    w.click();
    w.until("the watch to be told", |w| {
        w.title() == format!("1:{TOLD_STAND_IN}")
    })?;
    check("the watch is not kept", w.engine.is_watching())?;
    let asked = w.asked();
    w.load(&format!("{host_a}/ask"))?;
    check(
        "a page that was left still watches under the system's service",
        !w.engine.is_watching(),
    )?;
    let longer = u64::try_from(WATCH_EVERY.as_millis()).unwrap_or(15_000) + 2_000;
    w.wait(longer)?;
    check(
        &format!(
            "the system's service was asked {} times more for a page that was left",
            w.asked() - asked
        ),
        w.asked() == asked,
    )?;
    said.push(
        "a page that watches and is left: no watch is kept, and the system's service is not \
         asked again for it"
            .into(),
    );

    // 8. On Linux the engine's own source answers for the system (rule LS2: GeoClue, through the
    // window's delegate). GeoClue is not asked: the engine's test position stands in for it, so
    // that what the window does with an answer of the engine's own source is shown, and nothing
    // that could send anything is reached. The page is told the point, as with the stand-in.
    #[cfg(target_os = "linux")]
    {
        w.engine.use_this_systems_service();
        w.load(&format!("{host_b}/ask"))?;
        w.click();
        w.until("the page to be told the engine's own test position", |w| {
            w.title().starts_with(&format!("told:{ENGINES_OWN},"))
        })?;
        w.load(&format!("{host_b}/watch"))?;
        w.click();
        w.until("the watch to be told the engine's own test position", |w| {
            w.title().starts_with(&format!("1:told:{ENGINES_OWN},"))
        })?;
        w.load(&format!("{host_a}/ask"))?;
        check(
            "a page that was left still watches through the engine's own source",
            !w.engine.is_watching(),
        )?;
        said.push(
            "Linux: what the engine's own source answers is told to the page through the \
             window's delegate"
                .into(),
        );
    }
    Ok(said)
}
