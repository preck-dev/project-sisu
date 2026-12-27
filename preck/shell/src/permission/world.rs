// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules of the question, in one place and without a window: what happens to a request, what
//! each answer remembers, when an answer is taken back and what the panel says about it
//! (`docs/design/ux/permission-prompts.md`, sections 4 to 6 and 8).
//!
//! A [`World`] holds the tabs, what the person answered and what the clock says, and decides
//! every request that the engine hands the window ([`World::request`]). It knows nothing of
//! Iced, of the engine or of a file: time is a number that the caller sets ([`World::set_now`],
//! for the five seconds of a click and the half second of an answer) and a day
//! ([`World::set_today`], for the eight weeks), so the tables of the specification, which were
//! worked by a throwaway model, are unit tests of it (`tests.rs`, rule PT1).

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use super::date::Date;
use super::kind::{Feature, Form, Kind, Route};
use super::location::{Source, System};
use super::question::Question;
use crate::site::{Connection, Tls};
use crate::strings::permission as words;

/// How long a click or a key press on the page counts, in milliseconds (rule PG2).
pub const GESTURE_MS: u64 = 5000;
/// How long a click or a key press on the page counts for a read of the clipboard, in
/// milliseconds, **and a read uses it up** (rule PG10): the standard's transient activation,
/// which leaves its length to the browser, per document and consumed by use. A read that a click
/// causes is made in the click's own handler or soon after it, so this is much less than
/// [`GESTURE_MS`]: a page that reads in a timer four seconds after a click is refused. The first
/// process holds a content process to the same length (`preck_broker::READ_WINDOW`).
pub const CLIPBOARD_GESTURE_MS: u64 = 2000;
/// How long the two answers that allow wait after the question appears (rule PQ10).
pub const GUARD_MS: u64 = 500;
/// How often a question may be closed without an answer before the host may not ask again until
/// the browser is closed (rule PG7).
pub const DISMISSALS: u32 = 3;
/// The weeks after which an unused "Always allow" is taken back, unless the setting says
/// otherwise (rule PU2).
pub const TAKE_BACK_WEEKS: u32 = 8;

/// A tab, by the number the window gives it.
pub type TabId = u32;

/// The three answers (rule PA1).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Answer {
    Block,
    Once,
    Always,
}

impl Answer {
    /// The three, in the order they stand (rule PQ11).
    pub const ALL: [Answer; 3] = [Answer::Block, Answer::Once, Answer::Always];

    /// The words on the button.
    pub fn words(self) -> &'static str {
        match self {
            Answer::Block => words::ANSWER_BLOCK,
            Answer::Once => words::ANSWER_ONCE,
            Answer::Always => words::ANSWER_ALWAYS,
        }
    }

    /// Whether the answer allows: it waits half a second (rule PQ10).
    pub fn allows(self) -> bool {
        self != Answer::Block
    }

    /// What it says to the page: `true` for allowed.
    pub fn allowed(self) -> bool {
        self.allows()
    }
}

/// What is remembered in the profile for a host and a kind (rule PA8).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stored {
    Always,
    Block,
}

/// What is remembered for one host and one kind, however it is kept.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Remembered {
    /// "Block".
    Block,
    /// "Always allow".
    Always,
    /// "Allow this time", in this tab.
    Once,
}

/// A line of the profile's list of answers (rule PA8).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Saved {
    pub host: String,
    pub kind: Kind,
    pub answer: Stored,
    /// The day of last use: a day and not a time (rule PU5).
    pub last_use: Date,
    /// Where the position came from when this was answered, for the location (rule LO5 of
    /// `docs/design/location.md`). Only an "Always allow" is carried out for one source and no
    /// other; every other kind has the usual source, and means nothing by it.
    pub source: Source,
}

/// A note that an allowance was taken back, with the day it was (rule PU6).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TakenBack {
    pub host: String,
    pub kind: Kind,
    pub day: Date,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Entry {
    answer: Stored,
    last_use: Date,
    source: Source,
}

/// The host that a page of the web names, as the question names it: in lower case, with its port
/// if that is not the usual one (`localhost:3000`). Empty for a page that is not from a site.
pub fn named_host(address: &str) -> String {
    let Ok(url) = url::Url::parse(address.trim()) else {
        return String::new();
    };
    let url = match url.scheme() {
        "http" | "https" => url,
        "blob" => match url::Url::parse(url.path()) {
            Ok(maker) if matches!(maker.scheme(), "http" | "https") => maker,
            _ => return String::new(),
        },
        _ => return String::new(),
    };
    let Some(host) = url.host_str() else {
        return String::new();
    };
    match url.port() {
        Some(port) => format!("{}:{port}", host.to_ascii_lowercase()),
        None => host.to_ascii_lowercase(),
    }
}

/// The page that a tab shows, as far as a request is concerned.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    /// The host the question names and the answers are for (rule PA2).
    pub host: String,
    pub address: String,
    pub tls: Tls,
    /// A private window (rule PA9). The window has none yet; the rules are here for the day it
    /// has, and their tables are tested.
    pub private: bool,
}

impl Page {
    /// The page at `address`, loaded over a connection that was checked.
    pub fn at(address: &str) -> Page {
        Page {
            host: named_host(address),
            address: address.to_owned(),
            tls: Tls::Checked,
            private: false,
        }
    }

    /// An encrypted page of this host.
    pub fn https(host: &str) -> Page {
        Page {
            host: host.to_owned(),
            address: format!("https://{host}/"),
            tls: Tls::Checked,
            private: false,
        }
    }

    /// The same, in a private window.
    pub fn in_private_window(mut self) -> Page {
        self.private = true;
        self
    }

    fn connection(&self) -> Connection {
        Connection::of(&self.address, self.tls, false)
    }
}

/// What happens to a request (rules PQ2, PQ7, PQ8, PG1 to PG7, PA5, PA6).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// The question is shown, for these kinds.
    Question(Vec<Kind>),
    /// It joins the question that is open: one answer serves both (rule PQ8).
    Joins,
    /// It waits behind the question that is open (rule PQ8).
    Waits,
    /// Allowed without a question.
    Allowed,
    /// Refused without a question: blocked. The label "Location blocked" stands beside the
    /// site button if the request followed a click or key press (rule PA6).
    Blocked { label: Option<String> },
    /// Refused without a question: the browser does not offer it.
    NotOffered,
    /// Refused without a question: the setting says that no site may ask for it.
    SettingBlocks,
    /// Refused without a question: the connection is not secure (rule PQ7).
    NotSecure,
    /// Refused without a question: the page is not from a site (rule PQ7).
    NotASite,
    /// Refused quietly: no click or key press on the page in the last five seconds (PG3).
    NoGesture,
    /// Refused quietly: the tab is not in front (PG4).
    Background,
    /// Refused quietly: this document's question was closed without an answer (PG6).
    ClosedHere,
    /// Refused quietly: closed without an answer three times since the browser started (PG7).
    ClosedOften,
    /// Refused quietly, and not counted: the request is of a document that is not the page on
    /// screen any more, a new page having replaced it (rule PQ7). Nothing is shown for it.
    NotThePage,
    /// Refused without a question: a frame of another host asks, and the engine does not say
    /// whether the page passed the kind on to it (rule PQ7).
    FrameOfAnotherHost,
    /// Refused this once: a read needs a click or key press just before it (rule PG9).
    AllowedNoGesture,
    /// Refused this once: a page can start the camera or the microphone only in front (PA5).
    AllowedBackground,
    /// Refused this once: stopped by the person, and no click or key press since (PI6).
    AllowedStopped,
}

impl Outcome {
    /// The words of the tables of the specification for what happens.
    pub fn text(&self) -> String {
        match self {
            Outcome::Question(_) => "The question is shown".to_owned(),
            Outcome::Joins => "Joins the question that is open".to_owned(),
            Outcome::Waits => "Waits: another question is open in this tab".to_owned(),
            Outcome::Allowed => "Allowed without a question".to_owned(),
            Outcome::Blocked { .. } => "Refused without a question: blocked".to_owned(),
            Outcome::NotOffered => "Refused without a question: not offered".to_owned(),
            Outcome::SettingBlocks => {
                "Refused without a question: no site may ask for this".to_owned()
            },
            Outcome::NotSecure => {
                "Refused without a question: the connection is not secure".to_owned()
            },
            Outcome::NotASite => {
                "Refused without a question: the page is not from a site".to_owned()
            },
            Outcome::NoGesture => format!(
                "Refused quietly: no click or key press on the page in the last {} seconds (for a read of the clipboard: in the last {}, and one that no earlier read used)",
                GESTURE_MS / 1000,
                CLIPBOARD_GESTURE_MS / 1000
            ),
            Outcome::Background => "Refused quietly: the tab is not in front".to_owned(),
            Outcome::ClosedHere => {
                "Refused quietly: this page's question was already closed without an answer"
                    .to_owned()
            },
            Outcome::ClosedOften => format!(
                "Refused quietly: closed without an answer {DISMISSALS} times since the browser was started"
            ),
            Outcome::NotThePage => {
                "Refused quietly: the request is not of the page on screen".to_owned()
            },
            Outcome::FrameOfAnotherHost => {
                "Refused without a question: a frame of another host".to_owned()
            },
            Outcome::AllowedNoGesture => format!(
                "Refused this once: a read needs a click or key press in the last {} seconds that no earlier read used, also when it is allowed",
                CLIPBOARD_GESTURE_MS / 1000
            ),
            Outcome::AllowedBackground => {
                "Refused this once: a page can start only while its tab is in front".to_owned()
            },
            Outcome::AllowedStopped => {
                "Refused this once: stopped by the person, and no click or key press since"
                    .to_owned()
            },
        }
    }

    /// Whether the page gets what it asked for.
    pub fn is_allowed(&self) -> bool {
        matches!(self, Outcome::Allowed)
    }

    /// Whether the refusal is quiet, so that the panel has a row "asked, not answered" (rule
    /// PL4).
    pub fn is_quiet(&self) -> bool {
        matches!(
            self,
            Outcome::NoGesture | Outcome::Background | Outcome::ClosedHere | Outcome::ClosedOften
        )
    }
}

/// How a question ended, and what the next one is, if one was waiting.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Closed {
    /// The kinds of the question that ended.
    pub kinds: Vec<Kind>,
    /// The kinds of the question that was waiting, and is open now (rule PQ8).
    pub next: Option<Vec<Kind>>,
}

/// What a row of the panel says (rule PL2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowState {
    /// In use now, with "Stop".
    InUse,
    /// Remembered: with "Remove".
    Remembered(Remembered),
    /// A request was refused quietly, or a question closed: with "Show the question".
    Asked,
    /// An allowance was taken back: with "Show the question".
    TakenBack,
}

/// A row of the section "What this site may do" (rule PL1).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RowFacts {
    pub kind: Kind,
    pub state: RowState,
}

impl RowFacts {
    /// What the row says: its beginning and its state (section 8.2).
    pub fn texts(&self, weeks: u32) -> (String, String) {
        let state = match self.state {
            RowState::InUse => words::STATE_IN_USE.to_owned(),
            RowState::Remembered(Remembered::Always) => words::STATE_ALWAYS.to_owned(),
            RowState::Remembered(Remembered::Once) => words::STATE_ONCE.to_owned(),
            RowState::Remembered(Remembered::Block) => words::STATE_BLOCK.to_owned(),
            RowState::Asked => words::STATE_ASKED.to_owned(),
            RowState::TakenBack => {
                words::fill(words::STATE_TAKEN_BACK, &[("weeks", &weeks.to_string())])
            },
        };
        (self.kind.row().to_owned(), state)
    }

    /// The words of the row's one button.
    pub fn button(&self) -> &'static str {
        match self.state {
            RowState::InUse => words::STOP,
            RowState::Remembered(_) => words::BTN_REMOVE,
            RowState::Asked | RowState::TakenBack => words::BTN_SHOW,
        }
    }
}

#[derive(Debug)]
struct Tab {
    page: Page,
    front: bool,
    /// The click or key press on the page, as the time `set_now` gave (rule PG5). None until
    /// there has been one in this document.
    gesture_at: Option<u64>,
    /// Whether a read of the clipboard has used the click or key press up (rule PG10). A new click
    /// or key press is a new activation.
    read_used: bool,
    /// The kinds whose question was closed without an answer in this document (rule PG6).
    closed_here: BTreeSet<Kind>,
    /// The kinds whose request was refused quietly, or whose question was closed, in this
    /// document: the rows "asked, not answered" (rule PL4).
    asked: BTreeSet<Kind>,
    /// The kinds that a blocked request, after a click, put the label for (rule PA6).
    blocked_label: Option<Vec<Kind>>,
    /// Kinds stopped by the person: a new start needs a new click (rule PI6).
    stopped: BTreeSet<Kind>,
    in_use: BTreeSet<Kind>,
    open: Option<Vec<Kind>>,
    waiting: VecDeque<Vec<Kind>>,
}

impl Tab {
    fn new(page: Page, front: bool) -> Tab {
        Tab {
            page,
            front,
            gesture_at: None,
            read_used: false,
            closed_here: BTreeSet::new(),
            asked: BTreeSet::new(),
            blocked_label: None,
            stopped: BTreeSet::new(),
            in_use: BTreeSet::new(),
            open: None,
            waiting: VecDeque::new(),
        }
    }

    /// A new document has had no click or key press yet, and nothing has been asked of it.
    fn new_document(&mut self) -> Option<Vec<Kind>> {
        self.gesture_at = None;
        self.read_used = false;
        self.closed_here.clear();
        self.asked.clear();
        self.blocked_label = None;
        self.stopped.clear();
        self.in_use.clear();
        self.waiting.clear();
        self.open.take()
    }
}

/// What was answered to sites: what every window of a profile reads and writes.
#[derive(Clone, Debug, Default)]
pub struct Kept(Rc<RefCell<Store>>);

impl Kept {
    /// The last private window was closed (rule PA9).
    pub(super) fn forget_private(&self) {
        let mut store = self.0.borrow_mut();
        store.private_kept.clear();
        store.dismissals.retain(|(private, _, _), _| !private);
    }
}

#[derive(Debug, Default)]
struct Store {
    /// The profile: "Block" and "Always allow" of ordinary windows.
    kept: BTreeMap<(String, Kind), Entry>,
    taken_back: BTreeMap<(String, Kind), Date>,
    /// Memory: what was answered in private windows (rule PA9).
    private_kept: BTreeMap<(String, Kind), Entry>,
    /// Memory: how often a question was closed without an answer, for private or not, host,
    /// kind (rule PG7).
    dismissals: BTreeMap<(bool, String, Kind), u32>,
}

/// A tab on its way from the world of one window to that of another.
#[derive(Debug)]
pub struct MovedTab {
    tab: Tab,
    once: Vec<(String, Kind, Source)>,
}

/// The tabs, the answers and the clocks.
#[derive(Debug)]
pub struct World {
    today: Date,
    now: u64,
    weeks: u32,
    /// The kinds that have a question in this build (rule PQ3).
    offered: Vec<Kind>,
    /// The kinds that the setting says no site may ask for (section 16).
    no_ask: BTreeSet<Kind>,
    answers: Kept,
    /// Memory: "Allow this time", for a tab, a host and a kind (rule PA4), with the source that
    /// the position came from when it was given (rule LO5).
    once: BTreeMap<(TabId, String, Kind), Source>,
    tabs: BTreeMap<TabId, Tab>,
    /// The place that the person chose, as the question shows it (rule LQ1): one for every tab.
    place: Option<String>,
    /// Where the position comes from now (rule LO1), and the system whose service that is, if
    /// the source is the system's (rule LS2: the question says it in the words of the system).
    source: Source,
    system: Option<System>,
    /// What the profile holds changed since [`World::take_changed`] was last asked.
    changed: bool,
}

impl World {
    /// A world in which these kinds have a question, on the day `today`.
    pub fn new(offered: &[Kind], today: Date) -> World {
        World {
            today,
            now: 0,
            weeks: TAKE_BACK_WEEKS,
            offered: offered.to_vec(),
            no_ask: BTreeSet::new(),
            answers: Kept::default(),
            once: BTreeMap::new(),
            tabs: BTreeMap::new(),
            place: None,
            source: Source::Place,
            system: None,
            changed: false,
        }
    }

    /// Reads and writes these answers instead of its own.
    pub fn share(&mut self, answers: Kept) {
        self.answers = answers;
    }

    /// Where the position comes from (rule LO1), and for the system's service, which system's it
    /// is (rule LS2). An allowing answer holds for the source it was given under (rule LO5): for
    /// asking, a site that was allowed under the other source is as a site with no answer, and
    /// is asked again, with the other line. What the answer was is not deleted: it holds again
    /// if the setting is changed back, until an answer given now takes its place. "Block" holds
    /// under both. Whatever was in use under the old source is not any more (rule LO5: a page
    /// that watches is told nothing more, as after "Stop"). Returns whether the source changed.
    pub fn set_source(&mut self, source: Source, system: Option<System>) -> bool {
        self.system = system;
        if self.source == source {
            return false;
        }
        self.source = source;
        for tab in self.tabs.values_mut() {
            tab.in_use.remove(&Kind::Location);
        }
        true
    }

    /// Where the position comes from now.
    pub fn source(&self) -> Source {
        self.source
    }

    /// Whether an allowing answer that was given under `source` is carried out now (rule LO5).
    /// Only the location has a source.
    fn holds(&self, kind: Kind, source: Source) -> bool {
        kind != Kind::Location || source == self.source
    }

    /// The place that the person chose, as it is shown in the question for the location (rule
    /// LQ1), or none. The line of a question that is open changes with it.
    pub fn set_place(&mut self, place: Option<String>) {
        self.place = place;
    }

    /// The place as the question shows it.
    pub fn place(&self) -> Option<&str> {
        self.place.as_deref()
    }

    pub fn today(&self) -> Date {
        self.today
    }

    pub fn weeks(&self) -> u32 {
        self.weeks
    }

    /// The length of rule PU9, from the setting.
    pub fn set_weeks(&mut self, weeks: u32) {
        self.weeks = weeks.max(1);
    }

    /// The kinds that no site may ask for (the setting of each kind, section 16).
    pub fn set_no_ask(&mut self, kinds: &[Kind]) {
        self.no_ask = kinds.iter().copied().collect();
    }

    pub fn offers(&self, kind: Kind) -> bool {
        self.offered.contains(&kind)
    }

    /// The clock for clicks and answers, in milliseconds from any starting point.
    pub fn set_now(&mut self, milliseconds: u64) {
        self.now = milliseconds;
    }

    pub fn wait(&mut self, milliseconds: u64) {
        self.now += milliseconds;
    }

    /// The day changed: what has gone unused for long enough is taken back (rule PU4).
    pub fn set_today(&mut self, today: Date) -> Vec<(String, Kind)> {
        self.today = today;
        self.take_back()
    }

    /// Whether what the profile holds changed since this was last asked.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    // ---------- tabs ----------

    /// A tab shows a page; it is in front if `front`, and the others of the same sort are not
    /// (rule PG4).
    pub fn open_tab(&mut self, id: TabId, page: Page, front: bool) {
        let private = page.private;
        self.tabs.insert(id, Tab::new(page, front));
        if front {
            for (other, tab) in &mut self.tabs {
                if *other != id && tab.page.private == private {
                    tab.front = false;
                }
            }
        }
        self.visit(id);
    }

    /// The tab shows another page, or the same one: its document is replaced. "Allow this time"
    /// ends if the host is another (rule PA4); every use ends (rule PI10). Returns the kinds of
    /// the question that was open, which is closed with the document (rule PQ9).
    pub fn navigate(&mut self, id: TabId, page: Page) -> Option<Vec<Kind>> {
        self.set_page(id, page);
        self.new_document(id)
    }

    /// The same page again.
    pub fn reload(&mut self, id: TabId) -> Option<Vec<Kind>> {
        self.new_document(id)
    }

    /// A new document starts in the tab: nothing is remembered of the old one, and its question
    /// closes with it (rules PQ9, PG6).
    pub fn new_document(&mut self, id: TabId) -> Option<Vec<Kind>> {
        let closed = self.tabs.get_mut(&id).and_then(Tab::new_document);
        self.visit(id);
        closed
    }

    /// The tab shows this page now, and the document is the same or was replaced already. If the
    /// host is another, "Allow this time" for the old one ends (rule PA4).
    pub fn set_page(&mut self, id: TabId, page: Page) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        if tab.page.host != page.host {
            self.once.retain(|(tab_id, _, _), _| *tab_id != id);
        }
        tab.page = page;
        self.visit(id);
    }

    /// Takes a tab out, with what it was allowed for "this time", to be put into the world of
    /// another window. The answers of a private window stay: its tab has not ended.
    pub fn take_tab(&mut self, id: TabId) -> Option<MovedTab> {
        let tab = self.tabs.remove(&id)?;
        let mut once = Vec::new();
        self.once.retain(|(tab_id, host, kind), source| {
            let kept = *tab_id != id;
            if !kept {
                once.push((host.clone(), *kind, *source));
            }
            kept
        });
        Some(MovedTab { tab, once })
    }

    /// Puts a tab of another window's world in, behind, under the number `id`. A click or key
    /// press on it was timed by the other window's clock and counts no more.
    pub fn put_tab(&mut self, id: TabId, mut moved: MovedTab) {
        moved.tab.front = false;
        moved.tab.gesture_at = None;
        self.tabs.insert(id, moved.tab);
        for (host, kind, source) in moved.once {
            self.once.insert((id, host, kind), source);
        }
    }

    pub fn close_tab(&mut self, id: TabId) {
        let Some(tab) = self.tabs.remove(&id) else {
            return;
        };
        self.once.retain(|(tab_id, _, _), _| *tab_id != id);
        // Rule PA9: the last private window takes the private answers with it.
        if tab.page.private && !self.tabs.values().any(|other| other.page.private) {
            self.answers.0.borrow_mut().private_kept.clear();
            self.answers
                .0
                .borrow_mut()
                .dismissals
                .retain(|(private, _, _), _| !private);
        }
    }

    /// The browser is closed and started again: what lives in memory is gone (rules PA4, PG7),
    /// and what has not been used for long enough is taken back before any page is loaded.
    pub fn restart(&mut self) {
        self.tabs.clear();
        self.once.clear();
        self.answers.0.borrow_mut().private_kept.clear();
        self.answers.0.borrow_mut().dismissals.clear();
        self.now = 0;
        self.take_back();
    }

    pub fn bring_to_front(&mut self, id: TabId) {
        let Some(private) = self.tabs.get(&id).map(|tab| tab.page.private) else {
            return;
        };
        for (other, tab) in &mut self.tabs {
            if tab.page.private == private {
                tab.front = *other == id;
            }
        }
        self.visit(id);
    }

    /// Whether the tab is in front, which decides where a request is refused quietly (rule PG4):
    /// a tab is behind while the window shows one of its own pages in the place of the engine's
    /// page.
    pub fn set_front(&mut self, id: TabId, front: bool) -> bool {
        let Some(tab) = self.tabs.get(&id) else {
            return false;
        };
        if tab.front == front {
            return false;
        }
        if front {
            self.bring_to_front(id);
        } else if let Some(tab) = self.tabs.get_mut(&id) {
            tab.front = false;
        }
        true
    }

    /// The host of the page that the tab shows.
    pub fn page_host(&self, id: TabId) -> Option<String> {
        self.tabs.get(&id).map(|tab| tab.page.host.clone())
    }

    /// Whether the tab is in front.
    pub fn is_front(&self, id: TabId) -> bool {
        self.tabs.get(&id).is_some_and(|tab| tab.front)
    }

    /// Rule PU3: for notifications an open page of the host counts as use.
    fn visit(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get(&id) else {
            return;
        };
        if tab.page.private || !tab.front {
            return;
        }
        let key = (tab.page.host.clone(), Kind::Notifications);
        if let Some(entry) = self.answers.0.borrow_mut().kept.get_mut(&key) &&
            entry.answer == Stored::Always &&
            entry.last_use != self.today
        {
            entry.last_use = self.today;
            self.changed = true;
        }
    }

    // ---------- a click, a request, an answer ----------

    /// A click, or a key press, on the page of this tab (rule PG1). Ends the wait that "Stop"
    /// made (rule PI6).
    pub fn click(&mut self, id: TabId) {
        let now = self.now;
        if let Some(tab) = self.tabs.get_mut(&id) {
            tab.gesture_at = Some(now);
            tab.read_used = false;
            tab.stopped.clear();
        }
    }

    fn has_gesture(&self, tab: &Tab) -> bool {
        tab.gesture_at
            .is_some_and(|at| self.now.saturating_sub(at) < GESTURE_MS)
    }

    /// Whether the click or key press on the page can be used by a read of the clipboard: it is
    /// no older than [`CLIPBOARD_GESTURE_MS`] and no read has used it (rule PG10).
    fn has_read_activation(&self, tab: &Tab) -> bool {
        !tab.read_used &&
            tab.gesture_at
                .is_some_and(|at| self.now.saturating_sub(at) < CLIPBOARD_GESTURE_MS)
    }

    fn store(&self, private: bool) -> Ref<'_, BTreeMap<(String, Kind), Entry>> {
        Ref::map(self.answers.0.borrow(), |answers| {
            if private {
                &answers.private_kept
            } else {
                &answers.kept
            }
        })
    }

    /// What is remembered for the page of this tab and one kind (rule PA2).
    pub fn remembered(&self, id: TabId, kind: Kind) -> Option<Remembered> {
        let tab = self.tabs.get(&id)?;
        self.remembered_in(id, tab, kind)
    }

    fn remembered_in(&self, id: TabId, tab: &Tab, kind: Kind) -> Option<Remembered> {
        let key = (tab.page.host.clone(), kind);
        if let Some(entry) = self.store(tab.page.private).get(&key) {
            match entry.answer {
                Stored::Block => return Some(Remembered::Block),
                // An allowance that was given under the other source of the position is not
                // carried out (rule LO5): the site is as one with no answer, and the answer is
                // still there for the day the setting is changed back.
                Stored::Always if self.holds(kind, entry.source) => {
                    return Some(Remembered::Always);
                },
                Stored::Always => {},
            }
        }
        self.once
            .get(&(id, tab.page.host.clone(), kind))
            .is_some_and(|source| self.holds(kind, *source))
            .then_some(Remembered::Once)
    }

    /// A request of the engine's own list (section 3.4): the kind it comes to, and what the
    /// component does with it.
    pub fn request_feature(&mut self, id: TabId, feature: Feature) -> Outcome {
        match feature.route() {
            Route::Ask(kind) => self.request(id, &[kind]),
            Route::Allow => {
                if self.is_front(id) {
                    Outcome::Allowed
                } else {
                    Outcome::Background
                }
            },
            Route::Refuse => Outcome::NotOffered,
        }
    }

    /// What happens to a request for these kinds, from the page of the tab (a request for the
    /// camera and the microphone together has both). Rules PQ2, PQ7, PQ8, PG1 to PG7, PG10, PA5,
    /// PA6.
    pub fn request(&mut self, id: TabId, kinds: &[Kind]) -> Outcome {
        let outcome = self.decide(id, kinds);
        // A read of the clipboard that got what the click or key press is for (it is allowed, or
        // its question was put) uses the click or key press up (rule PG10). A read that was
        // refused for another reason, or only waits, does not.
        if kinds.contains(&Kind::Clipboard) &&
            matches!(
                outcome,
                Outcome::Allowed | Outcome::Question(_) | Outcome::Joins | Outcome::Waits
            ) &&
            let Some(tab) = self.tabs.get_mut(&id)
        {
            tab.read_used = true;
        }
        outcome
    }

    /// A read of the clipboard by the page of the tab that the engine has refused already, for
    /// want of an act of the user (rule PG10, held to it by the first process when the pages run
    /// in content processes). The rules take it as a read with no click or key press, whatever
    /// the window saw: it gets no question and nothing is allowed. The window's own click is not
    /// used up.
    pub fn refused_read(&mut self, id: TabId) -> Outcome {
        let Some(used) = self.tabs.get(&id).map(|tab| tab.read_used) else {
            return Outcome::NotASite;
        };
        self.set_read_used(id, true);
        let outcome = self.decide(id, &[Kind::Clipboard]);
        self.set_read_used(id, used);
        outcome
    }

    fn set_read_used(&mut self, id: TabId, used: bool) {
        if let Some(tab) = self.tabs.get_mut(&id) {
            tab.read_used = used;
        }
    }

    fn decide(&mut self, id: TabId, kinds: &[Kind]) -> Outcome {
        if kinds.is_empty() || kinds.iter().any(|kind| !self.offers(*kind)) {
            return Outcome::NotOffered;
        }
        if kinds.iter().any(|kind| self.no_ask.contains(kind)) {
            return Outcome::SettingBlocks;
        }
        let Some(tab) = self.tabs.get(&id) else {
            return Outcome::NotASite;
        };
        // Rule PQ7: who may ask at all.
        match tab.page.connection() {
            Connection::Encrypted | Connection::ThisComputer => {},
            Connection::NotEncrypted | Connection::Unverified | Connection::Weak => {
                return Outcome::NotSecure;
            },
            Connection::File |
            Connection::Browser |
            Connection::Data |
            Connection::UnknownMaker |
            Connection::Failed => return Outcome::NotASite,
        }
        let states: Vec<Option<Remembered>> = kinds
            .iter()
            .map(|kind| self.remembered_in(id, tab, *kind))
            .collect();
        // A read of the clipboard needs a click or key press that no earlier read used and that is
        // no older than `CLIPBOARD_GESTURE_MS` (rule PG10); every other kind needs one in the
        // last `GESTURE_MS` (rule PG2).
        let has_gesture = if kinds.contains(&Kind::Clipboard) {
            self.has_read_activation(tab)
        } else {
            self.has_gesture(tab)
        };
        // Rule PA6: one blocked kind refuses the whole request.
        if states.contains(&Some(Remembered::Block)) {
            let blocked: Vec<Kind> = kinds
                .iter()
                .zip(&states)
                .filter(|(_, state)| **state == Some(Remembered::Block))
                .map(|(kind, _)| *kind)
                .collect();
            let tab = self.tabs.get_mut(&id).expect("the tab was found above");
            if has_gesture {
                tab.blocked_label = Some(blocked);
            }
            let label = tab.blocked_label.as_deref().map(blocked_label);
            return Outcome::Blocked { label };
        }
        let open: Vec<Kind> = kinds
            .iter()
            .zip(&states)
            .filter(|(_, state)| state.is_none())
            .map(|(kind, _)| *kind)
            .collect();
        if open.is_empty() {
            // Rule PA5: allowed, within the limits that hold for every allowance.
            if kinds.iter().any(|kind| kind.needs_gesture_each_time()) && !has_gesture {
                return Outcome::AllowedNoGesture;
            }
            if kinds.iter().any(|kind| tab.stopped.contains(kind)) {
                return Outcome::AllowedStopped;
            }
            if kinds.iter().any(|kind| kind.starts_only_in_front()) && !tab.front {
                return Outcome::AllowedBackground;
            }
            return Outcome::Allowed;
        }
        // From here on a question would be needed for the kinds in `open`.
        let quiet = |world: &mut World, outcome: Outcome| {
            if let Some(tab) = world.tabs.get_mut(&id) {
                tab.asked.extend(open.iter().copied());
            }
            outcome
        };
        if !tab.front {
            return quiet(self, Outcome::Background);
        }
        if !has_gesture {
            return quiet(self, Outcome::NoGesture);
        }
        if open.iter().any(|kind| tab.closed_here.contains(kind)) {
            return quiet(self, Outcome::ClosedHere);
        }
        let private = tab.page.private;
        let host = tab.page.host.clone();
        if open.iter().any(|kind| {
            self.answers
                .0
                .borrow()
                .dismissals
                .get(&(private, host.clone(), *kind))
                .copied()
                .unwrap_or(0) >=
                DISMISSALS
        }) {
            return quiet(self, Outcome::ClosedOften);
        }
        let tab = self.tabs.get_mut(&id).expect("the tab was found above");
        if let Some(shown) = &tab.open {
            // Rule PQ8: one question at a time.
            if open.iter().all(|kind| shown.contains(kind)) {
                return Outcome::Joins;
            }
            if tab
                .waiting
                .iter()
                .any(|waits| open.iter().all(|kind| waits.contains(kind)))
            {
                return Outcome::Joins;
            }
            tab.waiting.push_back(open);
            return Outcome::Waits;
        }
        for kind in &open {
            tab.asked.remove(kind);
        }
        tab.open = Some(open.clone());
        Outcome::Question(open)
    }

    /// The question that is open in the tab, if one is.
    pub fn open_kinds(&self, id: TabId) -> Option<&[Kind]> {
        self.tabs.get(&id)?.open.as_deref()
    }

    /// The question that is open in the tab, with its words (rules PQ4, PQ5).
    pub fn question(&self, id: TabId) -> Option<Question> {
        let tab = self.tabs.get(&id)?;
        let kinds = tab.open.as_deref()?;
        let host = &tab.page.host;
        let taken_back = !tab.page.private &&
            kinds.iter().any(|kind| {
                let answers = self.answers.0.borrow();
                answers.taken_back.contains_key(&(host.clone(), *kind))
            });
        Some(Question::for_source(
            kinds,
            host,
            tab.page.private,
            taken_back.then_some(self.weeks),
            self.place.as_deref(),
            (self.source == Source::System)
                .then_some(self.system)
                .flatten(),
        ))
    }

    fn next_question(tab: &mut Tab) -> Option<Vec<Kind>> {
        tab.open = tab.waiting.pop_front();
        // A question that waited is shown although its click is older by now (rule PQ8).
        tab.open.clone()
    }

    /// One of the three answers (rules PA1 to PA5). Does nothing if no question is open.
    pub fn answer(&mut self, id: TabId, answer: Answer) -> Option<Closed> {
        let today = self.today;
        let tab = self.tabs.get_mut(&id)?;
        let kinds = tab.open.clone()?;
        let host = tab.page.host.clone();
        let private = tab.page.private;
        let source = self.source;
        for kind in &kinds {
            tab.asked.remove(kind);
            let key = (host.clone(), *kind);
            match answer {
                Answer::Once => {
                    // An answer given now takes the place of the one that was waiting for its
                    // source, whatever that was (rule LO5).
                    let mut answers = self.answers.0.borrow_mut();
                    let store = if private {
                        &mut answers.private_kept
                    } else {
                        &mut answers.kept
                    };
                    if *kind == Kind::Location &&
                        store.get(&key).is_some_and(|entry| entry.source != source)
                    {
                        store.remove(&key);
                        if !private {
                            self.changed = true;
                        }
                    }
                    self.once.insert((id, host.clone(), *kind), source);
                },
                Answer::Block | Answer::Always => {
                    let entry = Entry {
                        answer: if answer == Answer::Always {
                            Stored::Always
                        } else {
                            Stored::Block
                        },
                        last_use: today,
                        source,
                    };
                    if private {
                        let mut answers = self.answers.0.borrow_mut();
                        answers.private_kept.insert(key.clone(), entry);
                    } else {
                        let mut answers = self.answers.0.borrow_mut();
                        answers.kept.insert(key.clone(), entry);
                        self.changed = true;
                    }
                },
            }
            if !private &&
                self.answers
                    .0
                    .borrow_mut()
                    .taken_back
                    .remove(&key)
                    .is_some()
            {
                self.changed = true;
            }
            self.answers
                .0
                .borrow_mut()
                .dismissals
                .remove(&(private, host.clone(), *kind));
        }
        let tab = self.tabs.get_mut(&id)?;
        let next = World::next_question(tab);
        Some(Closed { kinds, next })
    }

    /// The question is closed without an answer (rules PA7, PG6, PG7): nothing is remembered but
    /// a count in memory.
    pub fn dismiss(&mut self, id: TabId) -> Option<Closed> {
        let tab = self.tabs.get_mut(&id)?;
        let kinds = tab.open.clone()?;
        let host = tab.page.host.clone();
        let private = tab.page.private;
        for kind in &kinds {
            tab.closed_here.insert(*kind);
            tab.asked.insert(*kind);
            *self
                .answers
                .0
                .borrow_mut()
                .dismissals
                .entry((private, host.clone(), *kind))
                .or_insert(0) += 1;
        }
        let next = World::next_question(tab);
        Some(Closed { kinds, next })
    }

    /// "Remove" in the panel forgets the answer for this host and this kind, in every tab, and
    /// stops the use (rule PL3).
    pub fn remove(&mut self, id: TabId, kind: Kind) {
        let Some(tab) = self.tabs.get(&id) else {
            return;
        };
        let host = tab.page.host.clone();
        let private = tab.page.private;
        let key = (host.clone(), kind);
        if private {
            self.answers.0.borrow_mut().private_kept.remove(&key);
        } else if self.answers.0.borrow_mut().kept.remove(&key).is_some() {
            self.changed = true;
        }
        self.once.remove(&(id, host.clone(), kind));
        // The answer was given for this tab and no other, but "Remove" is for the host.
        self.once
            .retain(|(_, once_host, once_kind), _| !(once_host == &host && *once_kind == kind));
        if !private &&
            self.answers
                .0
                .borrow_mut()
                .taken_back
                .remove(&key)
                .is_some()
        {
            self.changed = true;
        }
        for other in self.tabs.values_mut() {
            if other.page.host == host && other.page.private == private {
                other.in_use.remove(&kind);
                if other
                    .blocked_label
                    .as_ref()
                    .is_some_and(|kinds| kinds.contains(&kind))
                {
                    other.blocked_label = None;
                }
            }
        }
    }

    /// "Show the question" in the panel (rules PL4, PQ13, PG8): needs no click on the page.
    /// Returns the kinds of the question that opened, or `None` if another is open (this one
    /// waits behind it) or there is nothing to ask.
    pub fn show_question(&mut self, id: TabId, kind: Kind) -> Option<Vec<Kind>> {
        if !self.offers(kind) || self.remembered(id, kind).is_some() {
            return None;
        }
        let tab = self.tabs.get_mut(&id)?;
        tab.asked.remove(&kind);
        if tab.open.is_some() {
            if !tab.waiting.iter().any(|waits| waits.contains(&kind)) {
                tab.waiting.push_back(vec![kind]);
            }
            return None;
        }
        tab.open = Some(vec![kind]);
        Some(vec![kind])
    }

    // ---------- use, "Stop" ----------

    /// A page of the tab was given what it asked for: pictures, sound, a position, the
    /// clipboard's text. That is use (rule PU3), and it is the day that is kept.
    pub fn used(&mut self, id: TabId, kinds: &[Kind]) {
        let Some(tab) = self.tabs.get(&id) else {
            return;
        };
        if tab.page.private {
            return;
        }
        let host = tab.page.host.clone();
        let source = self.source;
        let mut answers = self.answers.0.borrow_mut();
        for kind in kinds {
            if let Some(entry) = answers.kept.get_mut(&(host.clone(), *kind)) &&
                entry.answer == Stored::Always &&
                (*kind != Kind::Location || entry.source == source) &&
                entry.last_use != self.today
            {
                entry.last_use = self.today;
                self.changed = true;
            }
        }
    }

    /// The page starts using something: a request, and then a use (rule PI1).
    pub fn start(&mut self, id: TabId, kinds: &[Kind]) -> Outcome {
        let outcome = self.request(id, kinds);
        if outcome != Outcome::Allowed {
            return outcome;
        }
        self.used(id, kinds);
        if let Some(tab) = self.tabs.get_mut(&id) {
            tab.in_use
                .extend(kinds.iter().copied().filter(|kind| kind.can_be_in_use()));
        }
        outcome
    }

    /// What the page of the tab is using now (rule PI3), in the order of [`Kind::ALL`].
    pub fn in_use(&self, id: TabId) -> Vec<Kind> {
        self.tabs
            .get(&id)
            .map(|tab| {
                Kind::ALL
                    .into_iter()
                    .filter(|kind| tab.in_use.contains(kind))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// "Stop": ends every use in the tab, ends "Allow this time" for what was in use, and makes
    /// a new start wait for a new click (rule PI6).
    pub fn stop(&mut self, id: TabId) -> Vec<Kind> {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return Vec::new();
        };
        let kinds: Vec<Kind> = tab.in_use.iter().copied().collect();
        let host = tab.page.host.clone();
        for kind in &kinds {
            self.once.remove(&(id, host.clone(), *kind));
            tab.stopped.insert(*kind);
        }
        tab.in_use.clear();
        tab.gesture_at = None;
        kinds
    }

    // ---------- taking back, rows, labels ----------

    /// Takes back every "Always allow" whose last use is as many weeks ago as the setting says,
    /// or more (rules PU1 to PU4). "Block" is never taken back. Leaves a note for each (PU6).
    pub fn take_back(&mut self) -> Vec<(String, Kind)> {
        let limit = i64::from(self.weeks) * 7;
        let today = self.today;
        let mut answers = self.answers.0.borrow_mut();
        let due: Vec<(String, Kind)> = answers
            .kept
            .iter()
            .filter(|(_, entry)| {
                entry.answer == Stored::Always && today.days_after(entry.last_use) >= limit
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in &due {
            answers.kept.remove(key);
            answers.taken_back.insert(key.clone(), today);
            self.changed = true;
        }
        due
    }

    /// The rows of the panel for the page of this tab (rules PL1 to PL5, section 8.2).
    pub fn rows(&self, id: TabId) -> Vec<RowFacts> {
        let Some(tab) = self.tabs.get(&id) else {
            return Vec::new();
        };
        Kind::ALL
            .into_iter()
            .filter(|kind| self.offers(*kind))
            .filter_map(|kind| {
                let state = if tab.in_use.contains(&kind) {
                    RowState::InUse
                } else if let Some(remembered) = self.remembered_in(id, tab, kind) {
                    RowState::Remembered(remembered)
                } else if tab.asked.contains(&kind) {
                    RowState::Asked
                } else if !tab.page.private &&
                    self.answers
                        .0
                        .borrow()
                        .taken_back
                        .contains_key(&(tab.page.host.clone(), kind))
                {
                    RowState::TakenBack
                } else {
                    return None;
                };
                Some(RowFacts { kind, state })
            })
            .collect()
    }

    /// The label beside the site button after a blocked request that followed a click (rule
    /// PA6): "Location blocked".
    pub fn blocked_label(&self, id: TabId) -> Option<String> {
        let tab = self.tabs.get(&id)?;
        tab.blocked_label.as_deref().map(blocked_label)
    }

    /// The kinds that the label beside the site button is about.
    pub fn blocked_kinds(&self, id: TabId) -> Option<&[Kind]> {
        self.tabs.get(&id)?.blocked_label.as_deref()
    }

    // ---------- the profile ----------

    /// What the profile keeps for ordinary windows (rule PA8), in a fixed order.
    pub fn saved(&self) -> Vec<Saved> {
        self.answers
            .0
            .borrow()
            .kept
            .iter()
            .map(|((host, kind), entry)| Saved {
                host: host.clone(),
                kind: *kind,
                answer: entry.answer,
                last_use: entry.last_use,
                source: entry.source,
            })
            .collect()
    }

    /// The notes of what was taken back.
    pub fn notes(&self) -> Vec<TakenBack> {
        self.answers
            .0
            .borrow()
            .taken_back
            .iter()
            .map(|((host, kind), day)| TakenBack {
                host: host.clone(),
                kind: *kind,
                day: *day,
            })
            .collect()
    }

    /// Takes what the profile holds, as it was when it was read, and as it is after the person
    /// removed an answer in Settings. Does not count as a change to be written.
    pub fn load(&mut self, saved: &[Saved], notes: &[TakenBack]) {
        let mut answers = self.answers.0.borrow_mut();
        answers.kept = saved
            .iter()
            .map(|line| {
                (
                    (line.host.clone(), line.kind),
                    Entry {
                        answer: line.answer,
                        last_use: line.last_use,
                        source: line.source,
                    },
                )
            })
            .collect();
        answers.taken_back = notes
            .iter()
            .map(|note| ((note.host.clone(), note.kind), note.day))
            .collect();
    }
}

/// "Location blocked", for the kinds of a blocked request.
pub fn blocked_label(kinds: &[Kind]) -> String {
    words::fill(words::BLOCKED_LABEL, &[("what", Form::of(kinds).what())])
}
