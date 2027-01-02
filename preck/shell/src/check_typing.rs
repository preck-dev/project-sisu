// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of typing in the address field (`preck-shell --check-typing`, test T1 of
//! `docs/design/ux/address-field.md`): two pages of the program's own are open in tabs and a
//! third is kept as a bookmark, and the texts below are typed into the field one character at a
//! time, by the message that a key press sends. The run is put under `strace` by the automated
//! checks, which is the proof that typing sends nothing: no request, no name lookup and no
//! connection made in advance.
//!
//! This file holds the steps and what each must find. It knows nothing of Iced or Servo.

use crate::check::Action;
use crate::commands::{Key, Shortcut};

/// The bookmark that the run starts with. Its host has no page to fetch: a row for it must not
/// make the window try.
pub const BOOKMARK: (&str, &str) = ("A tab kept", "https://kept.example.org/page");

/// What the window says of the field and of the panel under it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Facts {
    pub field: String,
    /// The number of rows, the Enter line in words and the highlighted row, while the panel is
    /// open.
    pub panel: Option<(usize, String, Option<usize>)>,
}

/// What a step waits for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Want {
    /// This many tabs, the last of them on this page of the run's own, loaded.
    Loaded {
        tabs: usize,
        page: Option<usize>,
    },
    /// The field holds this text.
    Field(String),
    /// The panel is open, with at least this many rows and an Enter line that holds this.
    Panel {
        rows: usize,
        line: &'static str,
    },
    Closed,
    /// The panel is open and Enter would not switch to a tab.
    NoSwitch,
    /// This tab is shown.
    Shown(usize),
    Anything,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Step {
    pub ask: Option<Action>,
    pub want: Want,
    /// What the report says when it worked.
    pub said: Option<String>,
}

fn step(ask: Option<Action>, want: Want) -> Step {
    Step {
        ask,
        want,
        said: None,
    }
}

fn key(ctrl: bool, key: Key) -> Step {
    step(
        Some(Action::Key(Shortcut {
            ctrl,
            alt: false,
            shift: false,
            key,
        })),
        Want::Anything,
    )
}

/// The texts, with the rows that must appear at least, and what the Enter line must hold.
const TEXTS: [(&str, usize, &str); 8] = [
    ("rust programming", 0, "search with Brave Search for"),
    ("tab", 3, "search with Brave Search for"),
    ("example.org", 1, "go to example.org"),
    ("https://example.org/a?b=c", 0, "go to example.org/a?b=c"),
    ("tripwire.invalid/", 0, "go to tripwire.invalid"),
    ("192.0.2.1", 0, "go to 192.0.2.1"),
    ("intranet", 0, "search with Brave Search for"),
    ("ana@example.org", 0, "search with Brave Search for"),
];

/// Types `text` into the field, which has the keyboard, one character at a time.
fn typing(steps: &mut Vec<Step>, text: &str) {
    for (end, c) in text.char_indices() {
        let so_far = text[..end + c.len_utf8()].to_owned();
        steps.push(step(
            Some(Action::TypeInField(so_far.clone())),
            Want::Field(so_far),
        ));
    }
}

/// The steps. `second` is the address of the second page; `enter`, if given, is typed last and
/// sent with Enter, which is the control: the trace of such a run must show the network.
pub fn plan(second: &str, enter: Option<&str>) -> Vec<Step> {
    let mut steps = vec![
        step(
            None,
            Want::Loaded {
                tabs: 1,
                page: Some(0),
            },
        ),
        step(
            key(true, Key::Char('t')).ask,
            Want::Loaded {
                tabs: 2,
                page: None,
            },
        ),
        step(
            Some(Action::TypeAddress(second.to_owned())),
            Want::Loaded {
                tabs: 2,
                page: Some(1),
            },
        ),
        step(
            key(true, Key::Char('t')).ask,
            Want::Loaded {
                tabs: 3,
                page: None,
            },
        ),
    ];
    for (text, rows, line) in TEXTS {
        steps.push(key(true, Key::Char('l')));
        typing(&mut steps, text);
        steps.push(Step {
            ask: None,
            want: Want::Panel { rows, line },
            said: Some(format!("typed {text:?}: {line:?}, {rows} rows or more")),
        });
        // Down through every row and back, then Escape twice.
        for _ in 0..8 {
            steps.push(key(false, Key::Down));
        }
        for _ in 0..8 {
            steps.push(key(false, Key::Up));
        }
        steps.push(step(key(false, Key::Escape).ask, Want::Closed));
        steps.push(key(false, Key::Escape));
    }
    // A pasted text arrives at once.
    steps.push(key(true, Key::Char('l')));
    let pasted = "pasted words ".repeat(23);
    steps.push(step(
        Some(Action::TypeInField(pasted)),
        Want::Panel {
            rows: 0,
            line: "search with Brave Search for",
        },
    ));
    steps.push(key(false, Key::Escape));
    steps.push(key(false, Key::Escape));
    // The row of an open tab goes to that tab.
    steps.push(key(true, Key::Char('l')));
    typing(&mut steps, "tab one");
    steps.push(step(
        key(false, Key::Down).ask,
        Want::Panel {
            rows: 1,
            line: "switch to the tab “Tab one”",
        },
    ));
    steps.push(Step {
        ask: Some(Action::PressEnter),
        want: Want::Shown(0),
        said: Some("Enter on the row of an open tab went to that tab".to_owned()),
    });
    // The tab in front is never offered (rule G8).
    steps.push(key(true, Key::Char('l')));
    typing(&mut steps, "tab one");
    steps.push(key(false, Key::Down));
    steps.push(Step {
        ask: None,
        want: Want::NoSwitch,
        said: Some("the tab in front was not offered".to_owned()),
    });
    steps.push(key(false, Key::Escape));
    steps.push(key(false, Key::Escape));
    // A text that an assistive tool puts in the field makes the open panel again.
    steps.push(key(true, Key::Char('l')));
    typing(&mut steps, "tab");
    steps.push(key(false, Key::Down));
    steps.push(Step {
        ask: Some(Action::AccessSetValue("example.org".to_owned())),
        want: Want::Panel {
            rows: 0,
            line: "go to example.org",
        },
        said: Some("a text set from outside made the panel again".to_owned()),
    });
    steps.push(key(false, Key::Escape));
    steps.push(key(false, Key::Escape));
    // Time for anything that was put off.
    steps.push(step(Some(Action::Pause), Want::Anything));
    if let Some(text) = enter {
        steps.push(key(true, Key::Char('l')));
        typing(&mut steps, text);
        steps.push(Step {
            ask: Some(Action::PressEnter),
            want: Want::Closed,
            said: Some(format!("pressed Enter on {text:?}")),
        });
        steps.push(step(Some(Action::Pause), Want::Anything));
    }
    steps
}

/// Whether the window shows what the step waits for. `tabs` is for each tab whether it shows a
/// page of the web, loaded, and which of the run's own pages (`None`: a new tab page).
pub fn holds(want: &Want, facts: &Facts, tabs: &[Option<usize>], shown: usize) -> bool {
    match want {
        Want::Loaded { tabs: count, page } => tabs.len() == *count && tabs.last() == Some(page),
        Want::Field(text) => &facts.field == text,
        Want::Panel { rows, line } => facts
            .panel
            .as_ref()
            .is_some_and(|(there, said, _)| there >= rows && said.contains(line)),
        Want::Closed => facts.panel.is_none(),
        Want::NoSwitch => facts
            .panel
            .as_ref()
            .is_some_and(|(_, said, _)| !said.contains("switch to the tab")),
        Want::Shown(index) => *index == shown,
        Want::Anything => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_is_typed_character_by_character_and_only_the_control_presses_enter_on_words() {
        let quiet = plan("file:///two.html", None);
        for (text, _, _) in TEXTS {
            let typed: Vec<String> = text
                .char_indices()
                .map(|(end, c)| text[..end + c.len_utf8()].to_owned())
                .collect();
            let asked: Vec<&Action> = quiet.iter().filter_map(|s| s.ask.as_ref()).collect();
            assert!(
                typed
                    .iter()
                    .all(|t| asked.contains(&&Action::TypeInField(t.clone())))
            );
        }
        let enters = |steps: &[Step]| {
            steps
                .iter()
                .filter(|s| s.ask == Some(Action::PressEnter))
                .count()
        };
        // The one Enter of the quiet run is on the row of a tab.
        assert_eq!(enters(&quiet), 1);
        assert_eq!(enters(&plan("file:///two.html", Some("127.0.0.1:1"))), 2);
    }

    #[test]
    fn a_panel_must_have_the_rows_and_the_line() {
        let facts = Facts {
            field: "tab".to_owned(),
            panel: Some((
                2,
                "Enter: search with Brave Search for “tab”".to_owned(),
                None,
            )),
        };
        let want = |rows, line| Want::Panel { rows, line };
        assert!(holds(&want(2, "search"), &facts, &[], 0));
        assert!(!holds(&want(3, "search"), &facts, &[], 0));
        assert!(!holds(&want(2, "go to"), &facts, &[], 0));
        assert!(!holds(&Want::Closed, &facts, &[], 0));
        assert!(holds(&Want::NoSwitch, &facts, &[], 0));
        let offered = Facts {
            panel: Some((1, "Enter: switch to the tab “Tab one”".to_owned(), Some(0))),
            ..facts
        };
        assert!(!holds(&Want::NoSwitch, &offered, &[], 0));
    }
}
