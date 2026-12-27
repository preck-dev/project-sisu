// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window tells the engine for the location (issue #372, rule LP3 of
//! `docs/design/location.md`): which tabs show one of the window's own pages in front of the
//! page of the web, so that a page that watches is told its position only while it is on screen.
//!
//! The place itself is the window's setting, and the engine is given it with
//! [`crate::engine::Engine::set_place`]; the engine answers pages by itself
//! (`engine/location.rs`). What the window does for the page test of the place in Settings
//! (`preck-shell --check-place`, `check_place.rs`) is here too.

use super::*;
use crate::check_place;
use crate::permission::Feature;
use crate::settings::place;

impl App {
    /// Tells the permission rules and the engine where a position comes from (the setting
    /// `location.source`, rule LO1 of `docs/design/location.md`). Called at the start and when a
    /// setting changes. It asks the system for nothing (rule LS3). A change makes every site
    /// that was allowed under the other source be asked again (rule LO5), and a page that
    /// watches is told nothing more.
    pub(super) fn apply_source(&mut self) {
        let source = settings_window::source(&self.loaded.borrow().profile, &self.context);
        self.permissions
            .set_source(source, crate::permission::location::System::this());
        if let Some(engine) = &self.engine {
            engine.set_source(source);
        }
    }

    /// Tells the engine the place that the profile holds (the setting `location.place`), or that
    /// there is none. A page that watches is told when it is on screen (LP3), so a place that is
    /// chosen in Settings reaches it when Back shows the page again.
    pub(super) fn apply_place(&mut self) {
        let place = settings_window::place(&self.loaded.borrow().profile, &self.context);
        // The question for the location names the place as it is kept (rule LQ1).
        self.permissions.set_place(
            place
                .as_ref()
                .map(crate::permission::location::Place::shown),
        );
        if let Some(engine) = &self.engine {
            engine.set_place(place);
        }
    }

    /// Tells the engine, for each tab, whether something other than the page of the web is
    /// shown in front of it: Settings, the new tab page, the report, the downloads or the
    /// bookmarks. A page that watches is told nothing meanwhile, and what it missed when it is
    /// in front again. Cheap: the engine acts only on a change.
    pub(super) fn location_follow(&mut self) {
        let Some(engine) = &self.engine else {
            return;
        };
        for index in 0..self.tabs.len() {
            let covered = self
                .tabs
                .get(index)
                .is_some_and(|tab| tab.content != Content::Web);
            engine.set_covered_of(index, covered);
        }
    }

    /// Leaves the page of settings for the page that the tab was on (Back, rule EL9, and rule LQ3
    /// of `docs/design/location.md`: "Back shows the page again"): the page was there all the
    /// time, and the engine is asked for nothing. A tab that was on no page of the web shows the
    /// new tab page. A page that watches the position is told what it missed (rule LP3) when
    /// the window next looks ([`App::location_follow`]).
    pub(super) fn close_settings_page(&mut self) -> Task<Message> {
        // A proxy server that was typed is taken before its page is dropped.
        self.take_settings_draft();
        let tab = self.tabs.active_mut();
        let on_a_page = tab
            .page
            .url
            .as_deref()
            .is_some_and(|url| url != "about:blank");
        tab.content = if on_a_page {
            Content::Web
        } else {
            Content::default()
        };
        tab.restore_address();
        let focus = match tab.content {
            Content::Start(StartPage::NewTab) => Focus::Address,
            _ => Focus::Page,
        };
        self.refresh_settings();
        self.set_focus(focus)
    }

    /// The page test of the place in Settings (`check_place.rs`): the page of its server is the
    /// one the window starts on, and the profile has no place yet.
    pub(super) fn start_place_check(&mut self) -> Result<(), String> {
        let server = check_place::serve()
            .map_err(|error| format!("the server of the test could not start: {error}"))?;
        if self.loaded.borrow().profile.own.contains_key(place::ID) {
            return Err(
                "the page test of the place needs a profile that has no place chosen: give \
                 --profile a new folder"
                    .to_owned(),
            );
        }
        self.script = Some(Script::place_in_settings(self.options.screenshot.clone()));
        self.options.address = Some(server.page);
        Ok(())
    }

    /// In the page test of the place, every request of a page for the location is allowed, as the
    /// person would allow it: that test is about the place in Settings, and its page asks as it
    /// loads, with no click, which the question would refuse quietly (rule PG3). The question for
    /// the location, with its second line and its label, has a page test of its own
    /// (`tests/location_question_page.rs`). Nothing is changed anywhere else.
    pub(super) fn allow_location_for_the_check(
        &mut self,
        asks: Vec<PermissionAsk>,
    ) -> Vec<PermissionAsk> {
        if !self.options.check_place {
            return asks;
        }
        let mut rest = Vec::new();
        for ask in asks {
            if ask.feature() == Some(Feature::Geolocation) {
                ask.allow();
            } else {
                rest.push(ask);
            }
        }
        rest
    }

    /// What the window says of the page and of Settings, for the page test of the place.
    pub(super) fn place_facts(&self) -> check_place::Facts {
        let tab = self.tabs.active();
        let field = self
            .settings
            .as_ref()
            .and_then(|page| page.placing.as_ref());
        check_place::Facts {
            title: tab.page.title.clone(),
            page_shown: tab.content == Content::Web,
            settings_shown: tab.content == Content::Settings,
            on_place: self
                .settings
                .as_ref()
                .is_some_and(|page| page.focus == SettingsStop::Thing(place::ID)),
            field_open: field.is_some(),
            field_text: field.map(|field| field.text.clone()).unwrap_or_default(),
            field_line: field.and_then(|field| field.bad.clone()),
            field_matches: field.map(|field| field.matches.clone()).unwrap_or_default(),
            field_chosen: field.and_then(|field| field.chosen),
            by_keyboard: self.by_keyboard,
            kept: self.loaded.borrow().profile.own.get(place::ID).cloned(),
            in_file: self.loaded.borrow().store.as_ref().and_then(|store| {
                store
                    .open(&self.context)
                    .profile
                    .own
                    .get(place::ID)
                    .cloned()
            }),
            told_to_engine: self
                .engine
                .as_ref()
                .and_then(Engine::place)
                .map(|place| place.name().to_owned()),
        }
    }
}
