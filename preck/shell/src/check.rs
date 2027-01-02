// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The self-check: a fixed script that the window runs on itself.
//!
//! `preck-shell --check` opens the window as usual, then does what a person would do: it waits for
//! the first test page, types the address of the second into the address bar and submits it, goes
//! back, goes forward and reloads. After each step it looks at what the engine reports and
//! compares it with what the step should have caused. It ends with a screenshot of the window
//! (if asked for one) and an exit code.
//!
//! This file holds the script, as a state machine that is told what the engine reports and
//! answers with what to do next. It knows nothing of Iced or Servo, so its own tests need neither.

use std::path::PathBuf;

use crate::check_downloads::{self, Facts as DownloadFacts};
use crate::check_place::{self, Facts as PlaceFacts};
use crate::check_stop;
use crate::check_tabs::{self, TabFact};
use crate::commands::{Command, Key, Shortcut};
use crate::field::{self, Caret};
use crate::focus::Focus;
use crate::menu::{Entry, Stop as MenuStop};
use crate::page::PageState;
use crate::page_tree::{FORBIDDEN, PageFacts};
use crate::report_page::{Screen, Stop as ReportStop};
use crate::start_page::{self, StartPage};
use crate::tab::REPORT_ADDRESS;
use crate::title_bar::WindowButton;

mod downloads;
mod location;
mod report;
mod stop;
mod tabs;
mod typing;

#[cfg(test)]
mod tests;

/// A key as a person presses it, with nothing held down with it.
fn press(key: Key) -> Shortcut {
    Shortcut {
        ctrl: false,
        alt: false,
        shift: false,
        key,
    }
}

/// The two test pages, written to a temporary directory by the program for the check.
pub const PAGE_ONE: &str = include_str!("../tests/pages/one.html");
pub const PAGE_TWO: &str = include_str!("../tests/pages/two.html");

/// Whether this is a build on Boa, whose `WebAssembly` is compiled by a second program beside this
/// one (`preck-wasm-compiler`, issue #1990). With both engines on, the engine is SpiderMonkey.
pub const BOA: bool = cfg!(all(feature = "boa", not(feature = "spidermonkey")));

/// What the first test page's title ends with once it has compiled a module and run it.
const WASM_RAN: &str = "WebAssembly ran";

/// What the first test page of a build on Boa does besides (issue #2119): it compiles a module of
/// one function that returns 42, runs it, and says in its title how that ended. Without the
/// compiler, or with one that does not match the program, the module is not compiled.
const WASM_SCRIPT: &str = "<script>
  try {
    var bytes = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 127, 3, 2, 1, 0,
      7, 5, 1, 1, 102, 0, 0, 10, 6, 1, 4, 0, 65, 42, 11]);
    var got = new WebAssembly.Instance(new WebAssembly.Module(bytes)).exports.f();
    if (got !== 42) throw new Error(\"the module returned \" + got);
    document.title += \", WebAssembly ran\";
  } catch (error) {
    document.title += \", no WebAssembly: \" + error;
  }
</script>
";

/// Whether the first test page compiles a module: on Boa only, and in a release (a build with
/// `PRECK_RELEASE_TAG` set) only under the lockdown, the one way in which the first release on Boa
/// has `WebAssembly` (`docs/design/boa-swap/download.md`, issue #2131).
pub fn compiles_wasm(boa: bool, release: bool, sandbox: bool) -> bool {
    boa && (!release || sandbox)
}

/// The first test page as it is written for the check; `wasm` is [`compiles_wasm`].
pub fn page_one(wasm: bool) -> String {
    if wasm {
        format!("{PAGE_ONE}{WASM_SCRIPT}")
    } else {
        PAGE_ONE.to_owned()
    }
}

/// What the window should do next.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    /// Put this text in the address bar and press Enter.
    TypeAddress(String),
    /// Put this text in the address field as a key press does, one character more at a time.
    TypeInField(String),
    /// Press Enter in the address field.
    PressEnter,
    /// Leave the window alone for a few seconds (`check/typing.rs`).
    Pause,
    Back,
    Forward,
    Reload,
    /// Press the button of the toolbar that sends this command, as a click does.
    PressButton(Command),
    /// Press Escape with the keyboard on the page, as a person's key arrives.
    PageEscape,
    /// Put the focus in the address field, as Ctrl+L does, and show the panel over the page.
    FocusAddress,
    /// Press this key, as if a person had.
    Key(Shortcut),
    /// Put this text in the description of the report page, as an assistive tool does through
    /// UI Automation (`SetValue` on the field).
    ReportDescribe(String),
    /// Ask for the address field's whole text to be replaced, as an assistive tool does through
    /// UI Automation (`SetValue`), by the window's own handler of such a request.
    AccessSetValue(String),
    /// Ask for the address field's caret and selection to be put here, as an assistive tool does
    /// (`SetTextSelection`).
    AccessSelect(Caret),
    /// An assistive tool asks for the window's tree for the first time. The window then has the
    /// engine build the tree of the page, and joins it on (issue #119).
    AssistiveToolAsks,
    /// An assistive tool asks for the keyboard to be put on the link of the page's tree with
    /// this name.
    AccessFocusLink(String),
    /// An assistive tool presses the link of the page's tree with this name.
    AccessPressLink(String),
    /// Open Settings at the place, in the tab that shows the page, as the button beside the site
    /// button will (rule LQ3 of `docs/design/location.md`).
    OpenSettingsAtPlace,
    /// Type this text into the field that Settings has open, as a person's keys do.
    TypeText(String),
    /// The Down arrow on Settings, as a person's key does (the arrow keys of Settings come from
    /// the window's own reading of the keyboard, not from a command's shortcut).
    SettingsDown,
    /// Press a mouse button, as far as the ring of the keyboard is concerned.
    Pointer,
    /// End the engine's drawing, as a fault in it would (issue #1032).
    EndDrawing,
    /// Save a screenshot of the window here.
    Screenshot(PathBuf),
    /// The script is over: `Ok` if every step did what it should.
    Finish(Result<(), String>),
}

/// One thing that an assistive tool does to the address field in the check, and what the field
/// must show afterwards.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Edit {
    pub ask: Action,
    /// The text the field must hold.
    pub address: String,
    /// Where the caret must be, if that is known.
    pub caret: Option<Caret>,
    /// The control that must have the keyboard.
    pub focus: Focus,
    /// What the report says when it worked.
    pub said: String,
}

/// A text put in the address field from outside.
pub const SET_FROM_OUTSIDE: &str = "https://example.org/set-from-outside";

/// A text with a letter and its accent, which Iced's text field counts as one character and the
/// tree must too: the caret after it is after 11 characters, not 12.
pub const WITH_AN_ACCENT: &str = "e\u{301}xample.org";

/// What an assistive tool does to the address field, in order, after the tour of the keyboard:
/// the keyboard is first sent to the page (F6), so that the tool has to bring it back; it puts in
/// a text, which does not move the keyboard; selects part of it, which does (the field must have
/// the keyboard to show a caret); selects it the other way round; puts the caret in the middle;
/// puts in a text with an accent; and last the person presses Escape, which puts the page's own
/// address back. `restored` is that address.
pub fn edits(restored: &str) -> Vec<Edit> {
    let select = |anchor, focus| Edit {
        ask: Action::AccessSelect(Caret { anchor, focus }),
        address: SET_FROM_OUTSIDE.to_owned(),
        caret: Some(Caret { anchor, focus }),
        focus: Focus::Address,
        said: if anchor == focus {
            format!("an assistive tool put the caret of the address field after character {focus}")
        } else {
            format!(
                "an assistive tool selected characters {anchor} to {focus} of the address \
                 field ({:?}), and the field reported it",
                field::slice(SET_FROM_OUTSIDE, anchor.min(focus), anchor.max(focus))
            )
        },
    };
    let key = |key| {
        Action::Key(Shortcut {
            ctrl: false,
            alt: false,
            shift: false,
            key,
        })
    };
    vec![
        Edit {
            ask: key(Key::F6),
            address: restored.to_owned(),
            caret: None,
            focus: Focus::Page,
            said: "F6 moved the keyboard to the page, away from the address field".to_owned(),
        },
        Edit {
            ask: Action::AccessSetValue(SET_FROM_OUTSIDE.to_owned()),
            address: SET_FROM_OUTSIDE.to_owned(),
            caret: Some(Caret::at(field::length(SET_FROM_OUTSIDE))),
            focus: Focus::Page,
            said: format!(
                "an assistive tool put a text of {} characters in the address field, the caret \
                 went to its end, and the keyboard stayed on the page",
                field::length(SET_FROM_OUTSIDE)
            ),
        },
        select(8, 15),
        select(15, 8),
        select(20, 20),
        Edit {
            ask: Action::AccessSetValue(WITH_AN_ACCENT.to_owned()),
            address: WITH_AN_ACCENT.to_owned(),
            caret: Some(Caret::at(field::length(WITH_AN_ACCENT))),
            focus: Focus::Address,
            said: format!(
                "an assistive tool put in a text with an accented letter, and the caret at its \
                 end is after character {} (the letter and its accent are one)",
                field::length(WITH_AN_ACCENT)
            ),
        },
        Edit {
            ask: key(Key::Escape),
            address: restored.to_owned(),
            caret: None,
            focus: Focus::Address,
            said: "Escape put the page's own address back in the field".to_owned(),
        },
    ]
}

/// How many redraws of the window an edit may take to show in the field before the check fails.
const EDIT_PATIENCE: u64 = 300;

/// What the check looks for in the page's tree, on the second test page (`tests/pages/two.html`):
/// its heading, and the link that leads back to the first page.
pub const JOIN_HEADING: &str = "Page two";
pub const JOIN_LINK: &str = "Go to page one";

/// How many redraws of the window the page's tree may take to show what it should, once an
/// assistive tool has asked, before the check fails.
const JOIN_PATIENCE: u64 = 300;

/// What the window itself knows, which the script cannot read from the engine: what it asked
/// the engine for, and which of its own pages it is showing.
#[derive(Clone, Copy, Debug)]
pub struct Observed<'a> {
    /// Every address the engine was told to load, in order, the first one included.
    pub requested: &'a [String],
    /// The window's own page that fills the tab, if one does.
    pub shown: Option<StartPage>,
    /// How many tree updates of the page the engine has sent. It sends none until an assistive
    /// tool asks (issue #119).
    pub tree_updates: u64,
    /// Whether an assistive tool has asked for the page's tree.
    pub tree_asked: bool,
    /// What a reader of the window's tree finds of the page, once it is joined on.
    pub tree: Option<&'a PageFacts>,
}

/// The only address the engine may be asked for, or report, while the window's own pages are open.
const BLANK: &str = "about:blank";

/// What the check writes as the description on the report page.
pub const REPORT_DESCRIPTION: &str = "The outline in the settings is as thin as before.";

/// One key press of the tour of the window's controls: the key, where it must put the keyboard,
/// and, if the window is to be photographed there, the word that goes into the file's name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TourStep {
    pub key: Shortcut,
    pub expect: Focus,
    pub shot: Option<&'static str>,
}

/// Tab through every control, from the page round to the page, with a screenshot at each; then
/// the other direction, and F6. It starts with the keyboard on the page, where a window opens.
/// The window must have both Back and Forward to give the keyboard to, which is why the script
/// goes to a third page and back first.
pub fn tour() -> Vec<TourStep> {
    let key = |shift, key| Shortcut {
        ctrl: false,
        alt: false,
        shift,
        key,
    };
    let tab = |expect, shot| TourStep {
        key: key(false, Key::Tab),
        expect,
        shot: Some(shot),
    };
    vec![
        tab(Focus::Tab(0), "tab"),
        tab(Focus::Button(Command::NewTab), "new-tab"),
        tab(Focus::Window(WindowButton::Minimise), "minimize"),
        tab(Focus::Window(WindowButton::Maximise), "maximize"),
        tab(Focus::Window(WindowButton::Close), "close-window"),
        tab(Focus::Button(Command::Back), "back"),
        tab(Focus::Button(Command::Forward), "forward"),
        tab(Focus::Button(Command::Reload), "reload"),
        tab(Focus::Site, "site"),
        tab(Focus::Address, "address"),
        tab(Focus::Star, "star"),
        tab(Focus::MenuButton, "menu-button"),
        // The menu: Enter opens it with the keyboard on its first entry (and the window is
        // photographed so), Down goes to the next, and Escape closes it with the keyboard back on
        // the button (rules MN10 and MN11).
        TourStep {
            key: key(false, Key::Enter),
            expect: Focus::Menu(Some(MenuStop::Entry(Entry::NewTab))),
            shot: Some("menu"),
        },
        TourStep {
            key: key(false, Key::Down),
            expect: Focus::Menu(Some(MenuStop::Entry(Entry::NewWindow))),
            shot: None,
        },
        TourStep {
            key: key(false, Key::Escape),
            expect: Focus::MenuButton,
            shot: None,
        },
        tab(Focus::Page, "page"),
        TourStep {
            key: key(true, Key::Tab),
            expect: Focus::MenuButton,
            shot: None,
        },
        TourStep {
            key: key(false, Key::F6),
            expect: Focus::Page,
            shot: None,
        },
        TourStep {
            key: key(false, Key::F6),
            expect: Focus::Address,
            shot: None,
        },
        // The site button's panel (section 11.3 of `docs/design/ux/site-button.md`): from the
        // address field Shift+Tab reaches the button in one press, Enter opens the panel with
        // the keyboard on its heading (and the window is photographed so), Tab stays in the panel
        // (these pages are not from a site, so it has no control to go to, and stays on the
        // heading), Escape closes it with the keyboard back on the button, and Tab goes on to
        // the address field. The page never sees one of these keys.
        TourStep {
            key: key(true, Key::Tab),
            expect: Focus::Site,
            shot: None,
        },
        TourStep {
            key: key(false, Key::Enter),
            expect: Focus::Heading,
            shot: Some("panel"),
        },
        TourStep {
            key: key(false, Key::Tab),
            expect: Focus::Heading,
            shot: None,
        },
        TourStep {
            key: key(false, Key::Escape),
            expect: Focus::Site,
            shot: None,
        },
        TourStep {
            key: key(false, Key::Tab),
            expect: Focus::Address,
            shot: None,
        },
    ]
}

/// One step of the check of the ring (issue #730): what is done, where the keyboard must then
/// be, and whether the ring must be drawn. A reload must also have finished.
pub fn ring_steps() -> Vec<(Action, Focus, bool)> {
    let tab = |shift| {
        Action::Key(Shortcut {
            shift,
            ..press(Key::Tab)
        })
    };
    let f6 = || Action::Key(press(Key::F6));
    vec![
        // The tour ends in the address field, brought there by Tab.
        (Action::Pointer, Focus::Address, false),
        (tab(true), Focus::Site, true),
        (Action::Pointer, Focus::Site, false),
        (tab(false), Focus::Address, true),
        (f6(), Focus::Page, true),
        (Action::Reload, Focus::Page, false),
        // A shortcut that puts the keyboard somewhere.
        (
            Action::Key(Shortcut {
                ctrl: true,
                ..press(Key::Char('l'))
            }),
            Focus::Address,
            true,
        ),
    ]
}

/// What a person calls the control, for the report.
fn describe(focus: Focus) -> String {
    match focus {
        Focus::Tab(_) => "the tab".to_owned(),
        Focus::Group(_) => "a label of a group".to_owned(),
        Focus::Window(button) => format!("the {} button", button.name(false)),
        Focus::Button(command) => format!("the {} button", command.label()),
        Focus::Address => "the address field".to_owned(),
        Focus::Star => "the star in the address field".to_owned(),
        Focus::Site => "the site button".to_owned(),
        Focus::Heading => "the heading of the site panel".to_owned(),
        Focus::Panel(_) => "a control of the site panel".to_owned(),
        Focus::Page => "the page".to_owned(),
        Focus::Stop(_) => "a stop of the window's own page".to_owned(),
        Focus::Line(_) => "a button of the line under the toolbar".to_owned(),
        Focus::Blocked => "the label beside the site button".to_owned(),
        Focus::Question(_) => "the question of a site".to_owned(),
        Focus::Notification => "the button of a notification".to_owned(),
        Focus::Find => "the field of the find bar".to_owned(),
        Focus::Downloads => "the downloads button".to_owned(),
        Focus::Download(_) => "a button of the downloads panel".to_owned(),
        Focus::MenuButton => "the menu button".to_owned(),
        Focus::Menu(Some(_)) => "a control of the menu".to_owned(),
        Focus::Menu(None) => "the menu".to_owned(),
        Focus::Message(_) => "a control of the message of a page".to_owned(),
        Focus::Select(_) => "the list of a select element".to_owned(),
        Focus::TabMenu(_) => "the menu of a tab".to_owned(),
        Focus::GroupMenu(_) => "the menu of a group of tabs".to_owned(),
        Focus::Side(_) => "an entry of the sidebar".to_owned(),
    }
}

#[derive(Debug)]
enum Stage {
    /// The welcome page is open. Waiting for it to be drawn, then Tab, until Continue (the last
    /// stop) has the keyboard.
    Welcome,
    /// Tab was pressed this many times, and the keyboard is to be on the stop of that number. The
    /// last stop is "Continue", and Space presses it.
    Tabbing {
        pressed: usize,
    },
    /// Continue was pressed. Waiting for the new tab page, then a few redraws of it.
    Continued {
        since: Option<u64>,
    },
    /// The address of the report page was typed on the new tab page. Waiting for the page, with
    /// the keyboard on its first stop (rule NK2).
    ReportOpen,
    /// The report page is open and is being worked on, as a person works on it: this step is
    /// next (see [`REPORT_STEPS`]).
    Report {
        step: usize,
    },
    /// Waiting for the page the window was started with.
    FirstLoad,
    /// The address was typed. Waiting for the second page.
    Typed {
        loads: u64,
    },
    Back {
        changes: u64,
    },
    Forward {
        changes: u64,
    },
    Reload {
        loads: u64,
        title: Option<String>,
    },
    /// The first page's address was typed again, so that there are three pages in the history.
    /// Waiting for it.
    Again {
        loads: u64,
    },
    /// Went back from the third page, to the second, which has both Back and Forward.
    BackAgain {
        changes: u64,
    },
    /// The tour of the controls: this step is next (`pressed` is empty) or was pressed when the
    /// window had been drawn so many times.
    Tour {
        index: usize,
        pressed: Option<u64>,
    },
    /// A screenshot at this step of the tour was asked for.
    TourShot {
        index: usize,
    },
    /// The ring of the keyboard ([`ring_steps`]): this step is next (`asked` is empty) or was
    /// asked when the window had been drawn so many times, with so many loads of the page.
    Ring {
        index: usize,
        asked: Option<(u64, u64)>,
    },
    /// What an assistive tool does to the address field ([`edits`]): this step is next
    /// (`asked` is empty) or was asked when the window had been drawn so many times.
    Edit {
        index: usize,
        asked: Option<u64>,
    },
    /// The page's tree is looked at before any assistive tool has asked: the engine must have
    /// built none (issue #119).
    NoTreeYet,
    /// An assistive tool asked for the tree when the window had been drawn so many times.
    /// Waiting for the page's headings and links to be in it.
    TreeAsked {
        since: u64,
    },
    /// An assistive tool asked for the keyboard to be put on the link. Waiting for the window
    /// to say that the page has it and for the reader's focus to be the link.
    LinkFocused {
        since: u64,
    },
    /// An assistive tool pressed the link. Waiting for the address to change to where the link
    /// leads.
    LinkPressed {
        since: u64,
    },
    /// Everything was checked. Waiting a few redraws of the window, so that it shows the page.
    Settle {
        redraws: u64,
    },
    /// The screenshot was asked for.
    Shot,
    Done,
    /// A picture of the window was asked for in the middle of the page test of downloads, and
    /// the next step waits for it.
    DownloadsShot {
        step: usize,
    },
    /// The page test of downloads (`check_downloads.rs`), with the same two states as `Tabs`.
    Downloads {
        step: usize,
        asked: bool,
    },
    /// The page test of the tabs (`check_tabs.rs`): this step is next (`asked` is false) or was
    /// asked and the window has not yet shown what it should.
    Tabs {
        step: usize,
        asked: bool,
    },
    /// The page test of typing in the address field (`check_typing.rs`), with the same two states.
    Typing {
        step: usize,
        asked: bool,
    },
    /// The page test of the place in Settings (`check_place.rs`): this step is next, or was asked
    /// when the window had been drawn `asked_at` times and has not yet shown what it should.
    Place {
        step: usize,
        asked_at: Option<u64>,
    },
    /// The page test of stopping a load (`check_stop.rs`), with the same two states as `Place`.
    Stop {
        step: usize,
        asked_at: Option<u64>,
    },
    /// A picture of the window was asked for in the middle of it.
    StopShot {
        step: usize,
    },
}

/// How many times the window must have been drawn, after the last step, before the screenshot
/// is taken.
const SETTLE_REDRAWS: u64 = 10;

/// The script. Call [`Script::poll`] after every change; do what it says, if it says anything.
#[derive(Debug)]
pub struct Script {
    stage: Stage,
    /// The addresses of the two test pages, or `None` to only wait for the first load and take
    /// the screenshot, whatever the page is.
    pages: Option<[String; 2]>,
    screenshot: Option<PathBuf>,
    /// Whether the first test page has to have run a WebAssembly module ([`page_one`]).
    wasm: bool,
    report: Vec<String>,
    /// What the address field holds and where its caret is, as the window last saw it.
    field: Option<(String, Option<Caret>)>,
    /// Whether the window draws the ring of the keyboard.
    rings: bool,
    /// What the window reported last (see [`Script::observe`]).
    requested: Vec<String>,
    shown: Option<StartPage>,
    /// Whether the engine may be asked for nothing but the blank page (see
    /// [`Script::start_pages`]).
    blank_only: bool,
    /// How many tree updates of the page the engine had sent when it was last looked at.
    tree_updates: u64,
    /// Whether an assistive tool had already asked for the page's tree.
    tree_asked: bool,
    /// What a reader of the window's tree finds of the page, once it is joined on.
    tree: Option<PageFacts>,
    /// The report page, if the window shows it (`report_page.rs`), as it was last seen.
    report_page: Option<Screen>,
    /// The addresses of the three pages of the page test of the tabs, and whether this is the run
    /// after the first (`check_tabs.rs`).
    tab_pages: Option<[String; 3]>,
    tabs_run: check_tabs::Run,
    /// What the panel over the page says, as the script last saw it.
    panel: Option<String>,
    /// The page test of typing (`check_typing.rs`), while it runs.
    typing: Option<Box<typing::Run>>,
    /// The page test of downloads (`check_downloads.rs`): where its server is and the folder the
    /// files go to, and what the window said of downloads when it last looked.
    download_plan: Option<(check_downloads::Server, PathBuf)>,
    downloads: DownloadFacts,
    /// What the window says of the place in Settings, while the page test of it runs
    /// (`check_place.rs`).
    place: Option<PlaceFacts>,
    /// The page test of stopping a load (`check_stop.rs`): its server, and what the window
    /// said of the load when it last looked.
    stop_plan: Option<check_stop::Server>,
    stop_facts: check_stop::Facts,
    /// What the window says of its tabs, which is shown, and the addresses written for the next
    /// start, as it last saw them.
    tabs: Vec<TabFact>,
    active_tab: usize,
    remembered: Vec<String>,
    /// Whether the picture waits until a notification is shown (`--after-notification`), and
    /// whether the window showed one when it was last looked at.
    wait_for_notification: bool,
    notification_shown: bool,
}

impl Script {
    /// The whole check, on the two test pages.
    pub fn check(
        page_one: String,
        page_two: String,
        screenshot: Option<PathBuf>,
        wasm: bool,
    ) -> Self {
        Script {
            stage: Stage::FirstLoad,
            pages: Some([page_one, page_two]),
            screenshot,
            wasm,
            report: Vec::new(),
            field: None,
            rings: false,
            requested: Vec::new(),
            shown: None,
            blank_only: false,
            tree_updates: 0,
            tree_asked: false,
            tree: None,
            report_page: None,
            tab_pages: None,
            tabs_run: check_tabs::Run::First,
            panel: None,
            typing: None,
            download_plan: None,
            downloads: DownloadFacts::default(),
            place: None,
            stop_plan: None,
            stop_facts: check_stop::Facts::default(),
            tabs: Vec::new(),
            active_tab: 0,
            remembered: Vec::new(),
            wait_for_notification: false,
            notification_shown: false,
        }
    }

    /// Only a screenshot of whatever page the window was started with, once it has loaded.
    pub fn screenshot_only(path: PathBuf) -> Self {
        Script {
            stage: Stage::FirstLoad,
            pages: None,
            screenshot: Some(path),
            wasm: false,
            report: Vec::new(),
            field: None,
            rings: false,
            requested: Vec::new(),
            shown: None,
            blank_only: false,
            tree_updates: 0,
            tree_asked: false,
            tree: None,
            report_page: None,
            tab_pages: None,
            tabs_run: check_tabs::Run::First,
            panel: None,
            typing: None,
            download_plan: None,
            downloads: DownloadFacts::default(),
            place: None,
            stop_plan: None,
            stop_facts: check_stop::Facts::default(),
            tabs: Vec::new(),
            active_tab: 0,
            remembered: Vec::new(),
            wait_for_notification: false,
            notification_shown: false,
        }
    }

    /// The check of issue #78 that opening the window's own pages causes no network request. The
    /// welcome page is open; the script presses Tab and Space, as a person would, to reach
    /// and press "Continue", which leads to the new tab page. At every step the engine must have
    /// been asked for `about:blank` and nothing else, and must report nothing else.
    pub fn start_pages(screenshot: Option<PathBuf>) -> Self {
        Script {
            stage: Stage::Welcome,
            pages: None,
            screenshot,
            wasm: false,
            report: Vec::new(),
            field: None,
            rings: false,
            requested: Vec::new(),
            shown: None,
            blank_only: true,
            tree_updates: 0,
            tree_asked: false,
            tree: None,
            report_page: None,
            tab_pages: None,
            tabs_run: check_tabs::Run::First,
            panel: None,
            typing: None,
            download_plan: None,
            downloads: DownloadFacts::default(),
            place: None,
            stop_plan: None,
            stop_facts: check_stop::Facts::default(),
            tabs: Vec::new(),
            active_tab: 0,
            remembered: Vec::new(),
            wait_for_notification: false,
            notification_shown: false,
        }
    }

    /// A script with nothing in it yet, for the others to start from.
    fn screenshot_only_with(screenshot: Option<PathBuf>) -> Self {
        Script {
            stage: Stage::FirstLoad,
            pages: None,
            screenshot,
            wasm: false,
            report: Vec::new(),
            field: None,
            rings: false,
            requested: Vec::new(),
            shown: None,
            blank_only: false,
            tree_updates: 0,
            tree_asked: false,
            tree: None,
            report_page: None,
            tab_pages: None,
            tabs_run: check_tabs::Run::First,
            panel: None,
            typing: None,
            download_plan: None,
            downloads: DownloadFacts::default(),
            place: None,
            stop_plan: None,
            stop_facts: check_stop::Facts::default(),
            tabs: Vec::new(),
            active_tab: 0,
            remembered: Vec::new(),
            wait_for_notification: false,
            notification_shown: false,
        }
    }

    /// Tells the script what the window knows. Call it before every [`Script::poll`].
    pub fn observe(&mut self, observed: Observed<'_>) {
        self.requested = observed.requested.to_vec();
        self.shown = observed.shown;
        self.tree_updates = observed.tree_updates;
        self.tree_asked = observed.tree_asked;
        self.tree = observed.tree.cloned();
    }

    /// Tells the script whether the window draws the ring of the keyboard now.
    pub fn see_rings(&mut self, drawn: bool) {
        self.rings = drawn;
    }

    /// Tells the script what the address field holds and where its caret is. Call it before
    /// [`Script::poll`]. The caret is `None` until the window has looked at its field.
    pub fn see_field(&mut self, address: &str, caret: Option<Caret>) {
        self.field = Some((address.to_owned(), caret));
    }

    /// The picture is taken only once a notification is shown (`--after-notification`, issue
    /// #333): the page makes one a moment after it loads, and the picture is to show the card.
    #[must_use]
    pub fn after_notification(mut self) -> Self {
        self.wait_for_notification = true;
        self
    }

    /// Tells the script whether the window shows a notification now. Call it before
    /// [`Script::poll`].
    pub fn see_notification(&mut self, shown: bool) {
        self.notification_shown = self.notification_shown || shown;
    }

    /// The name of the step that is waiting, for a message when it never finishes.
    pub fn waiting_for(&self) -> &'static str {
        match self.stage {
            Stage::FirstLoad if self.wait_for_notification && !self.notification_shown => {
                "a notification to be shown"
            },
            Stage::FirstLoad => "the first page to load",
            Stage::Typed { .. } => "the typed address to load",
            Stage::Back { .. } => "going back",
            Stage::Forward { .. } => "going forward",
            Stage::Reload { .. } => "the reload",
            Stage::Welcome => "the welcome page to be drawn",
            Stage::Tabbing { .. } => "the keyboard to reach Continue",
            Stage::Continued { .. } => "Continue to lead to the new tab page",
            Stage::ReportOpen => "the report page to open",
            Stage::Report { .. } => "the report page to answer what was done on it",
            Stage::Again { .. } => "the first page to load again",
            Stage::BackAgain { .. } => "going back from the third page",
            Stage::Tour { .. } | Stage::TourShot { .. } => {
                "the keyboard to move through the controls"
            },
            Stage::Ring { .. } => "the ring of the keyboard to come and go",
            Stage::Edit { .. } => "the address field to show what an assistive tool asked of it",
            Stage::NoTreeYet | Stage::TreeAsked { .. } => {
                "the page's headings and links to be in the window's tree"
            },
            Stage::LinkFocused { .. } => "the keyboard to be on the page's link",
            Stage::LinkPressed { .. } => "the page's link to lead to the other page",
            Stage::Settle { .. } => "the window to show the page",
            Stage::Shot => "the screenshot",
            Stage::Tabs { .. } => "the tabs to show what the last step did to them",
            Stage::Typing { .. } => "the field and its panel to show what the last step did",
            Stage::Downloads { .. } | Stage::DownloadsShot { .. } => {
                "downloads to show what the last step did to them"
            },
            Stage::Place { .. } => "the place in Settings to show what the last step did to it",
            Stage::Stop { .. } | Stage::StopShot { .. } => "the load to do what the step asked",
            Stage::Done => "nothing",
        }
    }

    /// The step that the script is in, for the line that a check prints when a step starts and
    /// for the message of its time limit (`limit.rs`): what is waited for, and which of them
    /// where there are several. `None` when there is nothing more to wait for.
    pub fn step(&self) -> Option<String> {
        let waited = self.waiting_for();
        let (waited, number) = match self.stage {
            Stage::Done => return None,
            // Past the last one: the next look moves on.
            Stage::Tour { index, .. } if index >= tour().len() => return None,
            Stage::Edit { index, .. } if index >= edits("").len() => return None,
            Stage::Ring { index, .. } if index >= ring_steps().len() => return None,
            Stage::Tabbing { pressed } => (waited, pressed),
            Stage::Tour { index, .. } | Stage::Ring { index, .. } | Stage::Edit { index, .. } => {
                (waited, index + 1)
            },
            Stage::TourShot { index } => ("a screenshot", index + 1),
            Stage::DownloadsShot { step } | Stage::StopShot { step } => ("a screenshot", step + 1),
            Stage::Report { step } |
            Stage::Tabs { step, .. } |
            Stage::Typing { step, .. } |
            Stage::Downloads { step, .. } |
            Stage::Place { step, .. } |
            Stage::Stop { step, .. } => (waited, step + 1),
            _ => return Some(format!("waiting for {waited}")),
        };
        Some(format!("waiting for {waited} (number {number})"))
    }

    /// The screenshot was saved (or could not be). Says what to do next, if the script has
    /// something to say: the end, or, at a stop of the tour, nothing, and the next poll goes on.
    pub fn screenshot_taken(&mut self, result: Result<String, String>) -> Option<Action> {
        if let Stage::StopShot { step } = self.stage {
            return match result {
                Ok(note) => {
                    self.report.push(note);
                    self.stage = Stage::Stop {
                        step: step + 1,
                        asked_at: None,
                    };
                    None
                },
                Err(error) => Some(self.fail(&error)),
            };
        }
        // A picture in the middle of the page test of downloads: it goes on with the next step.
        if let Stage::DownloadsShot { step } = self.stage {
            return match result {
                Ok(note) => {
                    self.report.push(note);
                    self.stage = Stage::Downloads {
                        step: step + 1,
                        asked: false,
                    };
                    None
                },
                Err(error) => {
                    self.stage = Stage::Done;
                    Some(Action::Finish(Err(error)))
                },
            };
        }
        let tour = match self.stage {
            Stage::TourShot { index } => Some(index),
            _ => None,
        };
        match (result, tour) {
            (Ok(note), Some(index)) => {
                self.report.push(note);
                self.stage = Stage::Tour {
                    index: index + 1,
                    pressed: None,
                };
                None
            },
            (Ok(note), None) => {
                self.stage = Stage::Done;
                self.report.push(note);
                Some(Action::Finish(Ok(())))
            },
            (Err(error), _) => {
                self.stage = Stage::Done;
                Some(Action::Finish(Err(error)))
            },
        }
    }

    /// Where the screenshot at a stop of the tour is saved: beside the final one, with the word
    /// for the control added to its name (`shell.png` gives `shell-back.png`). There is none if no
    /// screenshot was asked for.
    fn tour_shot(&self, word: &str) -> Option<PathBuf> {
        let path = self.screenshot.as_ref()?;
        let stem = path.file_stem()?.to_string_lossy();
        let name = match path.extension() {
            Some(extension) => format!("{stem}-{word}.{}", extension.to_string_lossy()),
            None => format!("{stem}-{word}"),
        };
        Some(path.with_file_name(name))
    }

    /// Looks at what the engine reports (`page`), how many pictures of the page the window has
    /// been given (`frames`), how many times the window has been drawn (`redraws`) and which
    /// control has the keyboard (`focus`). Returns what to do, if the script has a next step.
    pub fn poll(
        &mut self,
        page: &PageState,
        frames: u64,
        redraws: u64,
        focus: Focus,
    ) -> Option<Action> {
        if let Some(reason) = &page.crashed {
            self.stage = Stage::Done;
            return Some(Action::Finish(Err(format!("the page crashed: {reason}"))));
        }

        if let Some(reason) = self.network(page) {
            self.stage = Stage::Done;
            return Some(Action::Finish(Err(reason)));
        }

        let url = page.url.as_deref();
        let at = |index: usize| {
            self.pages
                .as_ref()
                .is_some_and(|pages| url == Some(pages[index].as_str()))
        };

        match self.stage {
            Stage::FirstLoad => {
                // The engine's own page for a load that failed is replaced by the window's once
                // the window has read it, a moment after the load completes (`notice.rs`): the
                // picture of such a page waits for that.
                let unread = page.failure.is_none() &&
                    matches!(
                        page.title.as_deref(),
                        Some("Error loading page" | "Certificate error")
                    );
                let ready = page.loaded && page.loads > 0 && url.is_some() && !unread;
                let on_page_one = self.pages.is_none() || at(0);
                if !(ready && on_page_one) {
                    return None;
                }
                if self.wasm && self.pages.is_some() {
                    let title = page.title.as_deref().unwrap_or_default();
                    // The page's script has not said yet how its module ended.
                    if !title.contains("WebAssembly") {
                        return None;
                    }
                    if !title.ends_with(WASM_RAN) {
                        let reason = format!("the first page compiled no module: {title}");
                        return Some(self.fail(&reason));
                    }
                }
                // The picture of a notification waits until the window shows one.
                if self.wait_for_notification && !self.notification_shown {
                    return None;
                }
                self.report.push(format!(
                    "the first page loaded: {}",
                    page.title.as_deref().unwrap_or("(no title)")
                ));
                match &self.pages {
                    Some(pages) => {
                        self.stage = Stage::Typed { loads: page.loads };
                        Some(Action::TypeAddress(pages[1].clone()))
                    },
                    None => self.settle(redraws),
                }
            },
            Stage::Typed { loads } => {
                if !(page.loaded && page.loads > loads && at(1)) {
                    return None;
                }
                if !page.can_go_back {
                    return Some(
                        self.fail("the typed address loaded, but there is nothing to go back to"),
                    );
                }
                self.report.push(format!(
                    "the typed address loaded: {}",
                    page.title.as_deref().unwrap_or("(no title)")
                ));
                self.stage = Stage::Back {
                    changes: page.changes,
                };
                Some(Action::Back)
            },
            Stage::Back { changes } => {
                if !(page.loaded && page.changes > changes && at(0)) {
                    return None;
                }
                if !page.can_go_forward {
                    return Some(self.fail("back worked, but forward is not possible afterwards"));
                }
                self.report
                    .push("back returned to the first page".to_string());
                self.stage = Stage::Forward {
                    changes: page.changes,
                };
                Some(Action::Forward)
            },
            Stage::Forward { changes } => {
                if !(page.loaded && page.changes > changes && at(1)) {
                    return None;
                }
                if !page.can_go_back {
                    return Some(self.fail("forward worked, but back is not possible afterwards"));
                }
                self.report
                    .push("forward returned to the second page".to_string());
                self.stage = Stage::Reload {
                    loads: page.loads,
                    title: page.title.clone(),
                };
                Some(Action::Reload)
            },
            Stage::Reload { loads, ref title } => {
                // The test pages put a new random number in their title each time they run, so
                // a reload shows as a new title as well as a new load.
                if !(page.loaded && page.loads > loads && at(1)) {
                    return None;
                }
                if page.title == *title {
                    return Some(self.fail(
                        "the page loaded again after the reload, but its title did not change",
                    ));
                }
                self.report.push(format!(
                    "reload ran the page again: {}",
                    page.title.as_deref().unwrap_or("(no title)")
                ));
                // The tour of the controls needs both Back and Forward to be possible, which
                // takes a third page in the history: the first page's address, typed again.
                let first = self.pages.as_ref().map(|pages| pages[0].clone())?;
                self.stage = Stage::Again { loads: page.loads };
                Some(Action::TypeAddress(first))
            },
            Stage::Welcome => {
                let drawn = frames > 0 && page.loaded && page.loads > 0;
                if !(drawn && self.shown == Some(StartPage::Welcome) && redraws >= SETTLE_REDRAWS) {
                    return None;
                }
                self.report.push(
                    "the welcome page opened; the engine was asked for about:blank only"
                        .to_string(),
                );
                self.stage = Stage::Tabbing { pressed: 1 };
                Some(Action::Key(press(Key::Tab)))
            },
            Stage::Tabbing { pressed } => {
                // The page is the one with the keyboard when it opens; each Tab goes on to the
                // next stop, and the last of them is "Continue".
                let last =
                    start_page::stops(StartPage::Welcome, start_page::Parts::default()).len();
                if focus != Focus::Stop(pressed - 1) {
                    return None;
                }
                if pressed < last {
                    self.stage = Stage::Tabbing {
                        pressed: pressed + 1,
                    };
                    return Some(Action::Key(press(Key::Tab)));
                }
                self.stage = Stage::Continued { since: None };
                Some(Action::Key(press(Key::Space)))
            },
            Stage::Continued { since } => {
                if self.shown != Some(StartPage::NewTab) {
                    return None;
                }
                let since = since.unwrap_or(redraws);
                if redraws < since + SETTLE_REDRAWS {
                    self.stage = Stage::Continued { since: Some(since) };
                    return None;
                }
                self.report.push(
                    "Continue (Tab, Tab, Tab, Space) opened the new tab page; the engine was \
                     still asked for about:blank only"
                        .to_string(),
                );
                // The check goes on to the report page (issue #291, rule NT2): its address is
                // typed on the new tab page, it is worked on as a person works on it, and left.
                // The engine must be asked for nothing, and report nothing, through all of it.
                self.stage = Stage::ReportOpen;
                Some(Action::TypeAddress(REPORT_ADDRESS.to_string()))
            },
            Stage::ReportOpen => {
                self.report_page.as_ref()?;
                if focus != Focus::Stop(0) {
                    return Some(self.fail(
                        "the report page opened, but the keyboard is not on its first stop \
                         (rule NK2)",
                    ));
                }
                self.report.push(
                    "the report page opened with the keyboard on \"What goes wrong?\"; the \
                     engine was still asked for about:blank only"
                        .to_string(),
                );
                self.stage = Stage::Report { step: 0 };
                Some(Action::Key(press(Key::Down)))
            },
            Stage::Report { step } => self.report_step(step, focus, redraws),
            Stage::Again { loads } => {
                if !(page.loaded && page.loads > loads && at(0)) {
                    return None;
                }
                self.report
                    .push("the first page's address, typed again, loaded".to_string());
                self.stage = Stage::BackAgain {
                    changes: page.changes,
                };
                Some(Action::Back)
            },
            Stage::BackAgain { changes } => {
                if !(page.loaded && page.changes > changes && at(1)) {
                    return None;
                }
                if !(page.can_go_back && page.can_go_forward) {
                    return Some(
                        self.fail(
                            "on the second of three pages, Back and Forward should both work",
                        ),
                    );
                }
                self.report.push(
                    "back from the third page: both Back and Forward are possible".to_string(),
                );
                self.stage = Stage::Tour {
                    index: 0,
                    pressed: None,
                };
                None
            },
            Stage::Tour { index, pressed } => {
                let steps = tour();
                let Some(step) = steps.get(index).copied() else {
                    // The tour is over. The address field has the keyboard now; the ring is
                    // looked at next.
                    self.stage = Stage::Ring {
                        index: 0,
                        asked: None,
                    };
                    return None;
                };
                let Some(since) = pressed else {
                    self.stage = Stage::Tour {
                        index,
                        pressed: Some(redraws),
                    };
                    return Some(Action::Key(step.key));
                };
                if focus != step.expect {
                    return Some(self.fail(&format!(
                        "{} should have moved the keyboard to {}, but it is on {}",
                        step.key.describe(),
                        describe(step.expect),
                        describe(focus)
                    )));
                }
                // The window is drawn a few times with the keyboard in its new place before
                // the picture is taken, so that the ring is in it.
                let shot = step.shot.and_then(|word| self.tour_shot(word));
                if shot.is_some() && (frames == 0 || redraws < since + SETTLE_REDRAWS) {
                    return None;
                }
                self.report.push(format!(
                    "{} moved the keyboard to {}",
                    step.key.describe(),
                    describe(step.expect)
                ));
                match shot {
                    Some(path) => {
                        self.stage = Stage::TourShot { index };
                        Some(Action::Screenshot(path))
                    },
                    None => {
                        self.stage = Stage::Tour {
                            index: index + 1,
                            pressed: None,
                        };
                        None
                    },
                }
            },
            Stage::TourShot { .. } | Stage::DownloadsShot { .. } | Stage::StopShot { .. } => None,
            Stage::Ring { index, asked } => {
                let Some((action, expect, drawn)) = ring_steps().get(index).cloned() else {
                    // The address field has the keyboard, and an assistive tool is to work on
                    // its text.
                    self.stage = Stage::Edit {
                        index: 0,
                        asked: None,
                    };
                    return None;
                };
                let Some((since, loads)) = asked else {
                    self.stage = Stage::Ring {
                        index,
                        asked: Some((redraws, page.loads)),
                    };
                    return Some(action);
                };
                let loaded = action != Action::Reload || (page.loaded && page.loads > loads);
                if !(loaded && focus == expect && self.rings == drawn) {
                    if redraws >= since + EDIT_PATIENCE {
                        return Some(self.fail(&format!(
                            "after {action:?} the keyboard should be on {} with the ring \
                             drawn: {drawn}; it is on {} with the ring drawn: {}",
                            describe(expect),
                            describe(focus),
                            self.rings
                        )));
                    }
                    return None;
                }
                self.report.push(format!(
                    "after {action:?} the keyboard is on {}, ring drawn: {drawn}",
                    describe(expect)
                ));
                self.stage = Stage::Ring {
                    index: index + 1,
                    asked: None,
                };
                None
            },
            Stage::Edit { index, asked } => {
                let restored = page.url.clone().unwrap_or_default();
                let steps = edits(&restored);
                let Some(step) = steps.get(index) else {
                    // The edits are over. The page's tree is looked at next, before any
                    // assistive tool has asked for it.
                    self.stage = Stage::NoTreeYet;
                    return None;
                };
                let Some(since) = asked else {
                    self.stage = Stage::Edit {
                        index,
                        asked: Some(redraws),
                    };
                    return Some(step.ask.clone());
                };
                let (address, caret) = self.field.clone().unwrap_or_default();
                let there = address == step.address &&
                    step.caret.is_none_or(|wanted| caret == Some(wanted)) &&
                    (focus == step.focus);
                if !there {
                    if redraws >= since + EDIT_PATIENCE {
                        return Some(self.fail(&format!(
                            "what an assistive tool asked of the address field did not show \
                             ({} redraws later): expected {} characters with the caret at {:?} \
                             and the keyboard on {}, found {} characters with the caret at \
                             {:?} and the keyboard on {}",
                            EDIT_PATIENCE,
                            field::length(&step.address),
                            step.caret,
                            describe(step.focus),
                            field::length(&address),
                            caret,
                            describe(focus)
                        )));
                    }
                    return None;
                }
                self.report.push(step.said.clone());
                self.stage = Stage::Edit {
                    index: index + 1,
                    asked: None,
                };
                None
            },
            Stage::NoTreeYet => {
                // Issue #119: with no assistive tool, the page's tree is not built.
                if self.tree_asked {
                    return Some(self.fail(
                        "an assistive tool asked for the window's tree before the check did, so \
                         the check cannot show that the page's tree is not built without one",
                    ));
                }
                if self.tree_updates != 0 {
                    return Some(self.fail(&format!(
                        "no assistive tool asked, and the engine built {} tree updates of the \
                         page",
                        self.tree_updates
                    )));
                }
                self.report.push(
                    "no assistive tool had asked, and the engine had built no tree of the page \
                     (0 updates)"
                        .to_owned(),
                );
                self.stage = Stage::TreeAsked { since: redraws };
                Some(Action::AssistiveToolAsks)
            },
            Stage::TreeAsked { since } => {
                let Some(tree) = self.tree.clone() else {
                    return self.wait_for_tree(since, redraws, "no tree of the page");
                };
                let found = tree.headings.iter().any(|heading| heading == JOIN_HEADING) &&
                    tree.links.iter().any(|link| link.name == JOIN_LINK);
                if !found {
                    return self.wait_for_tree(
                        since,
                        redraws,
                        &format!(
                            "headings {:?} and links {:?}",
                            tree.headings,
                            tree.links.iter().map(|link| &link.name).collect::<Vec<_>>()
                        ),
                    );
                }
                if !tree.breaches.is_empty() {
                    return Some(self.fail(&format!(
                        "what must not reach an assistive tool is in the tree: {}",
                        tree.breaches.join("; ")
                    )));
                }
                self.report.push(format!(
                    "an assistive tool asked, and the engine built the page's tree: the window's \
                     tree holds its {} headings ({}) and its {} links ({}), {} nodes in all, and \
                     none of {} is in any node",
                    tree.headings.len(),
                    tree.headings.join(", "),
                    tree.links.len(),
                    tree.links
                        .iter()
                        .map(|link| link.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    tree.kept,
                    FORBIDDEN.join(", ")
                ));
                self.stage = Stage::LinkFocused { since: redraws };
                Some(Action::AccessFocusLink(JOIN_LINK.to_owned()))
            },
            Stage::LinkFocused { since } => {
                let on_the_link = focus == Focus::Page &&
                    self.tree.as_ref().is_some_and(|tree| {
                        tree.focused_link
                            .as_ref()
                            .is_some_and(|link| link.name == JOIN_LINK)
                    });
                if !on_the_link {
                    return self.wait_for_tree(
                        since,
                        redraws,
                        &format!(
                            "the keyboard on {} (the reader says: {:?})",
                            describe(focus),
                            self.tree.as_ref().and_then(|tree| tree.focused.clone())
                        ),
                    );
                }
                self.report.push(format!(
                    "an assistive tool asked for the keyboard on the link {JOIN_LINK:?} of the \
                     page: the window says the page has it, and the reader's focus is that link"
                ));
                self.stage = Stage::LinkPressed { since: redraws };
                Some(Action::AccessPressLink(JOIN_LINK.to_owned()))
            },
            Stage::LinkPressed { since } => {
                let there = self
                    .pages
                    .as_ref()
                    .is_some_and(|pages| url == Some(pages[0].as_str()) && page.loaded);
                if !there {
                    return self.wait_for_tree(
                        since,
                        redraws,
                        &format!("the address {:?} instead of the other page's", url),
                    );
                }
                if let Some(tree) = &self.tree &&
                    !tree.breaches.is_empty()
                {
                    return Some(self.fail(&format!(
                        "what must not reach an assistive tool is in the tree: {}",
                        tree.breaches.join("; ")
                    )));
                }
                self.report.push(format!(
                    "an assistive tool pressed the link {JOIN_LINK:?}: the press reached the \
                     page, and the address changed to {}",
                    url.unwrap_or_default()
                ));
                // The screenshot is to show the address field with the keyboard in it, and a
                // panel of the window over the page.
                self.stage = Stage::Settle { redraws };
                Some(Action::FocusAddress)
            },
            Stage::Settle { redraws: since } => {
                if frames == 0 || redraws < since + SETTLE_REDRAWS {
                    return None;
                }
                match self.screenshot.clone() {
                    Some(path) => {
                        self.stage = Stage::Shot;
                        Some(Action::Screenshot(path))
                    },
                    None => {
                        self.stage = Stage::Done;
                        Some(Action::Finish(Ok(())))
                    },
                }
            },
            Stage::Shot | Stage::Done => None,
            Stage::Tabs { step, asked } => self.tabs_step(step, asked, redraws),
            Stage::Typing { step, asked } => self.typing_step(step, asked, redraws),
            Stage::Downloads { step, asked } => self.downloads_step(step, asked, redraws),
            Stage::Place { step, asked_at } => self.place_step(step, asked_at, redraws),
            Stage::Stop { step, asked_at } => self.stop_step(step, asked_at, redraws),
        }
    }

    /// Why the run must fail, if the engine was asked for, or reports, anything but the blank
    /// page. The window's own pages are drawn by the window; the engine's blank page stands
    /// behind them. Only a script made by [`Script::start_pages`] has this rule.
    fn network(&self, page: &PageState) -> Option<String> {
        if !self.blank_only || matches!(self.stage, Stage::Done) {
            return None;
        }
        if let Some(address) = self.requested.iter().find(|address| *address != BLANK) {
            return Some(format!(
                "the engine was asked to load {address}; opening a page of the window must \
                 ask it for {BLANK} only"
            ));
        }
        match page.url.as_deref() {
            Some(url) if url != BLANK => Some(format!(
                "the engine reports the address {url}; opening a page of the window must \
                 leave it on {BLANK}"
            )),
            _ => None,
        }
    }

    fn settle(&mut self, redraws: u64) -> Option<Action> {
        self.stage = Stage::Settle { redraws };
        None
    }

    fn fail(&mut self, message: &str) -> Action {
        self.stage = Stage::Done;
        Action::Finish(Err(message.to_string()))
    }

    /// Waits for the page's tree to show what the check looks for, for [`JOIN_PATIENCE`]
    /// redraws after `since`, and then fails and says what was found instead.
    fn wait_for_tree(&mut self, since: u64, redraws: u64, found: &str) -> Option<Action> {
        if redraws < since + JOIN_PATIENCE {
            return None;
        }
        Some(self.fail(&format!(
            "the page's tree did not show what an assistive tool asked of it ({JOIN_PATIENCE} \
             redraws later): found {found}"
        )))
    }
}
