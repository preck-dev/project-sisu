// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the place in Settings, in the window (`preck-shell --check-place`; issues
//! #373 and #374, tests LT2, LT3 and LT5 of `docs/design/location.md`, and rule LP3).
//!
//! The window starts a small server on the loopback address and loads a page from it that watches
//! the position (`watchPosition`) and writes everything it is told into its title. The window
//! allows every request for the location itself (the location is not offered to the person yet,
//! rule LQ4: the test is the person), and then does what a person does: opens Settings at the
//! place, in the tab of the page, opens the field of the place, types coordinates that are beyond
//! 90 and finds that they are refused and nothing is kept, leaves the field with Escape, opens it
//! again, types coordinates with four decimals and keeps them, finds that the place is shown and
//! kept as three decimals (the file of the profile has it too) and that the page, which is behind
//! Settings, has been told nothing. Then, with the list of towns that is in the build, it opens
//! the field again, types the beginning of a town's name, finds the town listed and nothing kept,
//! puts the arrow keys on it and picks it, finds that the town is kept in the same three places
//! and that the page has been told nothing still, and goes Back, which shows the page again, and
//! finds that it is now told the point of the town and nothing else. The whole run is held under
//! a trace of the program's network calls by the check that runs it (test LT2): from the first
//! key typed in the field until the page has its answer, nothing but the loopback server is
//! reached.
//!
//! This file is the plan and what each step must show; [`crate::check::Script`] runs it. Nothing
//! here knows Iced or the engine, so the tests of the plan run against a model, with no window.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread;

use crate::check::Action;
use crate::check_end;
use crate::commands::{Key, Shortcut};
use crate::settings::place as place_settings;
use crate::strings::location as words;

/// What the page's title says when it was told that no position is available: the first of its
/// answers (`1:1:`), and error 2 (position unavailable, rule LP5).
pub const TITLE_NO_PLACE: &str = "1:1:error:2";

/// What it says when it was told the place that the test chooses: the second of its answers, the
/// point as it is kept, 100 m (three decimals, rule LP4), and no height, direction or speed.
pub const TITLE_TOLD: &str = "1:2:told:61.498,23.761,100,null,null,null,null";

/// What is typed first, and refused: the latitude is beyond 90.
pub const TYPED_BEYOND: &str = "91, 0";

/// What is typed next, and kept as `61.498, 23.761`.
pub const TYPED: &str = "61.4978, 23.7610";

/// The place as it is kept (the table of section 5.4).
pub const KEPT: &str = "61.498, 23.761";

/// What is typed last: the name of a town, which the list finds by its beginning, and which is
/// only chosen when it is picked.
pub const TYPED_TOWN: &str = "Tampere";

/// The town as the list shows it, and as it is kept (rule LP2).
pub const KEPT_TOWN: &str = "Tampere, Finland";

/// What the title says when the page was told the town: the point that the list has for it, 10 km
/// (rule LP4), and no height, direction or speed. The point is the list's own, so that a new list
/// does not break the test.
pub fn title_told_town() -> String {
    let town = place_settings::town_of(KEPT_TOWN).expect("the list has the town");
    let position = town.position();
    format!(
        "1:2:told:{},{},{},null,null,null,null",
        position.latitude, position.longitude, position.accuracy
    )
}

/// How many times the window is drawn, after the place is kept, before the page is found to have
/// been told nothing: Settings is in front of it, and nothing may be told to it meanwhile.
pub const QUIET_REDRAWS: u64 = 90;

/// Where the server is.
#[derive(Clone, Debug)]
pub struct Server {
    pub page: String,
}

/// The page, which writes into its title the number of the answer and what it was told.
const PAGE: &str = "<!doctype html><html><head><title>ready</title></head><body><p>A page that \
    watches.</p><script>\
    var count = 0;\
    function text(c) { return [c.latitude, c.longitude, c.accuracy, c.altitude, \
    c.altitudeAccuracy, c.heading, c.speed].map(String).join(','); }\
    function say(what) { count++; document.title = '1:' + count + ':' + what; }\
    navigator.geolocation.watchPosition(\
    function (p) { say('told:' + text(p.coords)); }, \
    function (e) { say('error:' + e.code); });\
    </script></body></html>";

/// Starts the server, on a port the system chooses on the loopback address. It lives as long as
/// the program does.
pub fn serve() -> std::io::Result<Server> {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    let port = listener.local_addr()?.port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || check_end::answer_and_end(stream, answer));
        }
    });
    Ok(Server {
        page: format!("http://127.0.0.1:{port}/watch"),
    })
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
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    if path == "/watch" {
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
            PAGE.len()
        );
    } else {
        let _ = write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    }
    let _ = stream.flush();
}

/// What the window says of the page and of Settings.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Facts {
    /// The title that the page of the web in the tab has, which is what it was last told.
    pub title: Option<String>,
    /// The tab shows the page of the web, and Settings is not in front of it.
    pub page_shown: bool,
    /// The tab shows Settings.
    pub settings_shown: bool,
    /// The keyboard is on the place.
    pub on_place: bool,
    /// The field of the place is open, with this text in it.
    pub field_open: bool,
    pub field_text: String,
    /// The line under the field.
    pub field_line: Option<String>,
    /// The towns that the field lists, as the list shows them, and the one that the arrow keys
    /// are on.
    pub field_matches: Vec<String>,
    pub field_chosen: Option<usize>,
    /// Whether the keyboard leads, so that the ring is drawn (issue #730).
    pub by_keyboard: bool,
    /// The place that the profile holds, as it is kept, and the same as the file of the profile
    /// has it.
    pub kept: Option<String>,
    pub in_file: Option<String>,
    /// The place that the engine was given: its name.
    pub told_to_engine: Option<String>,
}

/// What a step must find.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Expect {
    /// The page is shown, with no place chosen: it was told that no position is available.
    PageToldNothing,
    /// Settings are shown in the tab of the page, with the keyboard on the place, nothing kept,
    /// and the page still told nothing.
    AtPlace,
    /// The field is open and empty.
    FieldOpen,
    /// The field holds this text.
    Typed(&'static str),
    /// What was typed is still in the field, with this line under it, and nothing was kept, in the
    /// profile, in its file or in the engine.
    Refused(&'static str),
    /// The field is closed, and nothing was kept.
    Left,
    /// The place was kept as it is shown, in the profile, in its file and in the engine, with
    /// Settings still in front, and the page was told nothing for as long as the window was drawn
    /// [`QUIET_REDRAWS`] times.
    KeptWhileBehind(&'static str),
    /// The field holds what was typed, and lists exactly this town, with the arrow keys on none
    /// of them; the place kept before is still the one that is kept: a name that is typed and
    /// not picked chooses nothing.
    Listed(&'static str),
    /// As `Listed`, with no ring after a press of the mouse.
    ListedByPointer(&'static str),
    /// The arrow keys are on this town, which is the only one listed, and the place kept before
    /// is still the one that is kept.
    OnTown(&'static str),
    /// The page is shown again, and it was told the point of the town of the list.
    PageToldTown,
}

/// One step: what is done, and what the window must then show.
#[derive(Clone, Debug)]
pub struct Step {
    pub ask: Option<Action>,
    pub expect: Expect,
    /// What the report says when it worked.
    pub said: &'static str,
}

fn key(alt: bool, key: Key) -> Option<Action> {
    Some(Action::Key(Shortcut {
        ctrl: false,
        alt,
        shift: false,
        key,
    }))
}

fn step(ask: Option<Action>, expect: Expect, said: &'static str) -> Step {
    Step { ask, expect, said }
}

/// The steps.
pub fn plan() -> Vec<Step> {
    vec![
        step(
            None,
            Expect::PageToldNothing,
            "with no place chosen, the page that watches was told that no position is available",
        ),
        step(
            Some(Action::OpenSettingsAtPlace),
            Expect::AtPlace,
            "Settings opened at the place, in the tab of the page, with the keyboard on it",
        ),
        step(
            key(false, Key::Enter),
            Expect::FieldOpen,
            "Enter on the place opened the field",
        ),
        step(
            Some(Action::TypeText(TYPED_BEYOND.to_owned())),
            Expect::Typed(TYPED_BEYOND),
            "the latitude was typed beyond 90",
        ),
        step(
            key(false, Key::Enter),
            Expect::Refused(words::PLACE_BEYOND),
            "Enter refused it with the line that says where the numbers lie, and kept nothing",
        ),
        step(
            key(false, Key::Escape),
            Expect::Left,
            "Escape left the field, and nothing was kept",
        ),
        step(
            key(false, Key::Enter),
            Expect::FieldOpen,
            "Enter opened the field again, empty",
        ),
        step(
            Some(Action::TypeText(TYPED.to_owned())),
            Expect::Typed(TYPED),
            "coordinates with four decimals were typed",
        ),
        step(
            key(false, Key::Enter),
            Expect::KeptWhileBehind(KEPT),
            "Enter kept the place as three decimals, in the profile, in its file and in the engine, and \
             the page behind Settings was told nothing meanwhile",
        ),
        step(
            key(false, Key::Enter),
            Expect::FieldOpen,
            "Enter opened the field again, empty, with a place already kept",
        ),
        step(
            Some(Action::TypeText(TYPED_TOWN.to_owned())),
            Expect::Listed(KEPT_TOWN),
            "the beginning of a town's name was typed: the list found the town, and what was typed \
             chose nothing",
        ),
        step(
            Some(Action::Pointer),
            Expect::ListedByPointer(KEPT_TOWN),
            "a press of the mouse took the ring away",
        ),
        step(
            Some(Action::SettingsDown),
            Expect::OnTown(KEPT_TOWN),
            "Down put the arrow keys on the town, with the ring, and nothing was kept",
        ),
        step(
            key(false, Key::Enter),
            Expect::KeptWhileBehind(KEPT_TOWN),
            "Enter picked the town: it was kept as the list shows it, in the profile, in its file \
             and in the engine, and the page behind Settings was told nothing meanwhile",
        ),
        step(
            key(true, Key::Left),
            Expect::PageToldTown,
            "Back showed the page again, and it was told the point of the town, 10 km, and nothing \
             else",
        ),
    ]
}

/// What the window said, for a message that says why a step never came true.
pub fn found(facts: &Facts) -> String {
    format!(
        "title {:?}, the page is shown: {}, Settings are shown: {}, the keyboard is on the place: \
         {}, the field is open: {} with {:?} and the line {:?}, listing {:?} with the arrow keys \
         on {:?}, the profile holds {:?}, its file {:?}, the engine was given {:?}",
        facts.title,
        facts.page_shown,
        facts.settings_shown,
        facts.on_place,
        facts.field_open,
        facts.field_text,
        facts.field_line,
        facts.field_matches,
        facts.field_chosen,
        facts.kept,
        facts.in_file,
        facts.told_to_engine
    )
}

/// Whether the window shows what `step` must show. `waited` is how many times the window has been
/// drawn since the step was asked.
pub fn holds(step: &Step, facts: &Facts, waited: u64) -> bool {
    let nothing_kept =
        facts.kept.is_none() && facts.in_file.is_none() && facts.told_to_engine.is_none();
    let told_nothing = facts.title.as_deref() == Some(TITLE_NO_PLACE);
    match step.expect {
        Expect::PageToldNothing => {
            facts.page_shown && !facts.settings_shown && told_nothing && nothing_kept
        },
        Expect::AtPlace => {
            facts.settings_shown &&
                facts.on_place &&
                !facts.field_open &&
                told_nothing &&
                nothing_kept
        },
        Expect::FieldOpen => {
            facts.settings_shown &&
                facts.on_place &&
                facts.field_open &&
                facts.field_text.is_empty()
        },
        Expect::Typed(text) => facts.field_open && facts.field_text == text,
        Expect::Refused(line) => {
            facts.field_open &&
                facts.field_line.as_deref() == Some(line) &&
                !facts.field_text.is_empty() &&
                nothing_kept
        },
        Expect::Left => facts.settings_shown && !facts.field_open && nothing_kept,
        Expect::KeptWhileBehind(place) => {
            facts.settings_shown &&
                !facts.field_open &&
                facts.kept.as_deref() == Some(place) &&
                facts.in_file.as_deref() == Some(place) &&
                facts.told_to_engine.as_deref() == Some(place) &&
                told_nothing &&
                waited >= QUIET_REDRAWS
        },
        Expect::PageToldTown => {
            facts.page_shown &&
                !facts.settings_shown &&
                facts.title.as_deref() == Some(title_told_town().as_str()) &&
                facts.kept.as_deref() == Some(KEPT_TOWN)
        },
        Expect::Listed(town) => {
            facts.field_open &&
                facts.field_text == TYPED_TOWN &&
                facts.field_matches == [town] &&
                facts.field_chosen.is_none() &&
                facts.field_line.is_none() &&
                still_kept_before(facts)
        },
        Expect::ListedByPointer(town) => {
            !facts.by_keyboard && facts.field_matches == [town] && still_kept_before(facts)
        },
        Expect::OnTown(town) => {
            facts.by_keyboard &&
                facts.field_open &&
                facts.field_matches == [town] &&
                facts.field_chosen == Some(0) &&
                still_kept_before(facts)
        },
    }
}

/// What was kept before the town was typed is still what is kept, in the profile, in its file and
/// in the engine, and the page behind Settings has been told nothing since.
fn still_kept_before(facts: &Facts) -> bool {
    facts.settings_shown &&
        facts.kept.as_deref() == Some(KEPT) &&
        facts.in_file.as_deref() == Some(KEPT) &&
        facts.told_to_engine.as_deref() == Some(KEPT) &&
        facts.title.as_deref() == Some(TITLE_NO_PLACE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_place() -> Facts {
        Facts {
            title: Some(TITLE_NO_PLACE.to_owned()),
            page_shown: false,
            settings_shown: true,
            on_place: true,
            ..Facts::default()
        }
    }

    #[test]
    fn the_plan_goes_from_a_page_told_nothing_to_a_page_told_the_town() {
        let plan = plan();
        assert_eq!(plan.len(), 15);
        assert_eq!(plan[0].expect, Expect::PageToldNothing);
        assert_eq!(plan[plan.len() - 1].expect, Expect::PageToldTown);
        // It asks to open Settings at the place, to type three times (coordinates beyond 90,
        // coordinates, the beginning of a town's name) and to go Back.
        assert!(matches!(plan[1].ask, Some(Action::OpenSettingsAtPlace)));
        assert_eq!(
            plan.iter()
                .filter(|step| matches!(step.ask, Some(Action::TypeText(_))))
                .count(),
            3
        );
        // The town is typed and listed, then picked with the arrow key and Enter, not by typing
        // all of it.
        assert_eq!(plan[10].expect, Expect::Listed(KEPT_TOWN));
        assert!(matches!(plan[11].ask, Some(Action::Pointer)));
        assert!(matches!(plan[12].ask, Some(Action::SettingsDown)));
        assert_eq!(plan[12].expect, Expect::OnTown(KEPT_TOWN));
        assert_eq!(plan[13].expect, Expect::KeptWhileBehind(KEPT_TOWN));
        assert!(matches!(
            plan[plan.len() - 1].ask,
            Some(Action::Key(Shortcut {
                alt: true,
                key: Key::Left,
                ..
            }))
        ));
    }

    #[test]
    fn what_is_typed_is_what_the_table_says_it_is() {
        use crate::settings::place::{Refusal, read};
        assert_eq!(read(TYPED_BEYOND).unwrap_err(), Refusal::LatitudeBeyond);
        assert_eq!(read(TYPED).unwrap().text(), KEPT);
        assert_eq!(read(TYPED).unwrap().place().accuracy(), 100.0);
        assert!(TITLE_TOLD.contains("61.498,23.761,100,null,null,null,null"));
        // The name of the town is not coordinates, and is the beginning of one name only; the
        // title that its page is told holds 10 km and the point of the list.
        assert_eq!(read(TYPED_TOWN).unwrap_err(), Refusal::NotCoordinates);
        let found = crate::settings::towns::list().find(TYPED_TOWN, 8);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].shown(), KEPT_TOWN);
        let title = title_told_town();
        assert!(title.starts_with("1:2:told:61."), "{title}");
        assert!(title.ends_with(",10000,null,null,null,null"), "{title}");
    }

    #[test]
    fn a_step_holds_only_when_the_window_shows_what_it_says() {
        let steps = plan();
        // At the start: the page is shown and told nothing, and nothing is kept.
        let start = Facts {
            title: Some(TITLE_NO_PLACE.to_owned()),
            page_shown: true,
            ..Facts::default()
        };
        assert!(holds(&steps[0], &start, 0));
        assert!(!holds(&steps[0], &Facts::default(), 0));
        assert!(!holds(
            &steps[0],
            &Facts {
                settings_shown: true,
                ..start
            },
            0
        ));
        // Settings at the place: the keyboard is on it.
        assert!(holds(&steps[1], &at_place(), 0));
        assert!(!holds(
            &steps[1],
            &Facts {
                on_place: false,
                ..at_place()
            },
            0
        ));
        // A page that was told something while Settings was in front fails the step.
        let told = Facts {
            title: Some(TITLE_TOLD.to_owned()),
            ..at_place()
        };
        assert!(!holds(&steps[1], &told, 0));
        // The refusal keeps what was typed and the line, and nothing is kept anywhere.
        let refused = Facts {
            field_open: true,
            field_text: TYPED_BEYOND.to_owned(),
            field_line: Some(words::PLACE_BEYOND.to_owned()),
            ..at_place()
        };
        assert!(holds(&steps[4], &refused, 0));
        assert!(!holds(
            &steps[4],
            &Facts {
                field_line: None,
                ..refused.clone()
            },
            0
        ));
        assert!(!holds(
            &steps[4],
            &Facts {
                kept: Some(KEPT.to_owned()),
                ..refused
            },
            0
        ));
    }

    #[test]
    fn the_place_kept_is_not_found_to_be_kept_until_the_page_was_quiet_long_enough() {
        let steps = plan();
        let kept = Facts {
            kept: Some(KEPT.to_owned()),
            in_file: Some(KEPT.to_owned()),
            told_to_engine: Some(KEPT.to_owned()),
            ..at_place()
        };
        assert!(!holds(&steps[8], &kept, QUIET_REDRAWS - 1));
        assert!(holds(&steps[8], &kept, QUIET_REDRAWS));
        // Told something meanwhile, or not written to the file, or not given to the engine.
        for broken in [
            Facts {
                title: Some(TITLE_TOLD.to_owned()),
                ..kept.clone()
            },
            Facts {
                in_file: None,
                ..kept.clone()
            },
            Facts {
                told_to_engine: None,
                ..kept.clone()
            },
            Facts {
                kept: Some("61.4978, 23.7610".to_owned()),
                ..kept
            },
        ] {
            assert!(!holds(&steps[8], &broken, QUIET_REDRAWS), "{broken:?}");
        }
        // The town is typed and listed, and nothing is changed by that; Down puts the arrow keys
        // on it; Enter picks it.
        let typed = Facts {
            field_open: true,
            field_text: TYPED_TOWN.to_owned(),
            field_matches: vec![KEPT_TOWN.to_owned()],
            ..Facts {
                kept: Some(KEPT.to_owned()),
                in_file: Some(KEPT.to_owned()),
                told_to_engine: Some(KEPT.to_owned()),
                ..at_place()
            }
        };
        assert!(holds(&steps[10], &typed, 0));
        assert!(!holds(&steps[12], &typed, 0));
        let on_town = Facts {
            field_chosen: Some(0),
            by_keyboard: true,
            ..typed.clone()
        };
        // Step 11 is the press of the mouse, after which there is no ring.
        assert!(holds(&steps[11], &typed, 0));
        assert!(!holds(&steps[11], &on_town, 0));
        let no_ring = Facts {
            by_keyboard: false,
            ..on_town.clone()
        };
        assert!(!holds(&steps[12], &no_ring, 0));
        assert!(holds(&steps[12], &on_town, 0));
        assert!(!holds(&steps[10], &on_town, 0));
        // More than the town listed, a line under the field, or the place already changed fails.
        for broken in [
            Facts {
                field_matches: vec![KEPT_TOWN.to_owned(), "Tampere, Other".to_owned()],
                ..typed.clone()
            },
            Facts {
                field_line: Some(words::PLACE_NONE_FOUND.to_owned()),
                ..typed.clone()
            },
            Facts {
                kept: Some(KEPT_TOWN.to_owned()),
                ..typed.clone()
            },
            Facts {
                told_to_engine: None,
                ..typed
            },
        ] {
            assert!(!holds(&steps[10], &broken, 0), "{broken:?}");
        }
        // The town is kept, in the profile, in the file and in the engine, and the page behind
        // Settings is told nothing meanwhile.
        let town_kept = Facts {
            kept: Some(KEPT_TOWN.to_owned()),
            in_file: Some(KEPT_TOWN.to_owned()),
            told_to_engine: Some(KEPT_TOWN.to_owned()),
            ..at_place()
        };
        assert!(!holds(&steps[13], &town_kept, QUIET_REDRAWS - 1));
        assert!(holds(&steps[13], &town_kept, QUIET_REDRAWS));
        // Back: the page is shown again and told the point of the town.
        let back = Facts {
            title: Some(title_told_town()),
            page_shown: true,
            settings_shown: false,
            ..town_kept
        };
        assert!(holds(&steps[14], &back, 0));
        assert!(!holds(
            &steps[14],
            &Facts {
                settings_shown: true,
                ..back.clone()
            },
            0
        ));
        // Told the coordinates that were kept before, or nothing, is not told the town.
        for wrong in [TITLE_TOLD, TITLE_NO_PLACE] {
            assert!(!holds(
                &steps[14],
                &Facts {
                    title: Some(wrong.to_owned()),
                    ..back.clone()
                },
                0
            ));
        }
    }

    #[test]
    fn the_server_sends_the_page_that_watches_and_nothing_else() {
        use std::io::Read;
        let server = serve().expect("a server");
        let address = server.page.trim_start_matches("http://");
        let (host, path) = address.split_once('/').expect("a path");
        for (path, wanted) in [(format!("/{path}"), "200 OK"), ("/other".to_owned(), "404")] {
            let mut stream = TcpStream::connect(host).expect("a connection");
            write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").expect("a request");
            let mut text = String::new();
            stream.read_to_string(&mut text).expect("an answer");
            assert!(
                text.starts_with(&format!("HTTP/1.1 {wanted}")),
                "{path}: {text}"
            );
            if wanted == "200 OK" {
                assert!(text.contains("watchPosition"));
            }
        }
    }
}
