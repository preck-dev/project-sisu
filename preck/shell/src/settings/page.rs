// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The settings page as a machine that takes one key at a time (section 10 of
//! `docs/design/ux/settings.md`: rules EO1 to EO8, and the rules of sections 5 to 9 that say what
//! a key does). It holds what is shown, where the keyboard is, and the question that is open, and
//! it knows nothing of Iced: the window draws what it says and passes its keys and clicks to it,
//! and the tests press keys as a person does.

use super::fixed::{ChecksView, Updates, checks_view};
use super::keys::Keymap;
use super::profile::{Context, Lists, Profile, change, choose_mode};
use super::reset::plan;
use super::search::{self, Found};
use super::tree::{Back, Cat, Control, Kind, MODE_SETTINGS, Mode, Thing, shown_things, thing};
use super::window::{EXCEPTED, POPUPS};
use super::{place, proxy, towns};
use crate::search_engines;
use crate::strings::settings as words;

#[cfg(test)]
mod tests;

/// Whether the values of a setting are all on the page, with a circle each, and not in a list
/// that opens.
fn is_radio(id: &str) -> bool {
    matches!(
        id,
        "protection.mode" | "appearance.palette" | "search.engine"
    )
}

/// A place where Tab stops (rule EO2).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Stop {
    Search,
    /// The button that shows what can send something (rule EF11).
    Filter,
    /// The list of categories: one stop (rule EO3).
    Categories,
    /// "Put all settings back", at the end of General.
    PutAllBack,
    /// "Undo", after a putting back (rule ER8).
    Undo,
    /// A thing of the page, by name: a setting, a list, a button or a line.
    Thing(&'static str),
    /// "Put back" beside the mark of a setting (rule EE9).
    PutBack(&'static str),
    /// "Details" in the row of a search engine, by the engine's value.
    Details(&'static str),
    /// The link to the privacy policy of a search engine, by the engine's value.
    Policy(&'static str),
    /// A field of the proxy server (rule EG6).
    Field(ServerField),
    /// "Put all settings back" again, under the results of a search for it (rule EF8).
    FoundButton,
    /// The box of a question.
    Box,
    Cancel,
    Yes,
    /// "Done", in the view of section 9.
    Done,
}

/// The fields of the proxy server that are typed into. Its kind is the stop of the setting.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ServerField {
    Host,
    Port,
    User,
}

/// A key, as the page takes it (section 10.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Tab,
    ShiftTab,
    Up,
    Down,
    AltDown,
    Space,
    Enter,
    Escape,
    /// Ctrl+F: focus to the search field (a judgement of the specification).
    CtrlF,
}

/// Where the page was opened from (rule EL7).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenAt {
    /// From the menu or by its key: on General, with the keyboard in the search field.
    Menu,
    /// "Change mode" and "Settings for all sites" of the site button's panel.
    ChangeMode,
    /// "Open settings", shown when blocking is off for all sites or not working.
    OpenSettings,
    /// The place, as the button beside the site button opens it (rule LQ3 of
    /// `docs/design/location.md`): Privacy and protection, with the keyboard on the place.
    Place,
    /// "About" of the menu: the category About, with the keyboard on the list of categories.
    About,
    /// "Open settings" on the page of a load that the proxy made fail: the choice of the proxy.
    Proxy,
}

/// What a button of a list is (rule EO3).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ListButton {
    /// "Remove" on a row.
    Remove(usize),
    Add,
    RemoveAll,
    /// "Change" beside a key of a command, by the number of the command and of the key.
    KeyChange(usize, usize),
    KeyRemove(usize, usize),
    KeyAdd(usize),
    KeyPutBack(usize),
    /// "Use it here instead" and "Cancel", while the row says that the keys belong to another command.
    KeyUse(usize),
    KeyCancel(usize),
}

/// The facts of the system and of the build that the page states.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// The version that is running (rule EB1).
    pub version: String,
    /// The folder for downloads, for this account.
    pub folder: String,
    /// The folder where what the person does is kept; none where nothing is kept.
    pub data_folder: Option<String>,
    /// Whether this is the default browser, when the system says.
    pub default_browser: Option<bool>,
    /// The date of the blocking lists, when they have one.
    pub lists_date: Option<String>,
    /// Settings opened from a private window (rule EL8).
    pub private: bool,
    /// The lines of the file that is not used (rule EA2).
    pub file_lines: Vec<String>,
    /// Lines at the top of the page that this build adds (follow-up 18 of the specification).
    pub notices: Vec<String>,
    /// The window is drawn in the colours of a contrast theme of the system.
    pub contrast_theme: bool,
    /// The system asks for less motion.
    pub system_less_motion: bool,
}

/// A question that holds the keyboard until it is answered (rule EO6).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Question {
    pub heading: String,
    /// The lines under the heading.
    pub lines: Vec<String>,
    /// The rows of the question of rule ER4, each with what it sets going (rule ER5).
    pub rows: Vec<(String, Option<String>)>,
    /// The box of rule ER6, and whether it is ticked.
    pub box_label: Option<&'static str>,
    pub ticked: bool,
    /// The lines under the rows and the box.
    pub notes: Vec<String>,
    pub yes: String,
    from: Stop,
    from_on: Option<String>,
    what: Answer,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Answer {
    /// Put everything back.
    Reset,
    /// Change the profile to this one.
    Apply(Box<Profile>, Vec<String>),
    /// Empty a list.
    RemoveAll(&'static str),
}

/// The field that "Add a site" opens (rule EP5).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AddField {
    /// The list that it adds to.
    pub list: &'static str,
    pub text: String,
    /// "... is not the name of a site", under the field.
    pub bad: Option<String>,
}

/// The field that the button of the place opens (issues #373 and #374, rule LP2 of
/// `docs/design/location.md`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PlaceField {
    pub text: String,
    /// The line under the field: what was typed was refused (`place_bad`, `place_beyond`), or no
    /// town of the list begins as it does (`place_none_found`).
    pub bad: Option<String>,
    /// The towns of the list whose names begin as the text does, the largest first, at most
    /// [`towns::MOST_SHOWN`], as the list shows them. A name that is typed and not picked
    /// chooses nothing (rule LP2).
    pub matches: Vec<String>,
    /// The one of them that the arrow keys are on, which Enter picks.
    pub chosen: Option<usize>,
}

/// A row that waits for new keys (rule EK2).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Waiting {
    /// The number of the command in the list of commands.
    pub command: usize,
    /// The key that is being changed, if one is.
    pub replacing: Option<String>,
    /// What the row says when keys were refused or belong to another command.
    pub line: Option<String>,
    /// Keys that belong to another command, waiting for "Use it here instead".
    pub pending: Option<String>,
}

pub struct Page {
    pub context: Context,
    pub keymap: Keymap,
    pub profile: Profile,
    pub facts: Facts,
    pub cat: Cat,
    /// What is typed in the search field (rule EF1).
    pub text: String,
    /// The button of rule EF11 is pressed.
    pub leaves: bool,
    pub focus: Stop,
    /// The value that a list that opens, or the two modes, are on (rule EO4).
    pub on: Option<String>,
    /// A list that opens is open.
    pub open: bool,
    /// The button of a list that has the keyboard.
    pub inside: usize,
    pub question: Option<Question>,
    /// What "Undo" gives back (rule ER8).
    pub undo: Option<Profile>,
    /// What was said, without moving the keyboard (rule ED5).
    pub said: Vec<String>,
    /// The line beside "Put all settings back" (rules ER7, ER8).
    pub reset_line: Option<String>,
    /// Lines under a thing, after an act (rules EP5, EP6): the thing, the line.
    pub after_act: Vec<(&'static str, String)>,
    pub adding: Option<AddField>,
    /// What is typed in a field of the proxy server and not yet taken: it is taken on Enter and
    /// when the keyboard leaves the field, so that no half-typed address is ever used.
    pub draft: Option<(ServerField, String)>,
    /// The field of the place, while it is open.
    pub placing: Option<PlaceField>,
    pub waiting: Option<Waiting>,
    /// The view of section 9: two switches, once.
    pub new_view: bool,
    /// Buttons of the page that the window has to carry out: the thing, by name.
    pub pressed: Vec<&'static str>,
    /// The policy that a press asked for, for the window to open: its address.
    pub policy: Option<&'static str>,
    /// The search engine whose details are shown: one at a time.
    pub details: Option<&'static str>,
    /// Counts every change of the profile, so that the window can write it and apply it.
    pub revision: u64,
}

impl Page {
    /// Whether the keyboard is on the row for the place of the location, the row that stands
    /// at the end of Privacy and protection (issue #472, W6): the window then shows the end of
    /// the page, so that the form under the row and its list of towns are in view.
    pub fn keyboard_is_on_place(&self) -> bool {
        self.focus == Stop::Thing(place::ID)
    }

    /// Everything that says where on the page the keyboard is: the stop, and what the arrow keys
    /// move while the stop stays (the category, the value of a list or of the modes and whether
    /// the list is open, the button of a list, the town). What is typed is not in it.
    pub fn keyboard_place(&self) -> impl PartialEq + use<> {
        (
            self.focus,
            self.cat,
            self.on.clone(),
            self.open,
            self.inside,
            self.placing.as_ref().and_then(|field| field.chosen),
        )
    }

    /// Opens the page (rule EL3, EL7).
    pub fn open(
        context: Context,
        keymap: Keymap,
        profile: Profile,
        facts: Facts,
        at: OpenAt,
    ) -> Page {
        let (cat, focus) = match at {
            OpenAt::Menu => (Cat::General, Stop::Search),
            OpenAt::ChangeMode => (Cat::Privacy, Stop::Thing("protection.mode")),
            OpenAt::OpenSettings => (Cat::Privacy, Stop::Thing("blocking.enabled")),
            OpenAt::Place => (Cat::Privacy, Stop::Thing(place::ID)),
            OpenAt::About => (Cat::About, Stop::Categories),
            OpenAt::Proxy => (Cat::General, Stop::Thing(proxy::CHOICE)),
        };
        let mut page = Page {
            context,
            keymap,
            profile,
            facts,
            cat,
            text: String::new(),
            leaves: false,
            focus,
            on: None,
            open: false,
            inside: 0,
            question: None,
            undo: None,
            said: Vec::new(),
            reset_line: None,
            after_act: Vec::new(),
            adding: None,
            draft: None,
            placing: None,
            waiting: None,
            new_view: false,
            pressed: Vec::new(),
            policy: None,
            details: None,
            revision: 0,
        };
        // A place that the build does not show falls back to the first stop.
        if !page.stops().contains(&page.focus) {
            page.focus = Stop::Search;
        }
        page.land();
        page
    }

    /// The view of section 9 (rule EU3): "Two new settings", with the two switches and "Done".
    pub fn open_two_new_settings(
        context: Context,
        keymap: Keymap,
        profile: Profile,
        facts: Facts,
    ) -> Page {
        let mut page = Page::open(context, keymap, profile, facts, OpenAt::Menu);
        page.new_view = true;
        page.focus = page.stops().first().copied().unwrap_or(Stop::Done);
        page.land();
        page
    }

    // ---------- what is shown ----------

    /// The value in force of a setting.
    pub fn value(&self, id: &str) -> String {
        self.profile.in_force(&self.context, id)
    }

    /// What a search found, for the text that is typed.
    pub fn found(&self) -> Found {
        search::search(&self.context, &self.keymap, &self.profile, &self.text)
    }

    /// The things that the page shows now, in the order of the page: the results of a search, the
    /// ones that can send something, a category, or the two switches of section 9.
    pub fn shown(&self) -> Vec<&'static Thing> {
        if self.new_view {
            return super::tree::CHECKS
                .into_iter()
                .map(thing)
                .filter(|thing| self.profile.shown(&self.context, thing))
                .collect();
        }
        if !self.text.trim().is_empty() {
            return self.found().found;
        }
        if self.leaves {
            return search::can_leave(&self.context, &self.profile);
        }
        shown_things()
            .filter(|thing| thing.cat == self.cat && self.profile.shown(&self.context, thing))
            .collect()
    }

    /// Whether a setting carries the mark "Changed by you" (rule EE9).
    pub fn is_changed(&self, thing: &Thing) -> bool {
        self.profile
            .changed_by_you(&self.context)
            .iter()
            .any(|changed| changed.id == thing.id)
    }

    /// Whether the file fixes a setting.
    pub fn is_fixed(&self, id: &str) -> bool {
        self.profile.fixed.contains_key(id)
    }

    /// What About and the switch for the lists show (rule EA4).
    pub fn checks(&self) -> ChecksView {
        checks_view(&self.context, &self.profile)
    }

    /// The lines under a thing, beside its sentence (rules EE1, EE9, EA4, EP5, EP6).
    pub fn lines_of(&self, thing: &Thing) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for line in thing.always {
            if self.context.build.says(line) {
                lines.push((*line).to_owned());
            }
        }
        if thing.id == "protection.mode" {
            for (id, line) in &self.after_act {
                if *id == thing.id {
                    lines.push(line.clone());
                }
            }
            return lines;
        }
        if self.is_fixed(thing.id) {
            lines.push(words::FIXED_LINE.to_owned());
        }
        if self.is_greyed(thing.id) {
            lines.push(words::THEME_KAAMOS.to_owned());
        }
        if thing.id == "accessibility.motion_pages" &&
            self.facts.system_less_motion &&
            self.value(thing.id) == "off"
        {
            lines.push(words::MOTION_SYSTEM.to_owned());
        }
        if thing.is_check() && self.value(thing.id) == "off" {
            let managed = thing.id == "updates.automatic" &&
                self.profile.fixed.get(thing.id).map(String::as_str) == Some("off");
            // Where "Check now" is not on the page, the line that speaks of it would point at
            // nothing, and the line of rule EA4 stands in its place (rule EE10).
            let check_now = self
                .profile
                .shown(&self.context, super::tree::thing("check now"));
            if managed || (thing.id == "updates.automatic" && !check_now) {
                lines.push(words::FIXED_NO_CHECK.to_owned());
            } else if thing.id == "updates.automatic" {
                lines.push(words::UPDATES_OFF.to_owned());
            } else if let Some(date) = &self.facts.lists_date {
                lines.push(words::fill(words::LISTS_DATE, &[("date", date)]));
                lines.push(words::fill(words::LISTS_OFF, &[("date", date)]));
            }
        }
        if thing.id == "blocking.update_lists" &&
            self.value(thing.id) == "on" &&
            let Some(date) = &self.facts.lists_date
        {
            lines.push(words::fill(words::LISTS_DATE, &[("date", date)]));
        }
        if thing.id == "site_data.keep_for_sites" && self.value("site_data.clear_on_close") != "on"
        {
            lines.push(words::KEEP_UNUSED.to_owned());
        }
        if thing.id == proxy::CHOICE {
            self.proxy_lines(&mut lines);
        }
        for (id, line) in &self.after_act {
            if *id == thing.id {
                lines.push(line.clone());
            }
        }
        lines
    }

    /// The lines under the choice of the proxy (rule EG6): what was read from the system, why
    /// nothing is loaded, what a proxy does not reach, and on Windows what it costs.
    fn proxy_lines(&self, lines: &mut Vec<String>) {
        let system = &self.context.system;
        let choice = self.value(proxy::CHOICE);
        match choice.as_str() {
            proxy::UNCHOSEN => lines.push(words::PROXY_UNREADABLE.to_owned()),
            proxy::SYSTEM => {
                match &system.named {
                    Some(named) => {
                        if let Some(only) = named.only {
                            let other = if only == "http:" { "https:" } else { "http:" };
                            lines.push(words::fill(
                                words::SYSTEM_ONLY,
                                &[
                                    ("server", &named.servers.join(", ")),
                                    ("only", only),
                                    ("other", other),
                                ],
                            ));
                        } else if !named.servers.is_empty() {
                            lines.push(words::fill(
                                words::SYSTEM_USES,
                                &[("server", &named.servers.join(", "))],
                            ));
                        }
                        if named.unusable && named.only.is_none() {
                            lines.push(words::SYSTEM_UNREADABLE.to_owned());
                        }
                        if named.star {
                            lines.push(words::SYSTEM_STAR.to_owned());
                        }
                    },
                    None if system.windows => lines.push(words::SYSTEM_UNREADABLE.to_owned()),
                    None => lines.push(words::SYSTEM_NONE.to_owned()),
                }
                if system.linux {
                    lines.push(words::SYSTEM_ENV_ONLY.to_owned());
                }
            },
            _ => {},
        }
        let proxied =
            choice == proxy::MANUAL || (choice == proxy::SYSTEM && system.named.is_some());
        if proxied {
            lines.push(words::PROXY_OPENED_DOWNLOADS.to_owned());
            if system.windows {
                lines.push(words::PROXY_CERTIFICATES.to_owned());
            }
        }
    }

    /// What a field of the proxy server holds: what is being typed, or else what is stored.
    pub fn server_text(&self, field: ServerField) -> String {
        if let Some((typed, text)) = &self.draft &&
            *typed == field
        {
            return text.clone();
        }
        let server = proxy::Server::of(&self.profile);
        match field {
            ServerField::Host => server.host,
            ServerField::Port => server.port,
            ServerField::User => server.user,
        }
    }

    /// Typing into the field of the proxy server that has the keyboard.
    pub fn type_server(&mut self, text: &str) {
        let Stop::Field(field) = self.focus else {
            return;
        };
        let text = match field {
            ServerField::Host => proxy::typed_host(text),
            ServerField::Port => proxy::typed_port(text),
            ServerField::User => proxy::typed_user(text),
        };
        self.said.clear();
        self.draft = Some((field, text));
    }

    /// Takes what was typed into the profile (rule EG6: a server that is not complete is kept
    /// as typed, and the choice stays).
    pub fn take_draft(&mut self) {
        let Some((field, text)) = self.draft.take() else {
            return;
        };
        let mut server = proxy::Server::of(&self.profile);
        let before = server.clone();
        match field {
            // `server:port` typed as the server gives the port its field too.
            ServerField::Host => match proxy::host_and_port(&text) {
                Some((host, port)) => {
                    server.host = host.to_owned();
                    server.port = port.to_owned();
                },
                None => server.host = text,
            },
            ServerField::Port => server.port = text,
            ServerField::User => server.user = text,
        }
        if server == before {
            return;
        }
        let mut next = self.profile.clone();
        next.own.insert(proxy::SERVER.to_owned(), server.stored());
        self.set_profile(next);
    }

    /// Whether a setting is greyed because another one leaves it nothing to do: light or dark,
    /// while the palette is the one that is dark only.
    pub fn is_greyed(&self, id: &str) -> bool {
        id == "appearance.theme" && self.value("appearance.palette") == "kaamos"
    }

    /// The rows of a list of sites or of answers, as they are written (rule EP5). While a search
    /// is on, the rows that match are shown, and all of them if none does (rule EF5).
    pub fn rows_of(&self, id: &str) -> Vec<String> {
        let all: Vec<String> = match id {
            "site_data.keep_for_sites" => self.profile.lists.keep.clone(),
            "blocking.off_for_sites" => self.profile.lists.off_sites.clone(),
            EXCEPTED => self.profile.lists.excepted.clone(),
            POPUPS => self.profile.lists.popups.clone(),
            proxy::BYPASS => self.profile.lists.bypass.clone(),
            _ => self
                .profile
                .lists
                .answers
                .iter()
                .map(|answer| answer.row())
                .collect(),
        };
        self.matching(all)
    }

    fn matching(&self, rows: Vec<String>) -> Vec<String> {
        let typed = search::words_of(&self.text);
        if typed.is_empty() {
            return rows;
        }
        let matched: Vec<String> = rows
            .iter()
            .filter(|row| {
                let found = search::words_of(row);
                typed.iter().all(|word| {
                    found
                        .iter()
                        .any(|candidate| candidate.starts_with(word.as_str()))
                })
            })
            .cloned()
            .collect();
        if matched.is_empty() { rows } else { matched }
    }

    /// The buttons of a list, in the order of reading (rule EO3).
    pub fn buttons_of(&self, id: &str) -> Vec<ListButton> {
        let mut buttons = Vec::new();
        match id {
            "keys.changed" => {
                for (index, command) in self.keymap.commands.iter().enumerate() {
                    let keys = self.keymap.keys_of(&self.profile, &command.name);
                    if !command.fixed {
                        for key in 0..keys.len() {
                            buttons.push(ListButton::KeyChange(index, key));
                            buttons.push(ListButton::KeyRemove(index, key));
                        }
                        buttons.push(ListButton::KeyAdd(index));
                    }
                    if self.profile.keys.contains_key(&command.name) {
                        buttons.push(ListButton::KeyPutBack(index));
                    }
                    if self
                        .waiting
                        .as_ref()
                        .is_some_and(|w| w.command == index && w.pending.is_some())
                    {
                        buttons.push(ListButton::KeyUse(index));
                        buttons.push(ListButton::KeyCancel(index));
                    }
                }
            },
            _ => {
                let rows = self.rows_of(id).len();
                for row in 0..rows {
                    buttons.push(ListButton::Remove(row));
                }
                if id == "site_data.keep_for_sites" || id == proxy::BYPASS {
                    buttons.push(ListButton::Add);
                }
                if rows > 0 {
                    buttons.push(ListButton::RemoveAll);
                }
            },
        }
        buttons
    }

    // ---------- where Tab stops ----------

    /// Rule EO2: the places where Tab stops, in order, for what the page shows. A question holds
    /// the keyboard (rule EO6).
    pub fn stops(&self) -> Vec<Stop> {
        if let Some(question) = &self.question {
            let mut stops = Vec::new();
            if question.box_label.is_some() {
                stops.push(Stop::Box);
            }
            stops.push(Stop::Cancel);
            stops.push(Stop::Yes);
            return stops;
        }
        let mut stops: Vec<Stop> = Vec::new();
        if self.new_view {
            for thing in self.shown() {
                stops.push(Stop::Thing(thing.id));
                if self.is_changed(thing) {
                    stops.push(Stop::PutBack(thing.id));
                }
            }
            stops.push(Stop::Done);
            return stops;
        }
        stops.extend([Stop::Search, Stop::Filter, Stop::Categories]);
        for thing in self.shown() {
            stops.push(Stop::Thing(thing.id));
            if thing.id == proxy::SERVER {
                stops.extend([
                    Stop::Field(ServerField::Host),
                    Stop::Field(ServerField::Port),
                    Stop::Field(ServerField::User),
                ]);
            }
            if thing.id == "search.engine" {
                stops.extend(
                    self.context
                        .engines
                        .iter()
                        .filter_map(|engine| search_engines::find(&engine.id))
                        .flat_map(|engine| {
                            let policy = (self.details == Some(engine.id))
                                .then_some(Stop::Policy(engine.id));
                            std::iter::once(Stop::Details(engine.id)).chain(policy)
                        }),
                );
            }
            if thing.is_setting() && self.is_changed(thing) {
                stops.push(Stop::PutBack(thing.id));
            }
        }
        if !self.text.trim().is_empty() && self.found().button {
            stops.push(Stop::FoundButton);
        }
        if self.puts_all_back_here() {
            stops.push(Stop::PutAllBack);
        }
        if self.undo.is_some() {
            stops.push(Stop::Undo);
        }
        stops
    }

    /// Whether "Put all settings back" stands at the end of what is shown: the General category
    /// (rule ER2).
    pub fn puts_all_back_here(&self) -> bool {
        self.cat == Cat::General && self.text.trim().is_empty() && !self.leaves
    }

    /// Whether this thing's keyboard stop is a list that opens.
    fn is_choice(&self, id: &str) -> bool {
        let thing = thing(id);
        thing.control == Control::Choice && !self.context.values_of(thing).is_empty()
    }

    fn is_list(&self, id: &str) -> bool {
        matches!(thing(id).control, Control::List | Control::Keys)
    }

    /// Where the keyboard has just arrived: a list that opens, or the modes, is on its value in
    /// force (rule EO4); a list of buttons is on its first.
    fn land(&mut self) {
        self.open = false;
        self.inside = 0;
        self.on = match self.focus {
            // The ring of the engines is drawn on one of their circles, so a value that names
            // no engine lands on the one that is searched with.
            Stop::Thing(id @ "search.engine") => {
                Some(search_engines::engine(&self.value(id)).id.to_owned())
            },
            Stop::Thing(id) if self.is_choice(id) => Some(self.value(id)),
            _ => None,
        };
    }

    fn set_focus(&mut self, focus: Stop) {
        if let Some((field, _)) = &self.draft &&
            focus != Stop::Field(*field)
        {
            self.take_draft();
        }
        // The field of "Add a site" belongs to its list.
        if self
            .adding
            .as_ref()
            .is_some_and(|field| focus != Stop::Thing(field.list))
        {
            self.adding = None;
        }
        // The field of the place is open only while the keyboard is on the place.
        if focus != Stop::Thing(place::ID) {
            self.placing = None;
        }
        self.focus = focus;
        self.land();
    }

    // ---------- typing ----------

    /// Rule EF1: the search, as each letter is typed. It sends nothing and keeps nothing (rule
    /// EF12). The line of rule EF5 is said.
    pub fn type_search(&mut self, text: &str) {
        self.text = text.to_owned();
        self.leaves = false;
        self.said = Vec::new();
        if text.trim().is_empty() {
            return;
        }
        let result = self.found();
        if let Some(line) = result.line {
            self.said.push(line);
        }
        for sentence in result.none {
            self.said.push(sentence.to_owned());
        }
    }

    /// The text of the field that "Add a site" opened.
    pub fn type_site(&mut self, text: &str) {
        if let Some(field) = &mut self.adding {
            field.text = text.to_owned();
            field.bad = None;
        }
    }

    /// The text of the field of the place, which the button of the place opened (rule LP2). The
    /// towns whose names begin as it does are looked for in the list that is in the build, which
    /// sends nothing anywhere (rule LO2), and when none does and a letter was typed the line says
    /// so.
    pub fn type_place(&mut self, text: &str) {
        if let Some(field) = &mut self.placing {
            field.text = text.to_owned();
            field.matches = towns::list()
                .find(text, towns::MOST_SHOWN)
                .into_iter()
                .map(|town| town.shown().to_owned())
                .collect();
            field.chosen = None;
            field.bad = (field.matches.is_empty() && text.chars().any(char::is_alphabetic))
                .then(|| crate::strings::location::PLACE_NONE_FOUND.to_owned());
        }
    }

    /// Rule EF11: the button that shows what can send something.
    pub fn show_leaves(&mut self) {
        self.text.clear();
        self.leaves = !self.leaves;
        self.said = Vec::new();
    }

    /// Whether the page is waiting for new keys, which no other key may do anything for (rule
    /// EK2).
    pub fn is_waiting_for_keys(&self) -> bool {
        self.waiting.is_some()
    }

    // ---------- keys ----------

    /// One key (section 10.1). Returns whether the page used it; Escape that it did not use is
    /// the window's own.
    pub fn press(&mut self, key: Key) -> bool {
        self.said.clear();
        if self.waiting.is_some() && key != Key::Escape {
            return true;
        }
        match key {
            Key::Tab | Key::ShiftTab => {
                let order = self.stops();
                let at = order
                    .iter()
                    .position(|stop| *stop == self.focus)
                    .unwrap_or(0);
                let next = if key == Key::Tab {
                    (at + 1) % order.len()
                } else {
                    (at + order.len() - 1) % order.len()
                };
                if let Some(stop) = order.get(next) {
                    self.set_focus(*stop);
                }
                true
            },
            Key::Up | Key::Down => {
                self.arrow(key == Key::Down);
                true
            },
            Key::AltDown => {
                if let Stop::Thing(id) = self.focus &&
                    self.question.is_none() &&
                    !is_radio(id) &&
                    !self.is_greyed(id) &&
                    self.is_choice(id)
                {
                    self.open = true;
                }
                true
            },
            Key::Escape => self.escape(),
            Key::CtrlF => {
                if self.question.is_none() && !self.new_view {
                    self.set_focus(Stop::Search);
                }
                true
            },
            Key::Space | Key::Enter => {
                self.activate();
                true
            },
        }
    }

    fn arrow(&mut self, down: bool) {
        if self.question.is_some() {
            return;
        }
        match self.focus {
            Stop::Categories if self.text.trim().is_empty() => {
                // Rule EO3: looking changes nothing.
                let at = self.cat.index();
                let count = Cat::ALL.len();
                let next = if down {
                    (at + 1) % count
                } else {
                    (at + count - 1) % count
                };
                self.cat = Cat::ALL[next];
                self.leaves = false;
            },
            Stop::Thing("protection.mode") => {
                // Rule EO4: an arrow moves to the other mode and does not choose it.
                let now = self
                    .on
                    .clone()
                    .and_then(|id| Mode::from_id(&id))
                    .unwrap_or(self.profile.mode);
                self.on = Some(now.other().id().to_owned());
            },
            Stop::Thing(id @ ("appearance.palette" | "search.engine")) => self.move_on(id, down),
            Stop::Thing(id) if self.is_choice(id) => {
                if !self.open {
                    return;
                }
                self.move_on(id, down);
            },
            Stop::Thing(id) if self.is_list(id) => {
                let count = self.buttons_of(id).len();
                if count > 0 {
                    self.inside = if down {
                        (self.inside + 1).min(count - 1)
                    } else {
                        self.inside.saturating_sub(1)
                    };
                }
            },
            // The towns that the field of the place found: down goes onto the first and then on,
            // and up goes back, and off the first it leaves them (rule LP2).
            Stop::Thing(id) if id == place::ID => {
                if let Some(field) = &mut self.placing {
                    let count = field.matches.len();
                    field.chosen = match (field.chosen, down) {
                        (_, _) if count == 0 => None,
                        (None, true) => Some(0),
                        (Some(at), true) => Some((at + 1).min(count - 1)),
                        (Some(0) | None, false) => None,
                        (Some(at), false) => Some(at - 1),
                    };
                }
            },
            _ => {},
        }
    }

    /// Moves to the value after or before the one the keyboard is on, round the end.
    fn move_on(&mut self, id: &str, down: bool) {
        let values = self.context.values_of(thing(id));
        let at = values
            .iter()
            .position(|(stored, _)| Some(stored) == self.on.as_ref());
        let count = values.len();
        // Where the value in force is not one of the list (a proxy that could not be read),
        // down goes to the first and up to the last.
        let next = match at {
            Some(at) if down => (at + 1) % count,
            Some(at) => (at + count - 1) % count,
            None if down => 0,
            None => count.saturating_sub(1),
        };
        self.on = values.get(next).map(|(stored, _)| stored.clone());
    }

    fn escape(&mut self) -> bool {
        if self.question.is_some() {
            self.cancel_question();
            return true;
        }
        if self.waiting.take().is_some() ||
            self.draft.take().is_some() ||
            self.adding.take().is_some() ||
            self.placing.take().is_some() ||
            self.open
        {
            self.open = false;
            if let Stop::Thing(id) = self.focus &&
                self.is_choice(id)
            {
                self.on = Some(self.value(id));
            }
            return true;
        }
        if !self.text.is_empty() {
            // Rule EF9: Escape clears the search and puts focus in the field.
            self.text.clear();
            self.set_focus(Stop::Search);
            return true;
        }
        false
    }

    fn activate(&mut self) {
        if self.question.is_some() {
            match self.focus {
                Stop::Box => {
                    if let Some(question) = &mut self.question {
                        question.ticked = !question.ticked;
                    }
                },
                Stop::Cancel => self.cancel_question(),
                _ => self.answer_question(),
            }
            return;
        }
        match self.focus {
            Stop::Search | Stop::Categories | Stop::Box | Stop::Cancel | Stop::Yes => {},
            Stop::Filter => self.show_leaves(),
            Stop::PutAllBack | Stop::FoundButton => self.ask_to_put_all_back(),
            Stop::Undo => {
                if let Some(before) = self.undo.take() {
                    self.profile = before;
                    self.revision += 1;
                    self.set_focus(if self.puts_all_back_here() {
                        Stop::PutAllBack
                    } else {
                        Stop::Search
                    });
                    self.reset_line = None;
                    self.said = vec![words::RESET_UNDONE.to_owned()];
                }
            },
            Stop::Done => {
                self.new_view = false;
                self.profile.made.asked = true;
                self.revision += 1;
                self.cat = Cat::General;
                self.set_focus(Stop::Search);
            },
            Stop::PutBack(id) => self.put_back_one(id),
            Stop::Field(_) => self.take_draft(),
            Stop::Details(id) => {
                self.details = (self.details != Some(id)).then_some(id);
            },
            Stop::Policy(id) => {
                self.policy = search_engines::find(id).map(|engine| engine.policy);
            },
            Stop::Thing(id) => self.activate_thing(id),
        }
    }

    fn activate_thing(&mut self, id: &'static str) {
        let target = thing(id);
        if self.is_greyed(id) {
            return;
        }
        if is_radio(id) {
            let to = self.on.clone().unwrap_or_else(|| self.value(id));
            self.change_setting(id, &to, Stop::Thing(id));
            return;
        }
        match target.control {
            Control::Switch => {
                let now = self.value(id);
                let Some(next) = super::profile::other_value(&self.context, target, &now) else {
                    return;
                };
                self.change_setting(id, &next, Stop::Thing(id));
            },
            Control::Choice => {
                let values = self.context.values_of(target);
                if values.is_empty() {
                    return;
                }
                if self.open {
                    let value = self.on.clone().unwrap_or_else(|| self.value(id));
                    self.open = false;
                    // The value in force need not be one of the list: then nothing was chosen.
                    if values.iter().any(|(stored, _)| *stored == value) {
                        self.change_setting(id, &value, Stop::Thing(id));
                    }
                } else {
                    self.open = true;
                }
            },
            Control::List | Control::Keys => {
                let buttons = self.buttons_of(id);
                if let Some(button) = buttons.get(self.inside).cloned() {
                    self.press_list_button(id, button);
                }
            },
            Control::Place => {
                // The button opens the field, and while it is open it keeps what was typed.
                if self.placing.is_some() {
                    self.keep_place();
                } else {
                    self.placing = Some(PlaceField::default());
                }
            },
            Control::DataFolder => {
                if self.facts.data_folder.is_some() {
                    self.pressed.push(id);
                }
            },
            Control::Button | Control::Folder | Control::Line => {
                if target.kind != Kind::Line || id == "default browser" {
                    self.pressed.push(id);
                }
            },
        }
    }

    /// A setting is changed where it stands (rule EE5).
    fn change_setting(&mut self, id: &'static str, value: &str, from: Stop) {
        let result = change(&self.context, &self.profile, id, value);
        if !result.ok {
            self.said = result.said;
            self.on = if self.is_choice(id) {
                Some(self.value(id))
            } else {
                None
            };
            return;
        }
        if result.asks {
            let heading = result.heading.unwrap_or(words::Q_CLOSE_HEADING).to_owned();
            self.question = Some(Question {
                heading,
                lines: result.lines,
                rows: Vec::new(),
                box_label: None,
                ticked: false,
                notes: Vec::new(),
                yes: result.yes.to_owned(),
                from,
                // Rule EO6: after "Cancel" the keyboard is on the value in force.
                from_on: if self.is_choice(id) {
                    Some(self.value(id))
                } else {
                    None
                },
                what: Answer::Apply(Box::new(result.after), result.said),
            });
            self.set_focus_keeping(Stop::Cancel);
            return;
        }
        self.apply(result.after, result.said, id);
    }

    /// Sets the profile after a change, as rules ER8 and EE5 say.
    fn apply(&mut self, after: Profile, said: Vec<String>, id: &'static str) {
        if after != self.profile {
            // Rule ER8: "Undo" stays until another setting is changed.
            self.undo = None;
            self.reset_line = None;
            self.revision += 1;
        }
        self.profile = after;
        self.said = said;
        if id == "protection.mode" {
            self.after_act.retain(|(other, _)| *other != id);
            let line = if self.profile.mode == Mode::PrivacyFirst {
                words::MODE_PF_ON
            } else {
                words::MODE_UF_ON
            };
            if self.said.is_empty() {
                self.said = vec![line.to_owned(), words::MODE_PAGES.to_owned()];
            }
            self.after_act.push((id, line.to_owned()));
            self.after_act.push((id, words::MODE_PAGES.to_owned()));
        }
        if id == "blocking.enabled" {
            self.after_act.retain(|(other, _)| *other != id);
            self.after_act.push((id, words::PAGES_LINE.to_owned()));
        }
        self.on = if self.is_choice(id) {
            Some(self.value(id))
        } else {
            None
        };
        if id == "protection.mode" {
            self.on = Some(self.profile.mode.id().to_owned());
        }
    }

    fn set_focus_keeping(&mut self, focus: Stop) {
        self.focus = focus;
        self.open = false;
    }

    fn put_back_one(&mut self, id: &'static str) {
        let target = thing(id);
        let usual = self
            .profile
            .usual(&self.context, target)
            .unwrap_or_default();
        self.change_setting(id, &usual, Stop::Thing(id));
        if self.question.is_none() {
            self.set_focus(Stop::Thing(id));
        }
        if id == place::ID && self.question.is_none() && usual.is_empty() {
            self.said = vec![crate::strings::location::PLACE_GONE.to_owned()];
        }
    }

    // ---------- the question ----------

    fn cancel_question(&mut self) {
        if let Some(question) = self.question.take() {
            self.focus = question.from;
            self.on = question.from_on;
            self.open = false;
        }
    }

    fn answer_question(&mut self) {
        let Some(question) = self.question.take() else {
            return;
        };
        self.focus = question.from;
        self.on = question.from_on.clone();
        self.open = false;
        match question.what {
            Answer::Reset => {
                let done = plan(&self.context, &self.profile, question.ticked);
                if done.rows.is_empty() {
                    // The question listed nothing and the box was left as it was.
                    self.said = vec![words::RESET_NONE_DONE.to_owned()];
                    self.reset_line = Some(words::RESET_NONE_DONE.to_owned());
                } else {
                    self.undo = Some(self.profile.clone());
                    self.profile = done.after;
                    self.revision += 1;
                    self.said = vec![words::RESET_DONE.to_owned()];
                    self.reset_line = Some(words::RESET_DONE.to_owned());
                }
            },
            Answer::Apply(after, said) => {
                let id: &'static str = match question.from {
                    Stop::Thing(id) | Stop::PutBack(id) => id,
                    _ => "",
                };
                self.apply(*after, said, id);
                if let Stop::Thing(id) = self.focus {
                    self.on = if id == "protection.mode" {
                        Some(self.profile.mode.id().to_owned())
                    } else if self.is_choice(id) {
                        Some(self.value(id))
                    } else {
                        None
                    };
                }
            },
            Answer::RemoveAll(id) => {
                match id {
                    "site_data.keep_for_sites" => self.profile.lists.keep.clear(),
                    "blocking.off_for_sites" => self.profile.lists.off_sites.clear(),
                    EXCEPTED => self.profile.lists.excepted.clear(),
                    POPUPS => self.profile.lists.popups.clear(),
                    proxy::BYPASS => self.profile.lists.bypass.clear(),
                    _ => self.profile.lists.answers.clear(),
                }
                self.undo = None;
                self.revision += 1;
                self.inside = 0;
                if id == "blocking.off_for_sites" || id == EXCEPTED {
                    self.after_act.retain(|(other, _)| *other != id);
                    self.after_act.push((id, words::PAGES_LINE.to_owned()));
                }
            },
        }
        // Rule EO6: after "Put all back" has put something back, "Undo" is the next stop; the
        // keyboard is where the question was asked.
    }

    /// Rule ER4: asks what putting everything back would do, or says that there is nothing to
    /// put back (rule ER7).
    fn ask_to_put_all_back(&mut self) {
        let todo = plan(&self.context, &self.profile, false);
        if !todo.asks {
            let line = words::RESET_NOTHING.to_owned();
            self.said = vec![line.clone()];
            self.reset_line = Some(line);
            return;
        }
        let from = self.focus;
        let mut rows: Vec<(String, Option<String>)> = Vec::new();
        for row in &todo.rows {
            let under = todo
                .under
                .iter()
                .find(|(of, _)| of == row)
                .map(|(_, warning)| warning.clone());
            rows.push((row.clone(), under));
        }
        let heading_line = if todo.rows.is_empty() {
            words::RESET_Q_NONE
        } else {
            words::RESET_Q_CHANGES
        };
        self.question = Some(Question {
            heading: words::RESET_Q_HEADING.to_owned(),
            lines: vec![heading_line.to_owned()],
            rows,
            box_label: todo.box_shown.then_some(words::RESET_BOX),
            ticked: false,
            notes: todo.notes,
            yes: words::RESET_YES.to_owned(),
            from,
            from_on: None,
            what: Answer::Reset,
        });
        self.set_focus_keeping(Stop::Cancel);
    }

    // ---------- the lists ----------

    fn press_list_button(&mut self, id: &'static str, button: ListButton) {
        match button {
            ListButton::Remove(row) => {
                let rows = self.rows_of(id);
                let Some(text) = rows.get(row).cloned() else {
                    return;
                };
                self.remove_row(id, &text);
            },
            ListButton::Add => {
                self.adding = Some(AddField {
                    list: id,
                    ..AddField::default()
                });
            },
            ListButton::RemoveAll => {
                let n = self.rows_of(id).len().to_string();
                let (heading, body) = match id {
                    "site_data.keep_for_sites" => {
                        (words::Q_KEEP_ALL_HEADING, words::Q_KEEP_ALL_BODY)
                    },
                    "blocking.off_for_sites" => {
                        (words::Q_OFFSITES_ALL_HEADING, words::Q_OFFSITES_ALL_BODY)
                    },
                    proxy::BYPASS => (words::Q_BYPASS_ALL_HEADING, words::Q_BYPASS_ALL_BODY),
                    EXCEPTED => (words::Q_EXCEPTED_ALL_HEADING, words::Q_EXCEPTED_ALL_BODY),
                    POPUPS => (words::Q_POPUPS_ALL_HEADING, words::Q_POPUPS_ALL_BODY),
                    _ => (words::Q_ANSWERS_ALL_HEADING, words::Q_ANSWERS_ALL_BODY),
                };
                self.question = Some(Question {
                    heading: words::fill(heading, &[("n", &n)]),
                    lines: vec![body.to_owned()],
                    rows: Vec::new(),
                    box_label: None,
                    ticked: false,
                    notes: Vec::new(),
                    yes: words::REMOVE_ALL.to_owned(),
                    from: Stop::Thing(id),
                    from_on: None,
                    what: Answer::RemoveAll(id),
                });
                self.set_focus_keeping(Stop::Cancel);
            },
            ListButton::KeyChange(command, key) => {
                let name = self.keymap.commands[command].name.clone();
                let replacing = self.keymap.keys_of(&self.profile, &name).get(key).cloned();
                self.waiting = Some(Waiting {
                    command,
                    replacing,
                    line: Some(words::KEY_PRESS.to_owned()),
                    pending: None,
                });
            },
            ListButton::KeyAdd(command) => {
                self.waiting = Some(Waiting {
                    command,
                    replacing: None,
                    line: Some(words::KEY_PRESS.to_owned()),
                    pending: None,
                });
            },
            ListButton::KeyRemove(command, key) => {
                let name = self.keymap.commands[command].name.clone();
                let keys = self.keymap.keys_of(&self.profile, &name);
                if let Some(keys) = keys.get(key) {
                    let result = self.keymap.remove_key(&self.profile, &name, keys);
                    if result.ok {
                        self.set_profile(result.profile);
                    } else {
                        self.said = result.line.into_iter().collect();
                    }
                }
            },
            ListButton::KeyPutBack(command) => {
                let name = self.keymap.commands[command].name.clone();
                let mut next = self.profile.clone();
                next.keys.remove(&name);
                self.set_profile(next);
            },
            ListButton::KeyUse(command) => {
                if let Some(waiting) = self.waiting.take() &&
                    let Some(keys) = waiting.pending
                {
                    let name = self.keymap.commands[command].name.clone();
                    let result = self.keymap.give_key(&self.profile, &name, &keys, true);
                    if result.ok {
                        self.set_profile(result.profile);
                    }
                }
            },
            ListButton::KeyCancel(_) => {
                self.waiting = None;
            },
        }
        // The list may have changed under the keyboard.
        let count = self.buttons_of(id).len();
        if count > 0 && self.inside >= count {
            self.inside = count - 1;
        }
    }

    /// The window changed a list of the profile itself: the switch of the site button, or what
    /// sites may do. The page takes these lists from `from`, also into the profiles that "Undo"
    /// and an open question would put in place. Says whether what the page shows changed.
    pub fn take_window_lists(&mut self, from: &Lists) -> bool {
        let shown = &self.profile.lists;
        if shown.off_sites == from.off_sites &&
            shown.excepted == from.excepted &&
            shown.popups == from.popups &&
            shown.answers == from.answers &&
            shown.taken_back == from.taken_back
        {
            return false;
        }
        let asked = match &mut self.question {
            Some(Question {
                what: Answer::Apply(after, _),
                ..
            }) => Some(after.as_mut()),
            _ => None,
        };
        for profile in std::iter::once(&mut self.profile)
            .chain(self.undo.as_mut())
            .chain(asked)
        {
            profile.lists.off_sites.clone_from(&from.off_sites);
            profile.lists.excepted.clone_from(&from.excepted);
            profile.lists.popups.clone_from(&from.popups);
            profile.lists.answers.clone_from(&from.answers);
            profile.lists.taken_back.clone_from(&from.taken_back);
        }
        self.revision += 1;
        // A list may be shorter now than where the keyboard was in it.
        if let Stop::Thing(id) = self.focus {
            let count = self.buttons_of(id).len();
            if count > 0 && self.inside >= count {
                self.inside = count - 1;
            }
        }
        true
    }

    fn set_profile(&mut self, next: Profile) {
        if next != self.profile {
            self.undo = None;
            self.reset_line = None;
            self.revision += 1;
        }
        self.profile = next;
    }

    fn remove_row(&mut self, id: &'static str, row_text: &str) {
        let mut next = self.profile.clone();
        match id {
            "site_data.keep_for_sites" => {
                next.lists.keep.retain(|site| site != row_text);
                if self.value("site_data.clear_on_close") == "on" {
                    // Rule EP5: it does not ask, and says at once what will follow.
                    let line = words::fill(words::KEEP_REMOVED, &[("site", row_text)]);
                    self.said = vec![line.clone()];
                    self.after_act.retain(|(other, _)| *other != id);
                    self.after_act.push((id, line));
                }
            },
            proxy::BYPASS => next.lists.bypass.retain(|site| site != row_text),
            EXCEPTED => {
                next.lists.excepted.retain(|site| site != row_text);
                self.after_act.retain(|(other, _)| *other != id);
                self.after_act.push((id, words::PAGES_LINE.to_owned()));
            },
            POPUPS => next.lists.popups.retain(|site| site != row_text),
            "blocking.off_for_sites" => {
                next.lists.off_sites.retain(|site| site != row_text);
                self.after_act.retain(|(other, _)| *other != id);
                self.after_act.push((id, words::PAGES_LINE.to_owned()));
            },
            _ => {
                let mut taken = false;
                next.lists.answers.retain(|answer| {
                    let text = answer.row();
                    if !taken && text == row_text {
                        taken = true;
                        false
                    } else {
                        true
                    }
                });
            },
        }
        self.set_profile(next);
    }

    /// What the field of the place does when it is used (issues #373 and #374): the town that the
    /// arrow keys are on is picked; otherwise coordinates that can be read are kept as they are
    /// shown (rule LP2), and what cannot be read is refused whole with its line under the field,
    /// what was typed left in it. A name that was typed and not picked chooses nothing: with
    /// towns found, Enter puts the arrow keys on the first of them, and with none found the line
    /// says so.
    fn keep_place(&mut self) {
        let Some(field) = &mut self.placing else {
            return;
        };
        if let Some(at) = field.chosen {
            self.pick_town(at);
            return;
        }
        match place::read(&field.text) {
            Ok(kept) => {
                self.placing = None;
                let text = kept.text().to_owned();
                self.keep_place_as(&text);
            },
            Err(place::Refusal::NotCoordinates) if !field.matches.is_empty() => {
                field.chosen = Some(0);
            },
            Err(place::Refusal::NotCoordinates) if field.text.chars().any(char::is_alphabetic) => {
                field.bad = Some(crate::strings::location::PLACE_NONE_FOUND.to_owned());
            },
            Err(refusal) => field.bad = Some(refusal.line().to_owned()),
        }
    }

    /// The place is kept as `text`, which is a place that `place::is_kept` accepts, and what was
    /// kept is said without moving the keyboard.
    fn keep_place_as(&mut self, text: &str) {
        self.change_setting(place::ID, text, Stop::Thing(place::ID));
        if self.profile.in_force(&self.context, place::ID) == text {
            self.said = vec![words::fill(
                crate::strings::location::PLACE_NOW,
                &[("place", text)],
            )];
        }
    }

    /// A town of the list that the field found is picked, by Enter or by a click (rule LP2): it
    /// is kept under the name that the list shows it under.
    fn pick_town(&mut self, at: usize) {
        let Some(shown) = self
            .placing
            .as_ref()
            .and_then(|field| field.matches.get(at))
            .cloned()
        else {
            return;
        };
        self.placing = None;
        self.keep_place_as(&shown);
    }

    /// A click on a town that the field of the place found.
    pub fn click_town(&mut self, at: usize) {
        if self.question.is_some() || self.placing.is_none() {
            return;
        }
        self.said.clear();
        self.set_focus(Stop::Thing(place::ID));
        self.pick_town(at);
    }

    /// What the field of "Add a site" does when Enter is pressed in it (rule EP5): a site name or
    /// an address is read as the name of its site.
    pub fn add_site(&mut self) {
        let Some(field) = &mut self.adding else {
            return;
        };
        if field.list == proxy::BYPASS {
            match proxy::exception(&field.text) {
                Some(entry) => {
                    self.adding = None;
                    if !self.profile.lists.bypass.contains(&entry) {
                        let mut next = self.profile.clone();
                        next.lists.bypass.push(entry);
                        self.set_profile(next);
                    }
                },
                None => {
                    field.bad = Some(words::fill(words::ADD_BAD, &[("text", field.text.trim())]));
                },
            }
            return;
        }
        match site_name(&field.text) {
            Some(site) => {
                self.adding = None;
                if !self.profile.lists.keep.contains(&site) {
                    let mut next = self.profile.clone();
                    next.lists.keep.push(site);
                    self.set_profile(next);
                }
            },
            None => {
                field.bad = Some(words::fill(words::ADD_BAD, &[("text", field.text.trim())]));
            },
        }
    }

    /// Keys that were pressed while a row waits for them (rule EK2). `keys` is written as the
    /// commands table writes it: `Ctrl+L`.
    pub fn capture_keys(&mut self, keys: &str) {
        let Some(waiting) = self.waiting.clone() else {
            return;
        };
        let name = self.keymap.commands[waiting.command].name.clone();
        let mut base = self.profile.clone();
        if let Some(old) = &waiting.replacing {
            let result = self.keymap.remove_key(&base, &name, old);
            if result.ok {
                base = result.profile;
            }
        }
        let result = self.keymap.give_key(&base, &name, keys, false);
        if result.ok {
            self.waiting = None;
            self.set_profile(result.profile);
        } else if result.asks {
            if let Some(waiting) = &mut self.waiting {
                waiting.line = result.line;
                waiting.pending = Some(keys.to_owned());
            }
        } else if let Some(waiting) = &mut self.waiting {
            waiting.line = result.line;
            waiting.pending = None;
        }
    }

    // ---------- pointer ----------

    /// A click on a stop: the keyboard goes there, and a button is pressed (rule EO8).
    pub fn click(&mut self, stop: Stop) {
        if !self.stops().contains(&stop) {
            return;
        }
        self.said.clear();
        if self.focus != stop {
            self.set_focus(stop);
        }
        match stop {
            Stop::Search | Stop::Categories => {},
            _ => self.activate(),
        }
    }

    /// The keyboard is put on a stop from outside, as an assistive tool does: nothing is pressed.
    pub fn focus_stop(&mut self, stop: Stop) {
        if self.stops().contains(&stop) && self.focus != stop {
            self.said.clear();
            self.set_focus(stop);
        }
    }

    /// The list that is open is closed and nothing in it is chosen, as an assistive tool's
    /// Collapse does: the keyboard stays, and is on the value in force again.
    pub fn close_list(&mut self) {
        if self.open &&
            let Stop::Thing(id) = self.focus
        {
            self.open = false;
            self.on = Some(self.value(id));
        }
    }

    /// A click on a category.
    pub fn show_category(&mut self, cat: Cat) {
        if self.question.is_some() {
            return;
        }
        self.cat = cat;
        self.leaves = false;
        self.text.clear();
        self.set_focus(Stop::Categories);
    }

    /// A click on a value in a list that opens, or on one of the two modes.
    pub fn choose(&mut self, id: &'static str, value: &str) {
        if self.question.is_some() {
            return;
        }
        self.said.clear();
        self.set_focus(Stop::Thing(id));
        if !self.is_greyed(id) {
            self.change_setting(id, value, Stop::Thing(id));
        }
    }

    /// A click on a button inside a list.
    pub fn click_list_button(&mut self, id: &'static str, button: ListButton) {
        if self.question.is_some() {
            return;
        }
        self.said.clear();
        let buttons = self.buttons_of(id);
        self.set_focus(Stop::Thing(id));
        if let Some(at) = buttons.iter().position(|candidate| *candidate == button) {
            self.inside = at;
            self.press_list_button(id, button);
        }
    }

    /// What the window has to do for the buttons that were pressed, which it takes.
    pub fn take_pressed(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.pressed)
    }

    /// Whether `Mode` settings are on the page: a test of the build (rule FP4 of the first-run
    /// screen).
    pub fn shows_mode_settings(&self) -> bool {
        MODE_SETTINGS
            .iter()
            .any(|id| self.profile.shown(&self.context, thing(id)))
    }

    /// The name of the mode that is on.
    pub fn mode(&self) -> Mode {
        self.profile.mode
    }

    /// The things of the profile that ask to be put back by themselves.
    pub fn puts_back_by_itself(&self, thing: &Thing) -> bool {
        thing.back != Back::Nothing && self.is_changed(thing)
    }

    /// The mode that a change of mode would give, for a drawing of the question.
    pub fn mode_change_preview(&self, to: Mode) -> super::profile::ModeChange {
        choose_mode(&self.profile, to)
    }

    /// The text of the version line (rule EB1).
    pub fn version_line(&self) -> String {
        words::fill(words::ABOUT_VERSION, &[("version", &self.facts.version)])
    }

    /// How the switch for updates stands, for About.
    pub fn updates_stand(&self) -> Updates {
        self.checks().updates
    }
}

/// Reads a site name or an address as the name of its site (rule EP5): `example.org`, or an
/// address that starts with a scheme and has a path after the name, gives `example.org`.
pub fn site_name(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return None;
    }
    let address = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}/")
    };
    let site = crate::site::site_key(&address)?;
    site.contains('.').then_some(site)
}
