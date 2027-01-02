// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A profile as the settings page sees it: the mode, the values that differ from the usual ones,
//! the three lists, the keys that were changed, what the file beside the program fixes, and what
//! the profile remembers of how it was made (`docs/design/ux/settings.md`, sections 4, 5, 7 to 9
//! and 11). Nothing here knows of Iced, of the engine or of a file system.

use std::collections::BTreeMap;

use super::tree::{Back, Build, Control, MODE_SETTINGS, Mode, Thing, Usual, thing};
use super::{place, proxy};
use crate::strings::settings as words;

/// A search engine of the list of engines (section 5.3 of the address field's specification).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Engine {
    /// What is stored.
    pub id: String,
    /// What the page says.
    pub name: String,
}

/// What a copy of the browser is and can do, beside what a profile holds: the things it shows
/// (rule EE10), the list of search engines, and the default of the two checks.
#[derive(Clone, Debug)]
pub struct Context {
    pub build: Build,
    /// The list of engines. Today the browser has none: the choice of the default is the owner's.
    pub engines: Vec<Engine>,
    /// The engine that a profile starts with. `None` until the owner decides.
    pub default_engine: Option<String>,
    /// The defaults of the two checks in the release that is running, as `(updates, lists)`:
    /// whether each is on by default (rule UO2 of own requests). Off for both until a qualified
    /// lawyer's written answer exists.
    pub release_checks: (bool, bool),
    /// What the system says of a proxy, in this run.
    pub system: proxy::Environment,
}

impl Context {
    /// The context of the tables of the specification: Brave Search is the one engine and the default,
    /// and everything that some build shows is shown.
    pub fn model() -> Context {
        Context {
            build: Build::everything(),
            engines: vec![Engine {
                id: "brave".to_owned(),
                name: "Brave Search".to_owned(),
            }],
            default_engine: Some("brave".to_owned()),
            release_checks: (false, false),
            system: proxy::Environment::default(),
        }
    }

    /// The name of the engine in force, for the places where a sentence names it.
    pub fn engine_name(&self, profile: &Profile) -> String {
        let id = profile.in_force(self, "search.engine");
        self.engines
            .iter()
            .find(|engine| engine.id == id)
            .map_or(id, |engine| engine.name.clone())
    }

    /// The values a thing can have, with the words for each. The engines are the list of engines.
    pub fn values_of(&self, thing: &Thing) -> Vec<(String, String)> {
        if thing.id == "search.engine" {
            return self
                .engines
                .iter()
                .map(|engine| (engine.id.clone(), engine.name.clone()))
                .collect();
        }
        thing
            .values
            .iter()
            // Rule EG6 and section 5: on Windows "the system's" needs a variable until Windows'
            // own settings are read.
            .filter(|(stored, _)| {
                !(thing.id == proxy::CHOICE &&
                    *stored == proxy::SYSTEM &&
                    self.system.windows &&
                    self.system.named.is_none())
            })
            .map(|(stored, words)| ((*stored).to_owned(), (*words).to_owned()))
            .collect()
    }

    /// The words for a value of a thing. No place has the words of the state, which stand where
    /// the place's name would.
    pub fn words_of(&self, thing: &Thing, value: &str) -> String {
        if thing.id == place::ID && value.is_empty() {
            return crate::strings::location::NO_PLACE_LABEL.to_owned();
        }
        // A choice keeps its words also where it is no longer offered.
        if thing.id == proxy::CHOICE {
            return thing.words_of(value).to_owned();
        }
        self.values_of(thing)
            .into_iter()
            .find(|(stored, _)| stored == value)
            .map_or_else(|| value.to_owned(), |(_, words)| words)
    }
}

/// An answer that a site was given a lasting answer for (permission prompts, rule PA8).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Answer {
    pub host: String,
    pub what: String,
    /// `always allowed` or `blocked`.
    pub state: String,
    /// The day of last use of an "Always allow", as `2026-12-10` (rule PU5). Kept with the answer,
    /// and gone with it. Nothing for "Block", which is never taken back.
    pub last_use: Option<String>,
    /// For the location only, and only for an "Always allow": `system` when it was given while
    /// the position came from the system's location service, and nothing when it was given for
    /// a place (rule LO5 of `docs/design/location.md`). A lasting allowance is carried out only
    /// while the setting is what it was when it was given, and "Block" holds under both, so it
    /// has none.
    pub source: Option<String>,
}

impl Answer {
    /// The value of `source` of an allowance that was given while the position came from the
    /// system's location service (rule LO5 of `docs/design/location.md`).
    pub const SYSTEM: &'static str = "system";

    /// The row that the list of answers shows, and that removing it is found by: the host, what
    /// it is about and the state, with the source that a lasting allowance for the location was
    /// given under, when that was not the usual one.
    pub fn row(&self) -> String {
        let mut row = format!("{}   {}   {}", self.host, self.what, self.state);
        if self.source.as_deref() == Some(Answer::SYSTEM) {
            row.push(' ');
            row.push_str(crate::strings::location::ANSWER_UNDER_SYSTEM);
        }
        row
    }
}

/// A note that an allowance was taken back, with the day it was (permission prompts, rule PU6):
/// kept so that the panel and the next question can say so. It goes when the person answers or
/// removes the row, and the settings page does not show it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TakenBackNote {
    pub host: String,
    pub what: String,
    pub day: String,
}

/// The three lists that a person can shorten (rule EP5).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Lists {
    pub keep: Vec<String>,
    pub off_sites: Vec<String>,
    /// The sites in the address field whose embedded sites keep their cookies
    /// (`cookies.third_party_sites`): site names, as the engine compares them.
    pub excepted: Vec<String>,
    /// The sites that may open tabs without a click (`docs/design/ux/new-tabs.md`, NT7).
    pub popups: Vec<String>,
    pub answers: Vec<Answer>,
    /// What was taken back and not answered since (rule PU6).
    pub taken_back: Vec<TakenBackNote>,
    /// The sites that do not use the proxy (`network.proxy_bypass`).
    pub bypass: Vec<String>,
}

/// What a profile remembers of how it was made (rule EN4).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Made {
    /// The default of the two checks in the release that made the profile, when it was made:
    /// `(updates, lists)`, true for on.
    pub checks: (bool, bool),
    /// The profile was made by a version without the two checks (rule EU1).
    pub older: bool,
    /// The person has been asked about the two checks, in the view of section 9 (rule EU5).
    pub asked: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    pub mode: Mode,
    /// What the person set, by name. Only values that differ from the usual one are kept (rule
    /// EN2).
    pub own: BTreeMap<String, String>,
    pub lists: Lists,
    /// The commands whose keys were changed, with their keys now (rule EK7).
    pub keys: BTreeMap<String, Vec<String>>,
    /// What the file beside the program fixes, and that is in force here (rules EA3, EA9).
    pub fixed: BTreeMap<String, String>,
    pub made: Made,
}

impl Profile {
    /// A new profile of a release whose defaults are `context.release_checks`.
    pub fn new(context: &Context) -> Profile {
        Profile {
            mode: Mode::UserFriendly,
            own: BTreeMap::new(),
            lists: Lists::default(),
            keys: BTreeMap::new(),
            fixed: BTreeMap::new(),
            made: Made {
                checks: context.release_checks,
                older: false,
                asked: false,
            },
        }
    }

    /// The same, in a mode.
    pub fn in_mode(mut self, mode: Mode) -> Profile {
        self.mode = mode;
        self
    }

    /// The same, with values set by the person.
    pub fn with_own(mut self, values: &[(&str, &str)]) -> Profile {
        for (name, value) in values {
            self.own.insert((*name).to_owned(), (*value).to_owned());
        }
        self
    }

    /// The same, made by a version without the two checks (rule EU1).
    pub fn older(mut self) -> Profile {
        self.made = Made {
            checks: (false, false),
            older: true,
            asked: false,
        };
        self
    }

    /// The default of a check in the release that made the profile (rule UO2 of own requests).
    pub fn made_with(&self, id: &str) -> &'static str {
        let on = match id {
            "updates.automatic" => self.made.checks.0,
            "blocking.update_lists" => self.made.checks.1,
            _ => false,
        };
        if on && !self.made.older { "on" } else { "off" }
    }

    /// Whether the file's value for a check is in force here (rule EA9): its "off" always, its
    /// "on" only for a check that is on by default in this profile.
    pub fn file_in_force(&self, id: &str, value: &str) -> bool {
        value == "off" || self.made_with(id) == "on"
    }

    /// The usual value of a setting in this profile (rules EE4, EU2): the default of the release
    /// that made it for a check, the engine of the context for the engine, otherwise that of the
    /// mode. `None` for what has no usual value.
    pub fn usual(&self, context: &Context, thing: &Thing) -> Option<String> {
        if thing.back == Back::Checks {
            return Some(self.made_with(thing.id).to_owned());
        }
        if thing.id == "search.engine" {
            return context.default_engine.clone();
        }
        thing.usual_in(self.mode).map(str::to_owned)
    }

    /// The value in force (rule EA3): the file's, then the person's own, then the usual one.
    /// A thing without a value gives an empty text.
    pub fn in_force(&self, context: &Context, id: &str) -> String {
        if let Some(fixed) = self.fixed.get(id) {
            return fixed.clone();
        }
        if id == "protection.mode" {
            return self.mode.id().to_owned();
        }
        // The one thing made of fields has one value in a list: the kind of the server.
        if id == proxy::SERVER {
            return proxy::Server::of(self).kind.id().to_owned();
        }
        if let Some(own) = self.own.get(id) {
            return own.clone();
        }
        // A profile that holds no choice keeps using the proxy that the environment names
        // (`docs/design/proxy.md`, section 5).
        if id == proxy::CHOICE && context.system.named.is_some() {
            return proxy::SYSTEM.to_owned();
        }
        self.usual(context, thing(id)).unwrap_or_default()
    }

    /// The settings that carry the mark "Changed by you" (rule EE9), in the order of the page.
    pub fn changed_by_you(&self, context: &Context) -> Vec<&'static Thing> {
        super::tree::shown_things()
            .filter(|thing| thing.is_setting() && !thing.no_usual)
            .filter(|thing| context.build.carries(thing) && self.shown(context, thing))
            .filter(|thing| !self.fixed.contains_key(thing.id))
            .filter(|thing| match self.own.get(thing.id) {
                // Where no value is chosen, nothing was changed.
                Some(own) if thing.id == proxy::CHOICE && own == proxy::UNCHOSEN => false,
                Some(own) => Some(own.clone()) != self.usual(context, thing),
                None => false,
            })
            .collect()
    }

    /// Whether this copy shows the thing (rules EE10, EF10): what its build carries, except
    /// "Check now" where someone else updates the copy or the file fixes updates to off (rule
    /// EA5), and the switch for updates where someone else updates the copy.
    pub fn shown(&self, context: &Context, thing: &Thing) -> bool {
        if !context.build.carries(thing) {
            return false;
        }
        let managed = self.fixed.get("updates.automatic").map(String::as_str) == Some("off");
        match thing.id {
            "check now" => !(context.build.packaged || managed),
            "updates.automatic" => !context.build.packaged,
            proxy::SERVER | proxy::BYPASS => self.in_force(context, proxy::CHOICE) == proxy::MANUAL,
            _ => true,
        }
    }

    /// The mode's settings whose value the person changed by hand (rule EP2): a value set
    /// by hand is always the value of the other mode.
    pub fn changed_in_mode(&self) -> Vec<&'static Thing> {
        MODE_SETTINGS
            .into_iter()
            .map(thing)
            .filter(|thing| self.own.contains_key(thing.id))
            .collect()
    }
}

/// What a switch of the mode asks, and does (rules EP2, EP3).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModeChange {
    pub asks: bool,
    pub heading: Option<&'static str>,
    pub yes: &'static str,
    /// The lines of the question.
    pub lines: Vec<String>,
    /// What is said afterwards, without moving the keyboard.
    pub said: Vec<String>,
    pub after: Profile,
}

/// Rule EP2: switching the mode in Settings.
pub fn choose_mode(profile: &Profile, to: Mode) -> ModeChange {
    let privacy_first = to == Mode::PrivacyFirst;
    let yes = if privacy_first {
        words::Q_PF_YES
    } else {
        words::Q_UF_YES
    };
    if to == profile.mode {
        return ModeChange {
            asks: false,
            heading: None,
            yes,
            lines: Vec::new(),
            said: Vec::new(),
            after: profile.clone(),
        };
    }
    let lost = profile.changed_in_mode();
    // Rules FC4 and FC6 of the first-run screen.
    let asks = privacy_first || !lost.is_empty();
    let mut lines = Vec::new();
    if privacy_first {
        lines.push(words::Q_CLOSE_BODY.to_owned());
    }
    if !lost.is_empty() {
        let names: Vec<&str> = lost.iter().map(|thing| thing.name).collect();
        lines.push(words::fill(
            words::Q_PUT_BACK,
            &[("settings", &names.join("; "))],
        ));
    }
    let mut after = profile.clone();
    after.mode = to;
    for id in MODE_SETTINGS {
        after.own.remove(id);
    }
    ModeChange {
        asks,
        heading: asks.then_some(if privacy_first {
            words::Q_PF_HEADING
        } else {
            words::Q_UF_HEADING
        }),
        yes,
        lines,
        said: vec![
            (if privacy_first {
                words::MODE_PF_ON
            } else {
                words::MODE_UF_ON
            })
            .to_owned(),
            words::MODE_PAGES.to_owned(),
        ],
        after,
    }
}

/// What changing one setting asks, and does (rules EE5, EP4).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    /// False when nothing was changed: the setting is fixed.
    pub ok: bool,
    pub asks: bool,
    pub heading: Option<&'static str>,
    pub yes: &'static str,
    pub lines: Vec<String>,
    pub said: Vec<String>,
    pub after: Profile,
}

/// Rule EE5: changing one setting. A change that leads to deleting asks first (rule EP4).
pub fn change(context: &Context, profile: &Profile, id: &str, value: &str) -> Change {
    let target = thing(id);
    let nothing = |ok: bool, said: Vec<String>| Change {
        ok,
        asks: false,
        heading: None,
        yes: words::Q_CLOSE_YES,
        lines: Vec::new(),
        said,
        after: profile.clone(),
    };
    if profile.fixed.contains_key(id) {
        return nothing(false, vec![words::FIXED_LINE.to_owned()]);
    }
    if id == "protection.mode" {
        let to = Mode::from_id(value).unwrap_or(profile.mode);
        let result = choose_mode(profile, to);
        return Change {
            ok: true,
            asks: result.asks,
            heading: result.heading,
            yes: result.yes,
            lines: result.lines,
            said: result.said,
            after: result.after,
        };
    }
    let known = context.values_of(target);
    if !target.free && !known.iter().any(|(stored, _)| stored == value) {
        panic!("{id} has no value {value}");
    }
    // The place is the one setting that is typed: only coordinates that can be read are kept,
    // as they are shown, or the name of a town of the list as the list shows it (`place.rs`), and
    // none is the usual value, which is not kept (rule EN2).
    if id == place::ID && !value.is_empty() && !place::is_kept(value) {
        return nothing(false, vec![crate::strings::location::PLACE_BAD.to_owned()]);
    }
    let mut after = profile.clone();
    if id == proxy::SERVER {
        let mut server = proxy::Server::of(profile);
        server.kind = proxy::Kind::from_id(value).unwrap_or(server.kind);
        after.own.insert(id.to_owned(), server.stored());
    } else {
        after.own.insert(id.to_owned(), value.to_owned());
    }
    // Rule EN2 keeps only what differs from the usual value. A choice of the proxy is kept
    // whatever it is, "No proxy" too: otherwise the environment would win over it at the next
    // start (`docs/design/proxy.md`, section 5). A choice of the search engine is kept too:
    // who chose the default one keeps it when another becomes the default.
    if id != proxy::CHOICE &&
        id != "search.engine" &&
        (profile.usual(context, target).as_deref() == Some(value) ||
            (id == place::ID && value.is_empty()))
    {
        after.own.remove(id);
    }
    let mut said = Vec::new();
    if id == "search.engine" && value != profile.in_force(context, id) {
        if profile.in_force(context, "search.suggestions") == "on" {
            said.push(words::SUGG_CHANGED.to_owned());
        }
        after.own.remove("search.suggestions");
    }
    // Rule EP4 for deleting at close; rule EG6 for going back to "No proxy", after which sites
    // see the internet address.
    let question = if id == "site_data.clear_on_close" &&
        value == "on" &&
        profile.in_force(context, id) != "on"
    {
        Some((
            words::Q_CLOSE_HEADING,
            words::Q_CLOSE_YES,
            words::Q_CLOSE_BODY,
        ))
    } else if id == proxy::CHOICE &&
        value == proxy::NONE &&
        profile.in_force(context, id) != proxy::NONE
    {
        Some((
            words::PROXY_OFF_QUESTION,
            words::PROXY_OFF_YES,
            words::PROXY_OFF_SAYS,
        ))
    } else {
        None
    };
    Change {
        ok: true,
        asks: question.is_some(),
        heading: question.map(|(heading, _, _)| heading),
        yes: question.map_or(words::Q_CLOSE_YES, |(_, yes, _)| yes),
        lines: question
            .map(|(_, _, body)| vec![body.to_owned()])
            .unwrap_or_default(),
        said,
        after,
    }
}

/// Whether a thing's control turns between two values.
pub fn other_value(context: &Context, thing: &Thing, now: &str) -> Option<String> {
    if thing.control != Control::Switch {
        return None;
    }
    context
        .values_of(thing)
        .into_iter()
        .map(|(stored, _)| stored)
        .find(|stored| stored != now)
}

/// The usual value of a mode-set thing that is the other mode's (for tests and the page).
pub fn is_mode_setting(id: &str) -> bool {
    MODE_SETTINGS.contains(&id)
}

#[allow(dead_code)]
fn _usual_is_used(_: Usual) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn uf() -> (Context, Profile) {
        let context = Context::model();
        let profile = Profile::new(&context);
        (context, profile)
    }

    #[test]
    fn a_new_profile_has_the_usual_value_of_everything_and_no_mark() {
        let (context, profile) = uf();
        assert!(profile.changed_by_you(&context).is_empty());
        assert_eq!(profile.in_force(&context, "startup.open"), "new_tab");
        assert_eq!(profile.in_force(&context, "accessibility.zoom"), "100");
        assert_eq!(profile.in_force(&context, "search.engine"), "brave");
        assert_eq!(profile.in_force(&context, "updates.automatic"), "off");
        assert_eq!(profile.in_force(&context, "blocking.update_lists"), "off");
    }

    #[test]
    fn the_mode_gives_its_settings_their_values() {
        let (context, profile) = uf();
        let privacy = profile.clone().in_mode(Mode::PrivacyFirst);
        assert_eq!(
            profile.in_force(&context, "site_data.clear_on_close"),
            "off"
        );
        assert_eq!(privacy.in_force(&context, "site_data.clear_on_close"), "on");
        // Refused in both modes (issue #2390).
        assert_eq!(profile.in_force(&context, "cookies.third_party"), "blocked");
        assert_eq!(privacy.in_force(&context, "cookies.third_party"), "blocked");
        assert_eq!(privacy.in_force(&context, "connections.https_only"), "on");
    }

    #[test]
    fn a_value_set_to_the_usual_one_is_not_kept() {
        let (context, profile) = uf();
        let dark = change(&context, &profile, "appearance.theme", "dark").after;
        assert_eq!(dark.in_force(&context, "appearance.theme"), "dark");
        assert_eq!(dark.changed_by_you(&context).len(), 1);
        let back = change(&context, &dark, "appearance.theme", "system").after;
        assert!(back.own.is_empty());
        assert!(back.changed_by_you(&context).is_empty());
    }

    #[test]
    fn a_chosen_engine_is_kept_also_when_it_is_the_default() {
        let (context, profile) = uf();
        let chosen = change(&context, &profile, "search.engine", "brave").after;
        assert_eq!(
            chosen.own.get("search.engine").map(String::as_str),
            Some("brave")
        );
        assert!(chosen.changed_by_you(&context).is_empty());
    }

    #[test]
    fn a_fixed_setting_cannot_be_changed_and_says_why() {
        let (context, mut profile) = uf();
        profile
            .fixed
            .insert("blocking.update_lists".to_owned(), "off".to_owned());
        let result = change(&context, &profile, "blocking.update_lists", "on");
        assert!(!result.ok);
        assert_eq!(result.said, [words::FIXED_LINE]);
        assert_eq!(result.after, profile);
        assert_eq!(profile.in_force(&context, "blocking.update_lists"), "off");
    }

    #[test]
    fn deleting_at_close_turned_on_by_hand_asks_first() {
        let (context, profile) = uf();
        let result = change(&context, &profile, "site_data.clear_on_close", "on");
        assert!(result.asks);
        assert_eq!(result.heading, Some(words::Q_CLOSE_HEADING));
        assert_eq!(result.lines, [words::Q_CLOSE_BODY]);
        // Turning it off asks nothing.
        let privacy = profile.in_mode(Mode::PrivacyFirst);
        assert!(!change(&context, &privacy, "site_data.clear_on_close", "off").asks);
    }

    #[test]
    fn switching_to_privacy_first_asks_and_to_user_friendly_asks_only_for_a_mark() {
        let (_, profile) = uf();
        let to_privacy = choose_mode(&profile, Mode::PrivacyFirst);
        assert!(to_privacy.asks);
        assert_eq!(to_privacy.heading, Some(words::Q_PF_HEADING));
        assert_eq!(to_privacy.lines, [words::Q_CLOSE_BODY]);
        let back = choose_mode(&to_privacy.after, Mode::UserFriendly);
        assert!(!back.asks);
        // Rule EP2: a setting of the mode that was changed by hand is named.
        let by_hand = profile.with_own(&[("connections.https_only", "on")]);
        let to_privacy = choose_mode(&by_hand, Mode::PrivacyFirst);
        assert_eq!(
            to_privacy.lines[1],
            "These settings, which you changed by hand, will follow the mode again: Pages without encryption."
        );
        assert!(to_privacy.after.own.is_empty());
        // A switch to the mode that is on changes nothing.
        assert!(!choose_mode(&by_hand, Mode::UserFriendly).asks);
    }

    #[test]
    fn changing_the_engine_turns_suggestions_off_and_says_so() {
        let mut context = Context::model();
        context.engines.push(Engine {
            id: "example".to_owned(),
            name: "Example Search".to_owned(),
        });
        let profile = Profile::new(&context).with_own(&[("search.suggestions", "on")]);
        let result = change(&context, &profile, "search.engine", "example");
        assert_eq!(result.said, [words::SUGG_CHANGED]);
        assert!(!result.after.own.contains_key("search.suggestions"));
    }

    #[test]
    fn the_file_turns_a_check_off_anywhere_and_on_only_where_it_is_on_by_default() {
        let (context, profile) = uf();
        assert!(profile.file_in_force("updates.automatic", "off"));
        assert!(!profile.file_in_force("updates.automatic", "on"));
        let mut release = context;
        release.release_checks = (true, true);
        let on_by_default = Profile::new(&release);
        assert!(on_by_default.file_in_force("updates.automatic", "on"));
        // A profile that is older than the checks never has one on by default.
        assert!(
            !on_by_default
                .older()
                .file_in_force("updates.automatic", "on")
        );
    }

    #[test]
    fn a_check_that_is_on_by_default_is_on_until_its_person_turns_it_off() {
        let mut release = Context::model();
        release.release_checks = (true, true);
        let profile = Profile::new(&release);
        assert_eq!(profile.in_force(&release, "updates.automatic"), "on");
        let off = change(&release, &profile, "updates.automatic", "off").after;
        assert_eq!(off.in_force(&release, "updates.automatic"), "off");
        assert_eq!(off.changed_by_you(&release).len(), 1);
    }
}
