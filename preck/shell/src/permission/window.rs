// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window keeps of permission questions, and how it is written into the profile (issue
//! #322, rules PA8, PU5 and PU6 of `docs/design/ux/permission-prompts.md`).
//!
//! [`Permissions`] is the rules of [`World`] with a clock of its own, the question that is open
//! and the half second that its answers wait, for each tab that the window has. It knows
//! neither Iced nor the engine, so that what the window does with it is tested without either
//! (`cargo test -p preck-shell --no-default-features`). The window hands it clicks, requests and
//! presses, and does what it answers: allows or refuses what the engine asked, draws the question.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::location::{Source, System};
use super::world::{self, Kept, TAKE_BACK_WEEKS};
use super::{
    Answer, Closed, Date, Feature, Kind, OFFERED, Open, Outcome, Page, Pressed, Question,
    Remembered, RowFacts, Saved, Stored, TabId, TakenBack, World,
};
use crate::settings::profile::{Answer as Line, Context, Lists, Profile, TakenBackNote};
use crate::settings::window::Loaded;
use crate::window_kind::WindowKind;

/// The first tab that the window has, which has this number (`tab.rs`: the number of the first tab
/// of a window is 0).
pub const TAB: TabId = 0;

/// The words of the profile's list for an allowance and for a refusal (the list of settings, the
/// rows of "Your answers to sites").
pub const STATE_ALWAYS: &str = "always allowed";
pub const STATE_BLOCK: &str = "blocked";

/// The day that a line has when the profile does not say: one that is not "taken back" for a
/// "Block", which is never taken back (rule PU1), and that is long ago for an "Always allow".
fn no_day() -> Date {
    Date::from_ymd(1970, 1, 1)
}

/// The part of [`Permissions`] that the windows of a profile share: what was answered, and the
/// lines of the profile's list that this component does not know.
#[derive(Clone, Debug, Default)]
pub struct Answers {
    kept: Kept,
    others: Rc<RefCell<Vec<Line>>>,
}

impl Answers {
    /// The last private window was closed: what was answered in private windows goes (rule
    /// PA9).
    pub fn forget_private(&self) {
        self.kept.forget_private();
    }
}

/// The permission questions of the window. Every call that does not name a tab is about the tab
/// that is in front, [`Permissions::select_tab`] changes which that is, and
/// [`Permissions::in_tab`] does something for another tab without bringing it to the front.
#[derive(Debug)]
pub struct Permissions {
    world: World,
    clock: Instant,
    /// The time at which a test holds the clock ([`Permissions::hold_clock`]).
    held_at: Option<u64>,
    /// The tab that the calls are about.
    tab: TabId,
    /// The question that is open in that tab, with its half second.
    open: Option<Open>,
    /// The number of the last time that a question appeared, or appeared again
    /// ([`Permissions::showing`]).
    showing: u64,
    /// The address that the tab shows, if it shows a page of the web.
    address: Option<String>,
    /// The same two for the tabs that are not in front.
    parked: BTreeMap<TabId, (Option<Open>, Option<String>)>,
    /// Lines of the profile's list of answers that are not about a kind of this component. They are
    /// written back as they were read.
    others: Rc<RefCell<Vec<Line>>>,
    /// The minute in which the day was last looked at.
    minute: u64,
    /// The pages are a private window's (rule PA9).
    private: bool,
}

/// What a window holds of one tab, on its way to another window.
#[derive(Debug)]
pub struct MovedTab {
    tab: world::MovedTab,
    open: Option<Open>,
    address: Option<String>,
}

impl Permissions {
    /// A window with no answers, on this day.
    pub fn new() -> Permissions {
        Permissions::on(Date::today())
    }

    /// The same, on the day that the caller says: for tests.
    pub fn on(today: Date) -> Permissions {
        Permissions::offering(today, &OFFERED)
    }

    /// The same, with a question for these kinds: for tests of rules that are not offered yet.
    pub fn offering(today: Date, kinds: &[Kind]) -> Permissions {
        let mut world = World::new(kinds, today);
        world.open_tab(TAB, Page::at("about:blank"), true);
        Permissions {
            world,
            clock: Instant::now(),
            held_at: None,
            tab: TAB,
            open: None,
            showing: 0,
            address: None,
            parked: BTreeMap::new(),
            others: Default::default(),
            minute: 0,
            private: false,
        }
    }

    /// Says what kind of window this is, before it shows its first page: a private window's
    /// answers are kept apart, in memory only (rule PA9).
    pub fn set_window(&mut self, window: WindowKind) {
        self.private = window.is_private();
        let page = self.page_at("about:blank");
        self.world.set_page(self.tab, page);
    }

    /// The page at `address`, as this kind of window has it.
    fn page_at(&self, address: &str) -> Page {
        if self.private {
            Page::at(address).in_private_window()
        } else {
            Page::at(address)
        }
    }

    /// A window of its own, with its questions and tabs, over answers that other windows of
    /// the profile read and write too.
    pub fn over(answers: &Answers) -> Permissions {
        let mut permissions = Permissions::new();
        permissions.world.share(answers.kept.clone());
        permissions.others = answers.others.clone();
        permissions
    }

    // ---------- the tabs ----------

    /// A tab is opened behind the one in front, showing no page of the web yet.
    pub fn open_tab(&mut self, id: TabId) {
        let page = self.page_at("about:blank");
        self.world.open_tab(id, page, false);
        self.parked.insert(id, (None, None));
    }

    /// The tab is closed: its question, what it was allowed for "this time" and what it asked
    /// go with it (rules PA4 and PQ9). Closing the tab that is in front is for the caller to
    /// avoid: bring another to the front first.
    pub fn close_tab(&mut self, id: TabId) {
        if id == self.tab {
            return;
        }
        self.parked.remove(&id);
        self.world.close_tab(id);
    }

    /// Takes all that this window holds of a tab that goes to another: its question, what it was
    /// allowed for "this time" and what it asked. Of the tab in front only when the window goes
    /// with it.
    pub fn take_tab(&mut self, id: TabId) -> Option<MovedTab> {
        let (open, address) = if id == self.tab {
            (self.open.take(), self.address.take())
        } else {
            self.parked.remove(&id).unwrap_or((None, None))
        };
        Some(MovedTab {
            tab: self.world.take_tab(id)?,
            open,
            address,
        })
    }

    /// A tab comes from another window, behind the one in front, under its number here.
    pub fn put_tab(&mut self, id: TabId, moved: MovedTab) {
        self.world.put_tab(id, moved.tab);
        self.parked.insert(id, (moved.open, moved.address));
    }

    /// The tab with this number is brought to the front: the calls are now about it, its question
    /// is shown again and its half second starts again (rule PQ10), and the tab that was in
    /// front is behind (rule PG4).
    pub fn select_tab(&mut self, id: TabId) {
        if id == self.tab {
            return;
        }
        self.switch_to(id);
        self.world.bring_to_front(id);
        self.shown_again();
    }

    /// A question that appears: no picture has shown it yet.
    fn appear(&mut self) -> Open {
        self.showing += 1;
        Open::new()
    }

    /// The question of the tab in front, if it has one, appears again: its half second starts
    /// again with the next picture of it (rule PQ10).
    fn shown_again(&mut self) {
        self.showing += 1;
        if let Some(open) = &mut self.open {
            open.shown_again();
        }
    }

    /// The number of the last time that a question appeared, or appeared again: what the window
    /// draws is told apart by it.
    pub fn showing(&self) -> u64 {
        self.showing
    }

    /// The window has made a picture that shows the question, as it appeared the time with this
    /// number: the first starts its half second (rule PQ10). A picture of an earlier time says
    /// nothing.
    pub fn seen(&mut self, showing: u64) {
        if showing != self.showing {
            return;
        }
        let now = self.now();
        if let Some(open) = &mut self.open {
            open.seen(now);
        }
    }

    /// Makes the calls about this tab, and keeps what the tab that they were about holds.
    fn switch_to(&mut self, id: TabId) {
        if id == self.tab {
            return;
        }
        let left = (self.open.take(), self.address.take());
        self.parked.insert(self.tab, left);
        let (open, address) = self.parked.remove(&id).unwrap_or((None, None));
        self.open = open;
        self.address = address;
        self.tab = id;
    }

    /// Does something for a tab that is not in front, as the rules say it is behind (rule PG4:
    /// a request of such a page is refused quietly), and goes back to the tab that the calls were
    /// about.
    pub fn in_tab<R>(&mut self, id: TabId, work: impl FnOnce(&mut Permissions) -> R) -> R {
        let was = self.tab;
        self.switch_to(id);
        let result = work(self);
        self.switch_to(was);
        result
    }

    /// The tab that is in front.
    pub fn front_tab(&self) -> TabId {
        self.tab
    }

    /// What the page of this tab is using now (rule PI3), in the order of [`Kind::ALL`]. Nothing
    /// reports a use to the window yet, so it is empty in the window until the engine does.
    pub fn in_use(&self, id: TabId) -> Vec<Kind> {
        self.world.in_use(id)
    }

    /// The clock, in milliseconds since the window started, given to the rules.
    fn now(&mut self) -> u64 {
        let now = self.held_at.unwrap_or_else(|| self.elapsed());
        self.world.set_now(now);
        now
    }

    fn elapsed(&self) -> u64 {
        u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Stops the clock of the rules, for a test whose outcome must not depend on how fast the
    /// machine is: no time passes for them until [`Permissions::release_clock`].
    pub fn hold_clock(&mut self) {
        self.held_at = Some(self.now());
    }

    /// Lets a held clock run again, from `later` milliseconds after the time it was held at. A
    /// clock that is not held is left as it is.
    pub fn release_clock(&mut self, later: u64) {
        if let Some(held_at) = self.held_at.take() {
            let since_start = Duration::from_millis(held_at.saturating_add(later));
            // The clock counts from its start, so the start is moved.
            if let Some(start) = Instant::now().checked_sub(since_start) {
                self.clock = start;
            }
        }
    }

    /// Takes what the profile holds, and the settings of the profile that decide what sites may
    /// ask for and how long an allowance that is not used lasts (section 16). What has gone unused
    /// for long enough is taken back at once, before any page is loaded (rule PU4); the host and
    /// kind of each is returned.
    pub fn start(&mut self, profile: &Profile, context: &Context) -> Vec<(String, Kind)> {
        let no_ask: Vec<Kind> = Kind::ALL
            .into_iter()
            .filter(|kind| profile.in_force(context, kind.setting()) == "block")
            .collect();
        let weeks = profile
            .in_force(context, "permissions.take_back_after_weeks")
            .parse()
            .unwrap_or(TAKE_BACK_WEEKS);
        self.load(&profile.lists, &no_ask, weeks)
    }

    /// Writes the answers into the profile if they changed (rule PA8). "Allow this time" changes
    /// nothing that is written.
    pub fn keep(&mut self, loaded: &mut Loaded) {
        if !self.world.take_changed() {
            return;
        }
        let mut profile = loaded.profile.clone();
        self.write_into(&mut profile.lists);
        loaded.keep(&profile);
    }

    /// Takes the profile's answers and settings: the allowances and refusals that are kept, the
    /// notes of what was taken back, the kinds that no site may ask for, and how long an
    /// allowance that is not used lasts. What has gone unused for long enough is taken back at
    /// once (rule PU4); the kinds of what was taken back are returned.
    pub fn load(&mut self, lists: &Lists, no_ask: &[Kind], weeks: u32) -> Vec<(String, Kind)> {
        let mut others = self.others.borrow_mut();
        others.clear();
        let mut saved = Vec::new();
        for line in &lists.answers {
            match (
                Kind::of_row(&line.what),
                match line.state.as_str() {
                    STATE_ALWAYS => Some(Stored::Always),
                    STATE_BLOCK => Some(Stored::Block),
                    _ => None,
                },
            ) {
                (Some(kind), Some(answer)) => saved.push(Saved {
                    host: line.host.clone(),
                    kind,
                    answer,
                    last_use: line
                        .last_use
                        .as_deref()
                        .and_then(Date::parse)
                        .unwrap_or_else(no_day),
                    // Only an allowance for the location has a source (rule LO5): a value that
                    // is not `system` is the usual one.
                    source: if kind == Kind::Location &&
                        answer == Stored::Always &&
                        line.source.as_deref() == Some(Line::SYSTEM)
                    {
                        Source::System
                    } else {
                        Source::Place
                    },
                }),
                _ => others.push(line.clone()),
            }
        }
        drop(others);
        let notes: Vec<TakenBack> = lists
            .taken_back
            .iter()
            .filter_map(|note| {
                Some(TakenBack {
                    host: note.host.clone(),
                    kind: Kind::of_row(&note.what)?,
                    day: Date::parse(&note.day)?,
                })
            })
            .collect();
        self.world.load(&saved, &notes);
        self.world.set_no_ask(no_ask);
        self.world.set_weeks(weeks);
        let today = self.world.today();
        self.world.set_today(today)
    }

    /// What the profile holds now: written into its lists. The lines of the profile that this
    /// component does not know are kept.
    pub fn write_into(&self, lists: &mut Lists) {
        lists.answers = self
            .world
            .saved()
            .into_iter()
            .map(|saved| Line {
                host: saved.host,
                what: saved.kind.row().to_owned(),
                state: match saved.answer {
                    Stored::Always => STATE_ALWAYS.to_owned(),
                    Stored::Block => STATE_BLOCK.to_owned(),
                },
                last_use: (saved.answer == Stored::Always).then(|| saved.last_use.to_string()),
                source: (saved.kind == Kind::Location &&
                    saved.answer == Stored::Always &&
                    saved.source == Source::System)
                    .then(|| Line::SYSTEM.to_owned()),
            })
            .chain(self.others.borrow().iter().cloned())
            .collect();
        lists.taken_back = self
            .world
            .notes()
            .into_iter()
            .map(|note| TakenBackNote {
                host: note.host,
                what: note.kind.row().to_owned(),
                day: note.day.to_string(),
            })
            .collect();
    }

    /// Whether what the profile holds has changed since this was last asked.
    pub fn take_changed(&mut self) -> bool {
        self.world.take_changed()
    }

    /// Looks at the day, once a minute: an allowance that has gone unused for the time of the
    /// setting is taken back while the browser is open, too (rule PU4).
    pub fn new_day_maybe(&mut self) -> Vec<(String, Kind)> {
        let minute = self.now() / 60_000;
        if minute == self.minute {
            return Vec::new();
        }
        self.minute = minute;
        let today = Date::today();
        if today == self.world.today() {
            return Vec::new();
        }
        self.world.set_today(today)
    }

    /// The kinds that no site may ask for, and the weeks, after the settings changed.
    pub fn set_settings(&mut self, no_ask: &[Kind], weeks: u32) {
        self.world.set_no_ask(no_ask);
        self.world.set_weeks(weeks);
    }

    /// The place that the person chose, as the question for the location shows it (rule LQ1), or
    /// none (rule LQ2). A question that is open shows the new place at once.
    pub fn set_place(&mut self, place: Option<String>) {
        self.world.set_place(place);
    }

    /// Where the position comes from (rule LO1 of `docs/design/location.md`), and the system
    /// whose service that is if it is the system's (the question says it in that system's
    /// words, rule LS2). What was allowed under the other source is asked again (rule LO5), and a
    /// question that is open shows the line of the new one. Returns whether the source changed.
    pub fn set_source(&mut self, source: Source, system: Option<System>) -> bool {
        self.world.set_source(source, system)
    }

    /// Where the position comes from now.
    pub fn source(&self) -> Source {
        self.world.source()
    }

    // ---------- the page ----------

    /// The tab shows this page, which is `None` if it is not a page of the web (a page of the
    /// window's own, a failed load). `None` is returned if the page is the one it was, or of the
    /// same host: the engine says when a document of the same host is replaced
    /// ([`Permissions::document_replaced`]). Otherwise the document was replaced, and what is
    /// returned is the kinds of the question that closed with it (rule PQ9), if one was open.
    pub fn show(&mut self, address: Option<&str>) -> Option<Option<Vec<Kind>>> {
        if self.address.as_deref() == address {
            return None;
        }
        self.address = address.map(str::to_owned);
        let page = self.page_at(address.unwrap_or("about:blank"));
        let host_was = self.world.page_host(self.tab);
        self.now();
        self.world.set_page(self.tab, page);
        if host_was.as_deref() == self.world.page_host(self.tab).as_deref() {
            return None;
        }
        Some(self.document_replaced())
    }

    /// A new document began in the tab: what was asked of the old one is gone, and so is its
    /// question (rules PQ9, PG6). Returns the kinds of the question that was open.
    pub fn document_replaced(&mut self) -> Option<Vec<Kind>> {
        self.now();
        self.open = None;
        self.world.new_document(self.tab)
    }

    /// Whether the tab is in front: it is not while the window shows a page of its own in place
    /// of the engine's page (rule PG4).
    pub fn set_front(&mut self, front: bool) {
        if self.world.set_front(self.tab, front) && front {
            // The question appears again, so its half second starts again (rule PQ10).
            self.shown_again();
        }
    }

    /// The host of the page that the tab shows, if it has one that the question can name.
    pub fn page_host(&self) -> Option<String> {
        self.world.page_host(self.tab)
    }

    /// A click on the page (rule PG1). A key press on the page counts the same, and the window
    /// does not pass those on yet (section 15 of the specification).
    pub fn click_on_page(&mut self) {
        self.now();
        self.world.click(self.tab);
    }

    /// A click on the page, as the pointer meets it: whether it closes the question that is open
    /// (rule PK9). The click reaches the page either way.
    pub fn click_elsewhere(&mut self) -> Option<Closed> {
        let now = self.now();
        let closes = self
            .open
            .as_ref()
            .is_some_and(|open| open.click_elsewhere_closes(now));
        self.world.click(self.tab);
        if closes { self.dismiss() } else { None }
    }

    /// A press anywhere else in the window while a question is open, on the toolbar for one (rule
    /// PK9): it closes the question as a click on the page does, but it is not a click on the
    /// page, so it does not count for the next request of a page (rule PG1).
    pub fn click_outside(&mut self) -> Option<Closed> {
        let now = self.now();
        let closes = self
            .open
            .as_ref()
            .is_some_and(|open| open.click_elsewhere_closes(now));
        if closes { self.dismiss() } else { None }
    }

    // ---------- requests and answers ----------

    /// What happens to a request of the engine's own list. The half second of a question that
    /// appears starts when a picture shows it ([`Permissions::seen`]).
    pub fn request(&mut self, feature: Feature) -> Outcome {
        self.now();
        let outcome = self.world.request_feature(self.tab, feature);
        if matches!(outcome, Outcome::Question(_)) {
            self.open = Some(self.appear());
        }
        outcome
    }

    /// What happens to a request for a kind that is not on the engine's list: a page's read of
    /// the clipboard (issue #334). The half second is as for [`Permissions::request`].
    pub fn request_kind(&mut self, kind: Kind) -> Outcome {
        self.now();
        let outcome = self.world.request(self.tab, &[kind]);
        if matches!(outcome, Outcome::Question(_)) {
            self.open = Some(self.appear());
        }
        outcome
    }

    /// A page's read of the clipboard that the engine refused for want of an act of the user
    /// (pages in content processes): what the panel and the label show of it is what they show
    /// of a read with no click.
    pub fn refused_read(&mut self) -> Outcome {
        self.now();
        self.world.refused_read(self.tab)
    }

    /// The page was given what it asked for, which is use (rule PU3).
    pub fn used(&mut self, kinds: &[Kind]) {
        self.now();
        self.world.used(self.tab, kinds);
    }

    /// The question that is open, with its words.
    pub fn question(&self) -> Option<Question> {
        self.world.question(self.tab)
    }

    /// The kinds of the question that is open.
    pub fn open_kinds(&self) -> Option<Vec<Kind>> {
        self.world.open_kinds(self.tab).map(<[Kind]>::to_vec)
    }

    /// A press on an answer, with the pointer or with a key (rule PQ10): the answer is given, or
    /// it is dropped because the question appeared a moment ago. Returns what the rules say
    /// closed, if anything did.
    pub fn press(&mut self, answer: Answer) -> (Pressed, Option<Closed>) {
        let now = self.now();
        let Some(open) = &mut self.open else {
            return (Pressed::Dropped, None);
        };
        let pressed = open.press(answer, now);
        match pressed {
            Pressed::Dropped => (pressed, None),
            Pressed::Answered(answer) => {
                let closed = self.world.answer(self.tab, answer);
                let next = closed.as_ref().is_some_and(|closed| closed.next.is_some());
                self.open = next.then(|| self.appear());
                (pressed, closed)
            },
        }
    }

    /// The question is closed without an answer (rules PA7, PG6, PG7).
    pub fn dismiss(&mut self) -> Option<Closed> {
        self.now();
        let closed = self.world.dismiss(self.tab);
        let next = closed.as_ref().is_some_and(|closed| closed.next.is_some());
        self.open = next.then(|| self.appear());
        closed
    }

    /// "Remove" in the panel (rule PL3).
    pub fn remove(&mut self, kind: Kind) {
        self.now();
        self.world.remove(self.tab, kind);
    }

    /// "Show the question" in the panel (rule PL4). Returns the kinds of the question that opened.
    pub fn show_question(&mut self, kind: Kind) -> Option<Vec<Kind>> {
        self.now();
        let opened = self.world.show_question(self.tab, kind);
        if opened.is_some() {
            self.open = Some(self.appear());
        }
        opened
    }

    /// The rows of the panel, for the page that is on screen.
    pub fn rows(&self) -> Vec<RowFacts> {
        self.world.rows(self.tab)
    }

    /// How many weeks an allowance that is not used lasts.
    pub fn weeks(&self) -> u32 {
        self.world.weeks()
    }

    /// What the tab remembers for a kind: for the tests of what the window does with it.
    pub fn remembered(&self, kind: Kind) -> Option<Remembered> {
        self.world.remembered(self.tab, kind)
    }

    /// The label beside the site button after a blocked request that followed a click (rule
    /// PA6), and the kinds it is about.
    pub fn blocked_label(&self) -> Option<String> {
        self.world.blocked_label(self.tab)
    }

    pub fn blocked_kinds(&self) -> Option<Vec<Kind>> {
        self.world.blocked_kinds(self.tab).map(<[Kind]>::to_vec)
    }
}

impl Default for Permissions {
    fn default() -> Self {
        Permissions::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permission::world::GUARD_MS;

    fn lists_with(answers: &[(&str, &str, &str, Option<&str>)]) -> Lists {
        Lists {
            answers: answers
                .iter()
                .map(|(host, what, state, day)| Line {
                    host: (*host).to_owned(),
                    what: (*what).to_owned(),
                    state: (*state).to_owned(),
                    last_use: day.map(str::to_owned),
                    source: None,
                })
                .collect(),
            ..Lists::default()
        }
    }

    /// A window in which every kind has a question, on this day.
    fn all(today: &str) -> Permissions {
        Permissions::offering(day(today), &Kind::ALL)
    }

    #[test]
    fn the_location_has_a_question_in_this_build_and_the_camera_and_the_microphone_have_none() {
        // Rule PQ3 and rule LQ4 of the location: the location is offered, with its question,
        // since issue #375; the camera and the microphone wait for capture and are refused
        // without one.
        let mut permissions = Permissions::on(day("2026-12-12"));
        permissions.show(Some("https://example.org/"));
        permissions.click_on_page();
        assert_eq!(
            permissions.request(Feature::Geolocation),
            Outcome::Question(vec![Kind::Location])
        );
        assert_eq!(
            permissions.question().expect("the question").lines.len(),
            2,
            "the sentence and the line that says which place"
        );
        assert_eq!(permissions.request(Feature::Camera), Outcome::NotOffered);
        assert_eq!(
            permissions.request(Feature::Microphone),
            Outcome::NotOffered
        );
    }

    #[test]
    fn the_question_for_the_location_follows_the_place_while_it_is_open() {
        // Rule LQ1: the line shows the place as it is at that moment, also when the place is
        // changed while the question is open, and says so when there is none (LQ2).
        let mut permissions = Permissions::on(day("2026-12-12"));
        permissions.show(Some("https://example.org/"));
        permissions.click_on_page();
        permissions.request(Feature::Geolocation);
        assert!(
            permissions.question().expect("the question").lines[1]
                .starts_with("You have not chosen a place yet.")
        );
        permissions.set_place(Some("Tampere, Finland".to_owned()));
        assert_eq!(
            permissions.question().expect("the question").lines[1],
            "It will be told the place you chose: Tampere, Finland. You can change the place in \
             Settings."
        );
        permissions.set_place(None);
        assert!(
            permissions.question().expect("the question").lines[1]
                .starts_with("You have not chosen a place yet.")
        );
    }

    fn day(text: &str) -> Date {
        Date::parse(text).expect("a day")
    }

    /// A window on `example.org` with a click on the page just now.
    fn on_example(today: &str) -> Permissions {
        let mut permissions = all(today);
        permissions.show(Some("https://example.org/"));
        permissions
    }

    #[test]
    fn what_is_written_is_what_is_read_after_a_restart() {
        // PA8 and PA5 across a restart: the profile holds the answers as lines, a window that
        // starts again from them allows without a question, and writes the same lines.
        let mut first = on_example("2026-12-12");
        first.click_on_page();
        first.request(Feature::Geolocation);
        first.seen(first.showing());
        std::thread::sleep(std::time::Duration::from_millis(GUARD_MS + 20));
        first.press(Answer::Always);
        first.click_on_page();
        first.request(Feature::Notifications);
        first.press(Answer::Block);
        let (pressed, _) = first.press(Answer::Block);
        assert_eq!(pressed, Pressed::Dropped, "nothing is open any more");
        assert!(first.take_changed());
        let mut lists = Lists::default();
        first.write_into(&mut lists);
        assert_eq!(
            lists.answers,
            [
                Line {
                    host: "example.org".to_owned(),
                    what: "Use your location".to_owned(),
                    state: "always allowed".to_owned(),
                    last_use: Some("2026-12-12".to_owned()),
                    source: None,
                },
                Line {
                    host: "example.org".to_owned(),
                    what: "Show notifications".to_owned(),
                    state: "blocked".to_owned(),
                    last_use: None,
                    source: None,
                },
            ]
        );

        let mut second = all("2026-12-13");
        assert!(second.load(&lists, &[], 8).is_empty());
        second.show(Some("https://example.org/"));
        second.click_on_page();
        assert_eq!(second.request(Feature::Geolocation), Outcome::Allowed);
        assert!(matches!(
            second.request(Feature::Notifications),
            Outcome::Blocked { .. }
        ));
        // The same on another host: a question.
        second.show(Some("https://example.net/"));
        second.click_on_page();
        assert!(matches!(
            second.request(Feature::Geolocation),
            Outcome::Question(_)
        ));
    }

    #[test]
    fn an_allowance_that_was_not_used_for_eight_weeks_is_taken_back_at_the_start() {
        // PU2 and PU4: 56 days is taken back before any page is loaded, 55 is not, and a "Block"
        // of any age stays. PU6: a note is kept, so that the question says so.
        let lists = lists_with(&[
            (
                "old.example",
                "Use your location",
                "always allowed",
                Some("2026-10-17"),
            ),
            (
                "new.example",
                "Use your location",
                "always allowed",
                Some("2026-10-18"),
            ),
            ("blocked.example", "Use your location", "blocked", None),
        ]);
        let mut permissions = all("2026-12-12");
        let taken = permissions.load(&lists, &[], 8);
        assert_eq!(taken, [("old.example".to_owned(), Kind::Location)]);
        assert!(permissions.take_changed());
        let mut written = Lists::default();
        permissions.write_into(&mut written);
        assert_eq!(
            written
                .answers
                .iter()
                .map(|line| line.host.as_str())
                .collect::<Vec<_>>(),
            ["blocked.example", "new.example"]
        );
        assert_eq!(
            written.taken_back,
            [TakenBackNote {
                host: "old.example".to_owned(),
                what: "Use your location".to_owned(),
                day: "2026-12-12".to_owned(),
            }]
        );
        // The note survives another restart, and the question for that host has the extra line.
        let mut third = all("2026-12-12");
        third.load(&written, &[], 8);
        third.show(Some("https://old.example/"));
        third.click_on_page();
        assert!(matches!(
            third.request(Feature::Geolocation),
            Outcome::Question(_)
        ));
        let question = third.question().expect("the question");
        assert!(
            question.lines.len() > 1,
            "the line that says it was taken back: {:?}",
            question.lines
        );
    }

    #[test]
    fn lines_this_component_does_not_know_are_kept() {
        let lists = lists_with(&[
            ("a.example", "Something else", "always allowed", None),
            ("b.example", "Use your location", "sometimes", None),
        ]);
        let mut permissions = all("2026-12-12");
        permissions.load(&lists, &[], 8);
        let mut written = Lists::default();
        permissions.write_into(&mut written);
        assert_eq!(written.answers, lists.answers);
    }

    #[test]
    fn the_setting_that_no_site_may_ask_refuses_without_a_question() {
        let mut permissions = on_example("2026-12-12");
        permissions.set_settings(&[Kind::Location], 8);
        permissions.click_on_page();
        assert_eq!(
            permissions.request(Feature::Geolocation),
            Outcome::SettingBlocks
        );
        assert!(permissions.question().is_none());
    }

    #[test]
    fn a_press_in_the_half_second_is_dropped_and_after_it_the_answer_is_given() {
        let mut permissions = on_example("2026-12-12");
        permissions.click_on_page();
        assert!(matches!(
            permissions.request(Feature::Geolocation),
            Outcome::Question(_)
        ));
        let (pressed, closed) = permissions.press(Answer::Once);
        assert_eq!((pressed, closed), (Pressed::Dropped, None));
        permissions.seen(permissions.showing());
        std::thread::sleep(std::time::Duration::from_millis(GUARD_MS + 20));
        let (pressed, closed) = permissions.press(Answer::Once);
        assert_eq!(pressed, Pressed::Answered(Answer::Once));
        assert!(closed.is_some());
        assert_eq!(
            permissions.remembered(Kind::Location),
            Some(Remembered::Once)
        );
        // "Allow this time" writes nothing (PA4).
        assert!(!permissions.take_changed());
    }

    #[test]
    fn a_picture_of_an_earlier_question_does_not_start_the_half_second_of_this_one() {
        let mut permissions = on_example("2026-12-12");
        permissions.open_tab(1);
        permissions.hold_clock();
        permissions.click_on_page();
        permissions.request(Feature::Notifications);
        let earlier = permissions.showing();
        permissions.seen(earlier);
        // The question appears again: the picture of before says nothing of it.
        permissions.select_tab(1);
        permissions.select_tab(TAB);
        assert_ne!(permissions.showing(), earlier);
        permissions.seen(earlier);
        permissions.release_clock(2 * GUARD_MS);
        permissions.hold_clock();
        let (pressed, _) = permissions.press(Answer::Once);
        assert_eq!(pressed, Pressed::Dropped);
        permissions.seen(permissions.showing());
        permissions.release_clock(GUARD_MS);
        let (pressed, _) = permissions.press(Answer::Once);
        assert_eq!(pressed, Pressed::Answered(Answer::Once));
    }

    #[test]
    fn no_time_passes_on_a_held_clock_and_it_goes_on_from_where_it_is_released() {
        let mut permissions = on_example("2026-12-12");
        permissions.hold_clock();
        permissions.click_on_page();
        permissions.request(Feature::Geolocation);
        permissions.seen(permissions.showing());
        std::thread::sleep(Duration::from_millis(GUARD_MS + 20));
        let (pressed, _) = permissions.press(Answer::Once);
        assert_eq!(pressed, Pressed::Dropped);
        permissions.release_clock(GUARD_MS);
        let (pressed, _) = permissions.press(Answer::Once);
        assert_eq!(pressed, Pressed::Answered(Answer::Once));
    }

    #[test]
    fn a_press_outside_closes_the_question_after_its_half_second_and_not_before() {
        // Rule PK9: a click on the toolbar, or anywhere that is not the question, closes it.
        let mut permissions = on_example("2026-12-12");
        permissions.click_on_page();
        assert!(matches!(
            permissions.request(Feature::Notifications),
            Outcome::Question(_)
        ));
        // The half second of PQ10: the second click of a double click leaves it open.
        assert_eq!(permissions.click_outside(), None);
        assert!(permissions.question().is_some());
        permissions.seen(permissions.showing());
        std::thread::sleep(std::time::Duration::from_millis(GUARD_MS + 20));
        let closed = permissions.click_outside();
        assert_eq!(
            closed.map(|closed| closed.kinds),
            Some(vec![Kind::Notifications])
        );
        assert!(permissions.question().is_none());
        // With nothing open, a press outside does nothing.
        assert_eq!(permissions.click_outside(), None);
    }

    #[test]
    fn a_page_of_the_window_is_not_a_site_and_a_question_goes_with_its_page() {
        let mut permissions = on_example("2026-12-12");
        permissions.click_on_page();
        permissions.request(Feature::Geolocation);
        assert!(permissions.question().is_some());
        // The tab shows another host: the question closes with the page (PQ9).
        let closed = permissions.show(Some("https://example.net/"));
        assert_eq!(closed, Some(Some(vec![Kind::Location])));
        assert!(permissions.question().is_none());
        // A page of the window's own cannot ask (PQ7).
        permissions.show(None);
        permissions.click_on_page();
        assert_eq!(permissions.request(Feature::Geolocation), Outcome::NotASite);
    }

    #[test]
    fn a_question_goes_with_its_tab_and_is_there_when_the_person_comes_back() {
        // Rule PQ9: it is shown only while its tab is in front.
        let mut permissions = on_example("2026-12-12");
        permissions.open_tab(1);
        permissions.click_on_page();
        assert!(matches!(
            permissions.request(Feature::Geolocation),
            Outcome::Question(_)
        ));
        assert!(permissions.question().is_some());
        permissions.select_tab(1);
        assert_eq!(permissions.front_tab(), 1);
        assert!(
            permissions.question().is_none(),
            "the other tab has no question"
        );
        permissions.select_tab(TAB);
        assert_eq!(
            permissions.open_kinds(),
            Some(vec![Kind::Location]),
            "the question is there again"
        );
        // Its half second starts again (PQ10): an "Allow" pressed now is dropped.
        let (pressed, closed) = permissions.press(Answer::Always);
        assert_eq!(pressed, Pressed::Dropped);
        assert!(closed.is_none());
    }

    #[test]
    fn a_page_behind_another_asks_in_vain_and_is_not_asked_about() {
        // Rule PG4: a page in a tab behind another cannot open a question.
        let mut permissions = on_example("2026-12-12");
        permissions.open_tab(1);
        let outcome = permissions.in_tab(1, |permissions| {
            permissions.show(Some("https://example.net/"));
            permissions.click_on_page();
            permissions.request(Feature::Geolocation)
        });
        assert_eq!(outcome, Outcome::Background);
        // The calls are about the tab in front again, whose page is the one it was.
        assert_eq!(permissions.front_tab(), TAB);
        assert_eq!(permissions.page_host().as_deref(), Some("example.org"));
        assert!(permissions.question().is_none());
        // And when it is brought to the front, its page is the one that was shown to it.
        permissions.select_tab(1);
        assert_eq!(permissions.page_host().as_deref(), Some("example.net"));
    }

    #[test]
    fn allow_this_time_is_for_one_tab_and_ends_when_the_tab_is_closed() {
        // Rule PA4, with two tabs on the same site.
        let mut permissions = on_example("2026-12-12");
        permissions.open_tab(1);
        permissions.click_on_page();
        permissions.request(Feature::Geolocation);
        permissions.seen(permissions.showing());
        std::thread::sleep(std::time::Duration::from_millis(GUARD_MS + 20));
        permissions.press(Answer::Once);
        permissions.click_on_page();
        assert_eq!(permissions.request(Feature::Geolocation), Outcome::Allowed);
        permissions.select_tab(1);
        permissions.show(Some("https://example.org/"));
        permissions.click_on_page();
        assert!(
            matches!(
                permissions.request(Feature::Geolocation),
                Outcome::Question(_)
            ),
            "the other tab was not allowed"
        );
        permissions.select_tab(TAB);
        permissions.close_tab(1);
        assert_eq!(permissions.front_tab(), TAB);
        // The tab in front cannot be closed from here.
        permissions.close_tab(TAB);
        assert_eq!(permissions.front_tab(), TAB);
    }
}
