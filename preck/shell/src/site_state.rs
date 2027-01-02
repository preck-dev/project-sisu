// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window knows about the site button and its panel, in one place (issue #278).
//!
//! The engine tells the window what the blocker answered and when a new document starts
//! ([`Seen`]); this file adds it up ([`crate::counter`]), keeps the choices of the person
//! ([`crate::switch`]), and says what the button shows ([`SiteState::button`]) and what the panel
//! says ([`SiteState::panel`]). A press of a control of the panel comes back as [`Pressed`], which
//! says what the window has to do. Nothing here knows about Iced or the engine, so the page test
//! and the unit tests drive it with the same events the engine sends.

use std::cell::{Ref, RefCell};
use std::rc::Rc;

use preck_blocker::policy::Cause;
use preck_blocker::{Answer, RequestKind};

use crate::counter::{BlockedList, Counter, Document};
use crate::panel::{Control, Facts, Panel, View};
use crate::site::{Connection, Tls, site_key};
use crate::site_button::{self, Blocking, Button, Waiting};
#[cfg(test)]
use crate::strings;
use crate::switch::{self, Blocker, Profile, Settings, Shared, Tab};
use crate::window_kind::WindowKind;

/// What the engine tells the window about the page, in the order it happens.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Seen {
    /// A new document starts to load in the tab: by a link, an address typed, or a reload (rule
    /// SN3).
    NewDocument(Document),
    /// The page asked for a tab and did not get one (rule NT6).
    TabBlocked,
    /// The blocker was asked about a request of the page, and answered.
    Answered {
        /// The document whose request it is.
        document: Option<Document>,
        cause: Cause,
        answer: Answer,
        kind: RequestKind,
        address: String,
    },
    /// The page sent for something of another site (`docs/design/third-party.md`).
    AnotherSite(Option<Document>),
}

/// How many documents are remembered until one of them is announced as the page: each frame
/// that asks is one.
const EARLY_KEPT: usize = 64;

/// What the window has to do after a control of the panel was pressed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Pressed {
    /// The panel changed, and that is all.
    Nothing,
    /// The page has to be loaded again (the switch was turned, or "Reload" was pressed).
    Reload,
    /// This text goes on the clipboard (rule SL4).
    Copy(String),
    /// Step 2 of "Site not working?" was pressed: the report page opens (rule NR1 of
    /// `docs/design/ux/broken-site.md`).
    Report,
    /// "Clear" was pressed in the question: the cookies and data of this site go, and its open
    /// pages are loaded again (rules SD4 and SD5).
    Clear(String),
}

/// What the panel shows now: which view, which sites of the list are open, and the list as it
/// was when it was opened (rule SL5: the rows do not move while they are read).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Open {
    pub view: View,
    pub open: Vec<usize>,
    pub list: Option<BlockedList>,
    /// The site that the question about its data names, fixed when it is shown (rule SD4).
    pub asked: Option<String>,
}

/// What the site button knows of one tab's page: the count and the list of what was blocked, the
/// panel while it is open, and the two things that depend on the page on screen. A tab that is
/// not shown keeps its own, and the window takes it back when the tab is shown again
/// ([`SiteState::swap_page`]).
#[derive(Debug)]
pub struct PageSite {
    counter: Counter,
    /// The panel, while it is open.
    panel: Option<Open>,
    /// The switch was turned and the page was not reloaded: it waits for a reload (rules SW4,
    /// SW5). A new document ends the wait.
    stale: bool,
    /// The page on screen is the answer to a form that was sent. The engine does not say so yet
    /// (section 12 of the specification), so it is never true for now.
    form: bool,
    /// The page on screen is one of the window's own pages for a load that failed (`notice.rs`),
    /// so the connection is [`Connection::Failed`] whatever the address is (rule NP8).
    failed: bool,
    /// The page on screen sent for something of another site.
    another_site: bool,
    /// The document of the page on screen, once the engine named it, and the documents that sent
    /// for another site and are not it (yet).
    document: Option<Document>,
    early: Vec<Document>,
    /// The page on screen asked for a tab and did not get one (rule NT6).
    tab_blocked: bool,
    /// The site whose page is being loaded again for its exception: that page goes on counting
    /// as one that sent for another site (issue #2442). The first is for the page on screen,
    /// the second for the next document.
    kept: Option<String>,
    kept_for_next: Option<String>,
}

impl Default for PageSite {
    fn default() -> Self {
        PageSite {
            counter: Counter::new(),
            panel: None,
            stale: false,
            form: false,
            failed: false,
            another_site: false,
            tab_blocked: false,
            document: None,
            early: Vec::new(),
            kept: None,
            kept_for_next: None,
        }
    }
}

impl PageSite {
    /// What the engine said of the tab's page, as it happens: a tab that is not shown is told
    /// too, so that what it counts is right when it is shown again.
    pub fn see(&mut self, seen: Seen) {
        match seen {
            Seen::NewDocument(document) => {
                self.counter.new_document_of(document);
                self.stale = false;
                self.tab_blocked = false;
                self.another_site = self.early.contains(&document);
                self.kept = self.kept_for_next.take();
                self.document = Some(document);
                self.early.clear();
            },
            Seen::TabBlocked => self.tab_blocked = true,
            Seen::Answered {
                document,
                cause,
                answer,
                kind,
                address,
            } => self
                .counter
                .answered_of(document, cause, answer, kind, &address),
            Seen::AnotherSite(document) => {
                self.another_site = true;
                // A new document's first requests can come before it is announced.
                if let Some(document) = document &&
                    self.document != Some(document) &&
                    !self.early.contains(&document) &&
                    self.early.len() < EARLY_KEPT
                {
                    self.early.push(document);
                }
            },
        }
    }
}

/// The site button and its panel: the choices of the person, which the windows of a profile share
/// ([`SiteState::another`]), and what is known of the page of the tab that is shown.
#[derive(Debug)]
pub struct SiteState {
    settings: Rc<RefCell<Settings>>,
    shared: Shared,
    profile: Option<Profile>,
    /// The page of the tab that is shown.
    page: PageSite,
    /// The kind of the window that the button is in.
    window: WindowKind,
}

impl SiteState {
    /// A window whose blocker is `blocker`, with the sites kept in `profile` (if the window has
    /// one: without it the choices last as long as the window).
    pub fn new(blocker: Blocker, profile: Option<Profile>) -> SiteState {
        let mut settings = Settings::new(blocker);
        if let Some(profile) = &profile {
            match profile.read() {
                Ok(sites) => settings.off_sites = sites,
                Err(error) => note!(
                    "preck-shell: the list of sites where blocking is off could not be read, \
                     and is empty: {error}"
                ),
            }
        }
        SiteState {
            shared: Shared::new(&settings.off_sites),
            settings: Rc::new(RefCell::new(settings)),
            profile,
            page: PageSite::default(),
            window: WindowKind::Ordinary,
        }
    }

    /// Says what kind of window the button is in.
    pub fn set_window(&mut self, window: WindowKind) {
        self.window = window;
    }

    /// What was chosen in private windows that are all closed is forgotten.
    pub fn forget_private(&self) {
        let mut settings = self.settings.borrow_mut();
        settings.forget_private();
        self.shared
            .replace_private(&settings.private_off, &settings.private_on);
    }

    /// The button of another window over the same choices, with no page yet.
    pub fn another(&self) -> SiteState {
        SiteState {
            settings: self.settings.clone(),
            shared: self.shared.clone(),
            profile: self.profile.clone(),
            page: PageSite::default(),
            window: WindowKind::Ordinary,
        }
    }

    /// The page of another tab is shown: what the button knows of the page that was shown is
    /// taken out and returned, and what the other tab kept is put in its place. The panel does
    /// not follow a tab that is left (it closes: rule SP3).
    pub fn swap_page(&mut self, mut other: PageSite) -> PageSite {
        self.page.panel = None;
        std::mem::swap(&mut self.page, &mut other);
        other
    }
    /// Says whether the page on screen is one of the window's own pages for a load that failed.
    pub fn set_failed(&mut self, failed: bool) {
        self.page.failed = failed;
    }

    /// Whether the page on screen asked for a tab and did not get one (rule NT6).
    pub fn tab_blocked(&self) -> bool {
        self.page.tab_blocked
    }

    /// Whether the page on screen sent for something of another site.
    pub fn asked_another_site(&self) -> bool {
        self.page.another_site
    }

    /// The page of `site` is about to be loaded again because its exception for embedded sites
    /// was made or taken back: until it has asked again, the section and the focus on its button
    /// stay (issue #2442). It lasts for this page and the next document.
    pub fn keep_another_site(&mut self, site: &str) {
        self.page.kept = Some(site.to_owned());
        self.page.kept_for_next = self.page.kept.clone();
    }

    /// Whether [`SiteState::keep_another_site`] holds for a page of `site`. A page of another
    /// site may come instead of the reload, and that one has asked nothing.
    pub fn keeps_another_site(&self, site: &str) -> bool {
        self.page.kept.as_deref() == Some(site)
    }

    /// The part of the choices that the engine's thread reads for every request.
    pub fn shared(&self) -> Shared {
        self.shared.clone()
    }

    /// The blocker started, or could not (rule SE6).
    pub fn set_blocker(&mut self, blocker: Blocker) {
        self.settings.borrow_mut().blocker = blocker;
    }

    /// Blocking is on for all sites, or off for all sites (the switch `blocking.enabled` of the
    /// settings page). Where the blocker could not start, the button goes on saying so.
    pub fn set_blocking_on(&mut self, on: bool) {
        self.shared.set_all_off(!on);
        let mut settings = self.settings.borrow_mut();
        if settings.blocker != Blocker::Unavailable {
            settings.blocker = if on { Blocker::On } else { Blocker::Off };
        }
    }

    /// Whether anything is blocked at all: the blocker started, and blocking is on for all sites.
    /// The welcome page says that the browser blocks only then (issue #472, W3).
    pub fn blocks_anything(&self) -> bool {
        self.settings.borrow().blocker == Blocker::On
    }

    /// The list of sites where blocking is off was changed on the settings page: the engine's
    /// thread is told, and the list in the profile is written.
    pub fn set_off_sites(&mut self, sites: std::collections::BTreeSet<String>) {
        self.settings.borrow_mut().off_sites = sites;
        self.shared.replace(&self.settings.borrow().off_sites);
        if let Some(profile) = &self.profile &&
            let Err(error) = profile.write(&self.settings.borrow().off_sites)
        {
            note!(
                "preck-shell: the list of sites where blocking is off could not be written: {error}"
            );
        }
    }

    /// The sites where blocking is off, in ordinary windows.
    pub fn off_sites(&self) -> Ref<'_, std::collections::BTreeSet<String>> {
        Ref::map(self.settings.borrow(), |settings| &settings.off_sites)
    }

    /// How many requests were blocked on the page on screen.
    pub fn count(&self) -> u32 {
        self.page.counter.count()
    }

    /// What the engine said, as it happens.
    pub fn see(&mut self, seen: Seen) {
        self.page.see(seen);
    }

    /// The kind of connection of the page at `address`. The engine does not report what it knows
    /// of the encryption yet (section 12), so an `https:` page is [`Tls::Checked`].
    pub fn connection(&self, address: &str) -> Connection {
        Connection::of(address, Tls::Checked, self.page.failed)
    }

    /// Whether blocking is on for the page at `address`: `None` for a page that is not from a
    /// site, which has no switch (rule SB5).
    pub fn blocking(&self, address: &str) -> Option<Blocking> {
        if !self.connection(address).is_from_a_site() {
            return None;
        }
        let site = site_key(address)?;
        Some(switch::blocking_for(
            &site,
            &self.settings.borrow(),
            self.window,
        ))
    }

    /// Whether blocking is on for the site of the page at `address`, for a report (rule NR4):
    /// unlike [`SiteState::blocking`] it also answers for a page of ours that stands in the place
    /// of a page that could not be loaded, whose site the report is about.
    pub fn blocking_for_report(&self, address: &str) -> Blocking {
        site_key(address).map_or(Blocking::On, |site| {
            switch::blocking_for(&site, &self.settings.borrow(), self.window)
        })
    }

    /// What was blocked on the page, one address for each request, as the report takes it (rule
    /// NR3): the addresses of the list behind "Show", each as often as it was asked for.
    pub fn blocked_addresses(&self) -> Vec<String> {
        self.page
            .counter
            .list()
            .groups
            .into_iter()
            .flat_map(|group| group.entries)
            .flat_map(|entry| std::iter::repeat_n(entry.address, entry.times as usize))
            .collect()
    }

    /// What the button shows and says for the page at `address` (section 3).
    pub fn button(&self, address: &str) -> Button {
        site_button::button(
            self.connection(address),
            self.blocking(address),
            self.page.counter.count(),
        )
    }

    /// The line about a page that was loaded under the other setting, if it was (rules SW4, SW5).
    pub fn waiting(&self, address: &str) -> Option<Waiting> {
        let blocking = self.blocking(address)?;
        self.page.stale.then_some(Waiting {
            now_on: blocking.is_on(),
            form: self.page.form,
        })
    }

    /// Whether the panel is open.
    pub fn is_open(&self) -> bool {
        self.page.panel.is_some()
    }

    /// Opens the panel, on its first view (rule SK1 moves the keyboard; the window does that).
    pub fn open_panel(&mut self) {
        self.page.panel = Some(Open {
            view: View::Main,
            open: Vec::new(),
            list: None,
            asked: None,
        });
    }

    pub fn close_panel(&mut self) {
        self.page.panel = None;
    }

    /// Leaves the question about a site's data for the first view. The window does this when the
    /// page it was asked on is no longer shown, so that it is not there again after a reload.
    pub fn drop_question(&mut self) {
        if let Some(open) = self.page.panel.as_mut() &&
            open.view == View::Clear
        {
            open.view = View::Main;
            open.asked = None;
        }
    }

    /// The panel for the page at `address`, if it is open.
    pub fn panel(&self, address: &str) -> Option<Panel> {
        let open = self.page.panel.as_ref()?;
        if open.view == View::Clear {
            // The question names the site it was asked for, and is none once the tab shows
            // another (rule SD4).
            let asked = open.asked.as_deref()?;
            return (site_key(address).as_deref() == Some(asked))
                .then(|| Panel::clear_view(asked, self.window.is_private()));
        }
        let waiting = self.waiting(address);
        let panel = Panel::new(&Facts {
            address,
            connection: self.connection(address),
            blocking: self.blocking(address),
            count: self.page.counter.count(),
            waiting,
            view: open.view,
            list: open.list.as_ref(),
            open: &open.open,
        });
        Some(panel.with_private_site_data(self.window.is_private()))
    }

    /// Escape in the panel: from the list or the question about the site's data to the first
    /// view, and from the first view out of the panel (section 9.1). Returns the control that
    /// gets the keyboard back, if the panel stayed open.
    pub fn escape(&mut self) -> Option<Control> {
        match self.page.panel.as_mut() {
            Some(open) if open.view == View::List => {
                open.view = View::Main;
                open.list = None;
                open.open.clear();
                Some(Control::Show)
            },
            // Escape is "Cancel" (rule SD3).
            Some(open) if open.view == View::Clear => {
                open.view = View::Main;
                open.asked = None;
                Some(Control::ClearData)
            },
            _ => {
                self.page.panel = None;
                None
            },
        }
    }

    /// Turns the switch for the site of the page at `address` (rules SW3 to SW5): says whether
    /// the page is to be loaded again. The list in the profile is written, and the engine's
    /// thread is told, before the page is loaded.
    pub fn turn(&mut self, address: &str) -> bool {
        let Some(site) = site_key(address) else {
            return false;
        };
        let blocking = self.blocking(address);
        let mut tabs = [Tab {
            id: 0,
            window: self.window,
            site,
            loaded_with_blocking: blocking.is_some_and(Blocking::is_on) != self.page.stale,
            form: self.page.form,
            asks: false,
        }];
        let flipped = switch::flip(&mut self.settings.borrow_mut(), &mut tabs, 0, false);
        let Ok(result) = flipped else {
            return false;
        };
        if self.window.is_private() {
            // Kept in memory only (rule SW6).
            let settings = self.settings.borrow();
            self.shared
                .replace_private(&settings.private_off, &settings.private_on);
        } else {
            self.shared.replace(&self.settings.borrow().off_sites);
            if let Some(profile) = &self.profile &&
                let Err(error) = profile.write(&self.settings.borrow().off_sites)
            {
                note!(
                    "preck-shell: the list of sites where blocking is off could not be written: {error}"
                );
            }
        }
        let reloaded = result.first().is_some_and(|flipped| flipped.reloaded);
        let now_on = result.first().is_some_and(|flipped| flipped.now.is_on());
        // Rule SN8: turning blocking off clears the count and the list, also if the page is not
        // reloaded.
        self.page.counter.blocking(now_on);
        self.page.stale = !reloaded;
        if let Some(open) = self.page.panel.as_mut() {
            open.view = View::Main;
            open.list = None;
            open.open.clear();
        }
        reloaded
    }

    /// A control of the panel was pressed.
    pub fn press(&mut self, control: Control, address: &str) -> Pressed {
        match control {
            Control::Switch | Control::StepOne => {
                if self.turn(address) {
                    Pressed::Reload
                } else {
                    Pressed::Nothing
                }
            },
            Control::Reload => Pressed::Reload,
            Control::StepTwo => Pressed::Report,
            Control::ClearData => {
                if let Some(open) = self.page.panel.as_mut() {
                    open.view = View::Clear;
                    open.asked = site_key(address);
                }
                Pressed::Nothing
            },
            Control::ClearCancel => {
                if let Some(open) = self.page.panel.as_mut() {
                    open.view = View::Main;
                    open.asked = None;
                }
                Pressed::Nothing
            },
            Control::ClearConfirm => {
                let Some(open) = self.page.panel.as_mut() else {
                    return Pressed::Nothing;
                };
                let asked = open.asked.take();
                open.view = View::Main;
                match asked {
                    Some(site) if site_key(address).as_ref() == Some(&site) => Pressed::Clear(site),
                    // The tab moved to another site since the question was shown: nothing is
                    // cleared (rule SD4).
                    _ => {
                        self.page.panel = None;
                        Pressed::Nothing
                    },
                }
            },
            Control::Show | Control::UpdateList => {
                let list = self.page.counter.list();
                if let Some(open) = self.page.panel.as_mut() {
                    open.view = View::List;
                    open.list = Some(list);
                }
                Pressed::Nothing
            },
            Control::Back => {
                if let Some(open) = self.page.panel.as_mut() {
                    open.view = View::Main;
                    open.list = None;
                    open.open.clear();
                }
                Pressed::Nothing
            },
            Control::CopyList => match self.page.panel.as_ref().and_then(|open| open.list.as_ref())
            {
                Some(list) => Pressed::Copy(list.as_text()),
                None => Pressed::Nothing,
            },
            Control::Site(index) => {
                if let Some(open) = self.page.panel.as_mut() {
                    match open.open.iter().position(|opened| *opened == index) {
                        Some(at) => {
                            open.open.remove(at);
                        },
                        None => open.open.push(index),
                    }
                }
                Pressed::Nothing
            },
            // The rows of what the site may do belong to the window, which keeps the answers
            // (`permission/world.rs`); the panel only stays open.
            Control::Remove(_) |
            Control::Ask(_) |
            Control::ChoosePlace |
            Control::Embedded |
            Control::NewTabs |
            Control::OpenSystemSettings |
            // The window opens its page of settings (`app/permissions.rs`).
            Control::Settings => Pressed::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://www.example.org/guide/start";

    const DOCUMENT: Document = (1, 1);
    const OTHER: Document = (1, 2);

    #[test]
    fn another_site_is_of_the_page_that_asked_for_it() {
        let mut state = SiteState::new(Blocker::On, None);
        // The first requests of a page can come before it is announced.
        state.see(Seen::AnotherSite(Some(DOCUMENT)));
        state.see(Seen::NewDocument(DOCUMENT));
        assert!(state.asked_another_site());
        // A new page starts with nothing, also one that a frame of the old page asked before.
        state.see(Seen::AnotherSite(Some(OTHER)));
        state.see(Seen::NewDocument((1, 3)));
        assert!(!state.asked_another_site());
        // A frame asks in a document of its own.
        state.see(Seen::AnotherSite(Some(OTHER)));
        assert!(state.asked_another_site());
    }

    fn stop(address: &str) -> Seen {
        stop_of(DOCUMENT, address)
    }

    fn stop_of(document: Document, address: &str) -> Seen {
        Seen::Answered {
            document: Some(document),
            cause: Cause::Page,
            answer: Answer::Stop,
            kind: RequestKind::Script,
            address: address.to_owned(),
        }
    }

    fn state() -> SiteState {
        SiteState::new(Blocker::On, None)
    }

    #[test]
    fn a_page_with_a_tracker_shows_the_count_on_its_button() {
        let mut state = state();
        state.see(Seen::NewDocument(DOCUMENT));
        for n in 0..3 {
            state.see(stop(&format!("https://ads.example.net/banner{n}.js")));
        }
        let button = state.button(PAGE);
        assert_eq!(button.shape, site_button::Shape::Shield);
        assert_eq!(button.number.as_deref(), Some("3"));
        assert!(
            button
                .description
                .ends_with("3 requests blocked on this page.")
        );
    }

    #[test]
    fn turning_the_switch_off_reloads_lists_the_site_and_clears_the_count() {
        let mut state = state();
        state.see(Seen::NewDocument(DOCUMENT));
        state.see(stop("https://ads.example.net/banner.js"));
        state.open_panel();
        assert_eq!(state.press(Control::Switch, PAGE), Pressed::Reload);
        assert!(state.off_sites().contains("example.org"));
        assert_eq!(state.blocking(PAGE), Some(Blocking::OffHere));
        assert_eq!(state.count(), 0);
        assert_eq!(state.button(PAGE).shape, site_button::Shape::ShieldStruck);
        // The engine's thread no longer asks about this page.
        assert!(state.shared().is_off_for(PAGE));
        // And on again: reloaded, out of the list.
        assert_eq!(state.press(Control::Switch, PAGE), Pressed::Reload);
        assert!(state.off_sites().is_empty());
        assert!(!state.shared().is_off_for(PAGE));
        assert_eq!(state.blocking(PAGE), Some(Blocking::On));
    }

    #[test]
    fn a_page_that_is_not_from_a_site_has_no_switch() {
        let mut state = state();
        assert_eq!(state.blocking("about:blank"), None);
        assert!(!state.turn("about:blank"));
        assert_eq!(state.button("about:blank").shape, site_button::Shape::Page);
    }

    #[test]
    fn a_new_document_starts_the_count_again() {
        let mut state = state();
        state.see(Seen::NewDocument(DOCUMENT));
        state.see(stop("https://ads.example.net/banner.js"));
        assert_eq!(state.count(), 1);
        state.see(Seen::NewDocument(DOCUMENT));
        assert_eq!(state.count(), 0);
    }

    #[test]
    fn a_request_that_came_before_its_document_is_counted_for_it() {
        let mut state = state();
        state.see(Seen::NewDocument(DOCUMENT));
        state.see(stop_of(OTHER, "https://ads.example.net/early.js"));
        state.see(Seen::NewDocument(OTHER));
        assert_eq!(state.count(), 1);
    }

    #[test]
    fn a_request_of_the_document_that_was_left_is_not_counted_for_the_next() {
        let mut state = state();
        state.see(Seen::NewDocument(DOCUMENT));
        state.see(stop("https://ads.example.net/late.js"));
        state.see(Seen::NewDocument(OTHER));
        assert_eq!(state.count(), 0);
    }

    #[test]
    fn the_list_is_taken_when_show_is_pressed_and_not_before() {
        let mut state = state();
        state.see(Seen::NewDocument(DOCUMENT));
        state.see(stop("https://ads.example.net/a.js"));
        state.open_panel();
        assert_eq!(state.press(Control::Show, PAGE), Pressed::Nothing);
        // More is blocked while the list is read: its rows do not move (rule SL5).
        state.see(stop("https://ads.example.net/b.js"));
        let panel = state.panel(PAGE).expect("a panel");
        assert_eq!(panel.view, View::List);
        assert!(panel.controls().contains(&Control::UpdateList));
        assert_eq!(state.press(Control::UpdateList, PAGE), Pressed::Nothing);
        let panel = state.panel(PAGE).expect("a panel");
        assert!(!panel.controls().contains(&Control::UpdateList));
        match state.press(Control::CopyList, PAGE) {
            Pressed::Copy(text) => assert!(text.contains("https://ads.example.net/b.js")),
            other => panic!("not a copy: {other:?}"),
        }
    }

    #[test]
    fn escape_goes_from_the_list_to_the_panel_and_from_the_panel_out() {
        let mut state = state();
        state.open_panel();
        state.press(Control::Show, PAGE);
        assert_eq!(state.escape(), Some(Control::Show));
        assert!(state.is_open());
        assert_eq!(state.escape(), None);
        assert!(!state.is_open());
    }

    #[test]
    fn something_is_blocked_only_where_the_blocker_runs_and_is_on() {
        let mut state = SiteState::new(Blocker::On, None);
        assert!(state.blocks_anything());
        state.set_blocking_on(false);
        assert!(!state.blocks_anything());
        state.set_blocking_on(true);
        assert!(state.blocks_anything());
        state.set_blocker(Blocker::Unavailable);
        assert!(!state.blocks_anything());
        assert!(!SiteState::new(Blocker::Off, None).blocks_anything());
    }

    #[test]
    fn clearing_asks_first_and_names_the_site_of_the_page() {
        let mut state = state();
        state.open_panel();
        assert_eq!(state.press(Control::ClearData, PAGE), Pressed::Nothing);
        let question = state.panel(PAGE).expect("a panel");
        assert_eq!(question.heading, "Clear cookies and data for example.org?");
        assert_eq!(
            question.description,
            "You will be signed out of example.org, and what it has stored on this computer \
             will be removed. Open pages of example.org will be reloaded."
        );
        assert_eq!(
            question.controls(),
            [Control::ClearCancel, Control::ClearConfirm]
        );
        // "Cancel" and Escape go back and clear nothing.
        assert_eq!(state.press(Control::ClearCancel, PAGE), Pressed::Nothing);
        assert_eq!(state.panel(PAGE).expect("a panel").view, View::Main);
        state.press(Control::ClearData, PAGE);
        assert_eq!(state.escape(), Some(Control::ClearData));
        assert_eq!(state.panel(PAGE).expect("a panel").view, View::Main);
        // A "Clear" with no question open does nothing.
        assert_eq!(state.press(Control::ClearConfirm, PAGE), Pressed::Nothing);
        state.open_panel();
        state.press(Control::ClearData, PAGE);
        // Another host of the same site is the same site (rule SD1).
        assert_eq!(
            state.press(Control::ClearConfirm, "https://shop.example.org/"),
            Pressed::Clear("example.org".to_owned())
        );
        assert_eq!(state.panel(PAGE).expect("a panel").view, View::Main);
    }

    #[test]
    fn nothing_is_cleared_once_the_tab_shows_another_site() {
        let mut state = state();
        state.open_panel();
        state.press(Control::ClearData, PAGE);
        assert_eq!(
            state.press(Control::ClearConfirm, "https://other.example.net/"),
            Pressed::Nothing
        );
        assert!(!state.is_open());
    }

    #[test]
    fn the_question_is_never_about_a_site_it_was_not_asked_for() {
        let mut state = state();
        state.open_panel();
        state.press(Control::ClearData, PAGE);
        let other = "https://other.example.net/";
        assert!(state.panel(other).is_none());
        assert_eq!(state.press(Control::ClearConfirm, other), Pressed::Nothing);
    }

    #[test]
    fn the_question_in_a_private_window_is_about_private_windows() {
        let mut state = state();
        let asked = |state: &mut SiteState| {
            state.open_panel();
            state.press(Control::ClearData, PAGE);
            state.panel(PAGE).expect("a panel").description
        };
        assert!(!asked(&mut state).contains("private windows"));
        state.set_window(WindowKind::Private);
        assert_eq!(
            asked(&mut state),
            "You will be signed out of example.org in private windows, and what it has stored \
             in private windows will be removed. Open pages of example.org in private windows \
             will be reloaded."
        );
    }

    #[test]
    fn a_private_window_says_how_long_a_site_is_kept() {
        let mut state = state();
        state.open_panel();
        let said = |state: &SiteState| {
            state
                .panel(PAGE)
                .expect("a panel")
                .every_word()
                .contains(&strings::CLEAR_PRIVATE.to_owned())
        };
        assert!(!said(&state));
        state.set_window(WindowKind::Private);
        assert!(said(&state));
    }

    #[test]
    fn nothing_is_blocked_and_there_is_no_switch_without_a_lists_file() {
        let mut state = SiteState::new(Blocker::Off, None);
        assert_eq!(state.blocking(PAGE), Some(Blocking::OffEverywhere));
        assert!(!state.turn(PAGE));
        let button = state.button(PAGE);
        assert_eq!(button.shape, site_button::Shape::ShieldStruck);
        state.open_panel();
        assert!(
            !state
                .panel(PAGE)
                .expect("a panel")
                .controls()
                .contains(&Control::Switch)
        );
    }

    #[test]
    fn the_sites_where_blocking_is_off_are_kept_in_the_profile() {
        let directory = tempfile::tempdir().expect("a directory");
        let profile = Profile::new(directory.path());
        let mut state = SiteState::new(Blocker::On, Some(profile.clone()));
        assert!(state.turn(PAGE));
        assert!(profile.read().expect("the file").contains("example.org"));
        // A new window reads it.
        let again = SiteState::new(Blocker::On, Some(profile));
        assert_eq!(again.blocking(PAGE), Some(Blocking::OffHere));
        assert!(again.shared().is_off_for(PAGE));
    }

    #[test]
    fn each_tab_keeps_its_own_count_and_the_panel_does_not_follow() {
        // The tab that is shown has its count; another tab's count is its own, and is told what
        // its page does while it is behind.
        let mut state = state();
        state.see(Seen::NewDocument(DOCUMENT));
        state.see(stop("https://ads.example.net/a.js"));
        state.open_panel();
        let mut behind = PageSite::default();
        behind.see(Seen::NewDocument(DOCUMENT));
        behind.see(stop("https://ads.example.net/b.js"));
        behind.see(stop("https://ads.example.net/c.js"));
        behind.see(stop("https://ads.example.net/e.js"));
        let first = state.swap_page(behind);
        assert_eq!(state.count(), 3);
        assert!(!state.is_open(), "the panel closes when the tab is left");
        // A tab that is behind goes on counting, and comes back with what it counted.
        let mut first = first;
        first.see(stop("https://ads.example.net/d.js"));
        let second = state.swap_page(first);
        assert_eq!(state.count(), 2, "the first tab counted a.js and d.js");
        drop(second);
    }
}
