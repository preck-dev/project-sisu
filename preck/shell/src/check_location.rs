// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the location (`preck-shell --check-location`; issue #372, tests LT2, LT3 and
//! LT5 of `docs/design/location.md`, as far as the window has them: there is no Settings row for
//! the place yet, so the test sets the place on the engine, as the window will when it reads its
//! setting).
//!
//! The engine runs with no window. A small server on the loopback address (`127.0.0.1`, a port
//! the system chooses) serves three pages: one asks for the position once and writes what it
//! was told into its title, one watches and writes every answer into its title, and one is a
//! page to bring to the front. The test allows every request for the location itself
//! (`PermissionAsk::allow`: the location is not offered to the person yet, rule LQ4). It checks:
//!
//! * with no place, the page is told that no position is available (LP5);
//! * with a town from the list, and with typed coordinates, the page is told the point and its
//!   accuracy, as sections 5.3 and 5.4 say, and no height, direction or speed (LP3, LP4);
//! * the engine's own source is never reached (LO3): its test position is switched on, so that
//!   a page that was told it would have the figures `-37.0675, -12.3111`;
//! * a page that watches is told as section 5.5 says: when it starts, not when its tab goes
//!   behind and returns, not while it is behind or has a page of the window in front of it, and
//!   when it is on screen after the place changed or was removed (LP3);
//! * the only thing that asked the server for anything is the page and its address: no other
//!   host is reached by this program from the test (on Linux the step of the automated checks
//!   runs it under `strace -e trace=network`, and reads every connection and every address
//!   that it made, LT2).
//!
//! The engine starts once in a process, so this is one run.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use url::Url;

use crate::check_end;
use crate::engine::Engine;
use crate::permission::Feature;
use crate::permission::location::Place;

/// What the pages of the server say: the number of the load, then what the page was told.
const COMMON: &str = "var n = location.search.slice(1);\
    function text(c) { return [c.latitude, c.longitude, c.accuracy, c.altitude, \
    c.altitudeAccuracy, c.heading, c.speed].map(String).join(','); }";

/// A page that asks once (`/ask?N`). Its title is `N:told:` and the figures, or `N:error:` and
/// the code of the error (2 is "position unavailable").
fn ask_page() -> String {
    format!(
        "<!doctype html><html><head><title>ready</title></head><body><script>{COMMON}\
         navigator.geolocation.getCurrentPosition(\
         function (p) {{ document.title = n + ':told:' + text(p.coords); }}, \
         function (e) {{ document.title = n + ':error:' + e.code; }});\
         </script></body></html>"
    )
}

/// A page that watches (`/watch?N`). Its title is `N:C:` and what it was told the C-th time.
fn watch_page() -> String {
    format!(
        "<!doctype html><html><head><title>ready</title></head><body><script>{COMMON}\
         var count = 0;\
         function say(what) {{ count++; document.title = n + ':' + count + ':' + what; }}\
         navigator.geolocation.watchPosition(\
         function (p) {{ say('told:' + text(p.coords)); }}, \
         function (e) {{ say('error:' + e.code); }});\
         </script></body></html>"
    )
}

/// A page with nothing on it, to bring to the front (`/other`).
const OTHER_PAGE: &str = "<!doctype html><html><head><title>other</title></head><body>\
                          <p>Another tab.</p></body></html>";

/// The paths that the server answers. Anything else is a 404, and the test fails on a path that
/// is not here (the engine may ask for the icon).
const PATHS: [&str; 4] = ["/ask", "/watch", "/other", "/favicon.ico"];

fn serve(listener: TcpListener, requests: Arc<Mutex<Vec<String>>>) {
    for stream in listener.incoming().flatten() {
        let requests = requests.clone();
        thread::spawn(move || {
            check_end::answer_and_end(stream, |stream| answer(stream, &requests))
        });
    }
}

fn answer(stream: &mut TcpStream, requests: &Mutex<Vec<String>>) {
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
    let path = target.split('?').next().unwrap_or("/").to_owned();
    if let Ok(mut requests) = requests.lock() {
        requests.push(path.clone());
    }
    let (status, body) = match path.as_str() {
        "/ask" => ("200 OK", ask_page()),
        "/watch" => ("200 OK", watch_page()),
        "/other" => ("200 OK", OTHER_PAGE.to_owned()),
        _ => ("404 Not Found", String::new()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// The run: the engine, the server's address, and what has been said.
struct Run {
    engine: Engine,
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
    /// The number of the next load, so that a title is never one that an earlier page wrote.
    loads: u32,
    said: Vec<String>,
}

type Step = Result<(), String>;

impl Run {
    /// Lets the engine work for this long, and allows every request for the location (the
    /// window does not offer the location to the person yet, LQ4; the test is the person).
    fn pump(&self, how_long: Duration) {
        let started = Instant::now();
        while started.elapsed() < how_long {
            self.work();
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn work(&self) {
        self.engine.spin();
        for index in 0..self.engine.tab_count() {
            for ask in self.engine.take_permission_asks_of(index) {
                if ask.feature() == Some(Feature::Geolocation) {
                    ask.allow();
                } else {
                    ask.deny();
                }
            }
        }
    }

    fn title(&self, tab: usize) -> String {
        self.engine
            .page_of(tab)
            .and_then(|page| page.title)
            .unwrap_or_default()
    }

    /// Waits until the title of the tab is `want`.
    fn until(&self, tab: usize, want: &str) -> Step {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) {
            self.work();
            if let Some(page) = self.engine.page_of(tab) &&
                let Some(reason) = page.crashed
            {
                return Err(format!("the page crashed: {reason}"));
            }
            if self.title(tab) == want {
                return Ok(());
            }
            if self.title(tab).contains(ENGINES_OWN) {
                return Err(format!(
                    "the engine's own source answered: {:?}",
                    self.title(tab)
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err(format!(
            "waited for the title {want:?} and it was {:?}",
            self.title(tab)
        ))
    }

    /// Lets the engine work for a while and says that the title is still `want`: nothing was
    /// told in the meantime.
    fn stays(&self, tab: usize, want: &str, why: &str) -> Step {
        self.pump(Duration::from_millis(800));
        let now = self.title(tab);
        if now.contains(ENGINES_OWN) {
            return Err(format!("the engine's own source answered: {now:?}"));
        }
        if now == want {
            Ok(())
        } else {
            Err(format!(
                "{why}: the title was {want:?} and became {now:?}, so the page was told something"
            ))
        }
    }

    /// Loads a page of the server into the shown tab, with a number of its own.
    fn load(&mut self, path: &str) -> Result<u32, String> {
        self.loads += 1;
        let url = Url::parse(&format!("{}{path}?{}", self.base, self.loads))
            .map_err(|error| error.to_string())?;
        self.engine.load(url);
        Ok(self.loads)
    }

    fn say(&mut self, line: impl Into<String>) {
        self.said.push(line.into());
    }

    /// One page that asks once, with this place: what it is told.
    fn asked_with(&mut self, place: Option<Place>, wanted: &str) -> Step {
        self.engine.set_place(place);
        let number = self.load("/ask")?;
        self.until(0, &format!("{number}:{wanted}"))
    }
}

/// The figures that the engine's own source gives with its test position switched on, which no
/// page may be told (LO3).
const ENGINES_OWN: &str = "-37.0675,-12.3111";

/// Runs the whole test. It returns what each step showed, or the first step that did not show
/// what it should.
pub fn run() -> Result<Vec<String>, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("no port to listen on: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let served = requests.clone();
    thread::spawn(move || serve(listener, served));
    let base = format!("http://127.0.0.1:{port}");

    let engine = Engine::new(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse(&format!("{base}/other")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.0)?;
    // The engine's own source, if it were reached, would answer with this position: a page that
    // was told it fails the test (LO3, LT2).
    engine.arm_the_engines_own_source();
    let mut run = Run {
        engine,
        base,
        requests,
        loads: 0,
        said: Vec::new(),
    };
    run.until(0, "other")?;

    // ---------- LP5 and sections 5.3 and 5.4: what a page that asks once is told ----------

    run.asked_with(None, "error:2")
        .map_err(|error| format!("with no place: {error}"))?;
    run.say("with no place, a page that is allowed is told that no position is available");

    let tampere = Place::from_list("Tampere, Finland", 61.4978, 23.761);
    run.asked_with(
        Some(tampere.clone()),
        "told:61.4978,23.761,10000,null,null,null,null",
    )
    .map_err(|error| format!("with a town from the list: {error}"))?;
    run.say("a town: latitude 61.4978, longitude 23.761, accurate to 10000 m, nothing else");

    for (typed, expected) in [
        (
            Place::typed("61.498, 23.761", 61.498, 23.761, 3),
            "told:61.498,23.761,100,null,null,null,null",
        ),
        (
            Place::typed("61.50, 23.76", 61.5, 23.76, 2),
            "told:61.5,23.76,788,null,null,null,null",
        ),
        (
            Place::typed("-33.9, 18.42", -33.9, 18.42, 1),
            "told:-33.9,18.42,7872,null,null,null,null",
        ),
        (
            Place::typed("61, 24", 61.0, 24.0, 0),
            "told:61,24,78716,null,null,null,null",
        ),
        (
            // A negative zero is told as 0 (section 5.4).
            Place::typed("0.000, 0", -0.0, 0.0, 0),
            "told:0,0,78716,null,null,null,null",
        ),
    ] {
        let name = typed.name().to_owned();
        run.asked_with(Some(typed), expected)
            .map_err(|error| format!("with the coordinates {name}: {error}"))?;
        run.say(format!("coordinates {name}: {expected}"));
    }

    // ---------- LP3 and section 5.5: a page that watches ----------

    run.engine.set_place(Some(tampere.clone()));
    let number = run.load("/watch")?;
    let told_tampere = format!("{number}:1:told:61.4978,23.761,10000,null,null,null,null");
    // 1. A page starts to watch. The place is Tampere, Finland.
    run.until(0, &told_tampere)
        .map_err(|error| format!("watch, step 1: {error}"))?;
    run.say("watch 1: told when it starts");
    // The page of the second tab is the one to bring to the front.
    let other = run
        .engine
        .open_tab(Url::parse(&format!("{}/other", run.base)).map_err(|error| error.to_string())?);
    run.pump(Duration::from_millis(500));

    // 2. Its tab goes behind and comes to the front again: nothing.
    run.engine.select_tab(other);
    run.pump(Duration::from_millis(300));
    run.engine.select_tab(0);
    run.stays(0, &told_tampere, "watch, step 2")?;
    run.say("watch 2: a tab that goes behind and comes back is told nothing");

    // 3. The person changes the place to Lima while the tab is behind: nothing.
    run.engine.select_tab(other);
    run.engine
        .set_place(Some(Place::from_list("Lima, Peru", -12.0464, -77.0428)));
    run.stays(0, &told_tampere, "watch, step 3")?;
    run.say("watch 3: a place changed while the tab is behind tells it nothing");
    // 4. The tab comes to the front.
    run.engine.select_tab(0);
    let told_lima = format!("{number}:2:told:-12.0464,-77.0428,10000,null,null,null,null");
    run.until(0, &told_lima)
        .map_err(|error| format!("watch, step 4: {error}"))?;
    run.say("watch 4: told the new place when the tab is in front");
    // 5. It comes to the front once more: nothing.
    run.engine.select_tab(other);
    run.pump(Duration::from_millis(300));
    run.engine.select_tab(0);
    run.stays(0, &told_lima, "watch, step 5")?;
    run.say("watch 5: nothing again when nothing changed");
    // 6. The person removes the place while the page is on screen.
    run.engine.set_place(None);
    let told_none = format!("{number}:3:error:2");
    run.until(0, &told_none)
        .map_err(|error| format!("watch, step 6: {error}"))?;
    run.say("watch 6: a place removed while on screen: no position is available");
    // 7. Nothing changes, and the tab comes to the front once more: nothing.
    run.engine.select_tab(other);
    run.pump(Duration::from_millis(300));
    run.engine.select_tab(0);
    run.stays(0, &told_none, "watch, step 7")?;
    run.say("watch 7: nothing again");
    // 8. The person chooses Tampere again, and the page is on screen.
    run.engine.set_place(Some(tampere));
    let told_again = format!("{number}:4:told:61.4978,23.761,10000,null,null,null,null");
    run.until(0, &told_again)
        .map_err(|error| format!("watch, step 8: {error}"))?;
    run.say("watch 8: told when the place is chosen again");

    // The page of the window in front of the page, as Settings is (LP3): nothing is told while
    // it is there, and what was missed when it goes.
    run.engine.set_covered_of(0, true);
    run.engine
        .set_place(Some(Place::from_list("Lima, Peru", -12.0464, -77.0428)));
    run.stays(0, &told_again, "a page of the window in front")?;
    run.engine.set_covered_of(0, false);
    let told_last = format!("{number}:5:told:-12.0464,-77.0428,10000,null,null,null,null");
    run.until(0, &told_last)
        .map_err(|error| format!("after the page of the window went: {error}"))?;
    run.say("a page of the window in front: nothing told until it is gone");

    // A minimised window has no page on screen (issue #990).
    run.engine.set_minimised(true);
    run.engine
        .set_place(Some(Place::from_list("Tampere, Finland", 61.4978, 23.761)));
    run.stays(0, &told_last, "a minimised window")?;
    run.engine.set_minimised(false);
    let told_back = format!("{number}:6:told:61.4978,23.761,10000,null,null,null,null");
    run.until(0, &told_back)
        .map_err(|error| format!("after the window came back: {error}"))?;
    run.say("a minimised window: nothing told until it comes back");

    // ---------- LO3 and LT2: the engine's own source was not reached, and nothing else was ----------

    // Every title above was exact, so no page was told the engine's own figures (-37.0675,
    // -12.3111), which its source would have given under the switched-on test position.
    let requests = run
        .requests
        .lock()
        .map_err(|_| "the server's list is broken".to_owned())?
        .clone();
    if let Some(strange) = requests.iter().find(|path| !PATHS.contains(&path.as_str())) {
        return Err(format!(
            "the server was asked for {strange:?}, which no page of the test has"
        ));
    }
    run.say(format!(
        "the engine's own source answered nobody; the server was asked {} times, for the pages of the test only",
        requests.len()
    ));
    Ok(run.said)
}
