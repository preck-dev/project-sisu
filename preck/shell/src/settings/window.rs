// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window needs to open the settings page: which of the specification's things this
//! browser carries out today (rule EE10), the commands of the window as the Keyboard category
//! lists them, the profile and the file beside the program, and what the window has to do when a
//! setting changes. Nothing here knows of Iced or of the engine.
//!
//! **Left out, because the browser does not do what they say yet** (section 5.8 of the
//! specification and rule EE10): the folder for downloads (nothing is downloaded yet, so a folder
//! would be a sentence about nothing), the two settings of the protection modes
//! (`site_data.clear_on_close`, `connections.https_only`; of these, deleting on close is carried out
//! when "Privacy first" turns it on, only its own row is not shown), `fingerprinting.protection`, the list of
//! sites to keep, "Clear browsing data", every permission and the list of answers, the suggestions of the
//! search engine, the bookmarks bar, motion in the browser's own windows, the stronger focus outline, contrast,
//! "Check now", the default browser, "What is new", the two legal texts, and "Report a
//! problem". Each is a line of the follow-ups of the pull request. "Licences and notices" is
//! shown: it opens the page that `--licences` opens, in the window (issue #179).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::fixed::{self, Read};
use super::keys::{CommandKeys, Keymap, SYSTEM_KEYS};
use super::page::Facts;
use super::profile::{Context, Engine, Profile};
use super::proxy;
use super::store::Store;
use super::tree::Build;
use crate::address::parse_address;
use crate::backdrop::Backdrop;
use crate::commands::Command;
use crate::look::Scheme;
use crate::search_engines;
use crate::start_page::Shows;
use crate::strings::settings as words;
use crate::tab::saved::SavedTabs;
use crate::window_kind::WindowKind;

/// The things of the page that this browser carries out today.
pub const SHOWN: &[&str] = &[
    "startup.open",
    "new_tab.sites",
    "new_tab.sites_often",
    "new_tab.search",
    "new_tab.cards",
    "new_tab.background",
    "network.proxy",
    "network.proxy_server",
    "network.proxy_bypass",
    "protection.mode",
    "cookies.third_party",
    "cookies.third_party_sites",
    "windows.popup_sites",
    "blocking.enabled",
    "blocking.off_for_sites",
    "blocking.update_lists",
    "history.keep",
    "clear data",
    "data.folder",
    "search.engine",
    "appearance.palette",
    "appearance.theme",
    "appearance.text_size",
    // There is a list of drivers for these two systems (`card_list.rs`).
    #[cfg(any(windows, target_os = "linux"))]
    "appearance.graphics_card",
    "keys.changed",
    // Elsewhere content processes are not the default (issue #2584).
    #[cfg(windows)]
    "pages.separate_processes",
    "accessibility.motion",
    "accessibility.motion_pages",
    "accessibility.zoom",
    "location.place",
    // The system's location service is a choice only where this browser has one to ask (rules LS1
    // and LS3 of `docs/design/location.md`): on Windows and on Linux.
    #[cfg(any(windows, target_os = "linux"))]
    "location.source",
    "the version",
    "updates.automatic",
    "licences",
];

/// The list of the sites whose embedded sites keep their cookies (issue #2390).
pub const EXCEPTED: &str = "cookies.third_party_sites";

/// The list of the sites that may open tabs without a click (issue #2511).
pub const POPUPS: &str = "windows.popup_sites";

/// What the engine is told of cookies of embedded sites (`docs/design/third-party.md`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Embedded {
    pub refused: bool,
    /// The excepted sites.
    pub allowed_sites: Vec<String>,
}

/// Only the value "allowed" allows: anything else refuses.
pub fn embedded(profile: &Profile, context: &Context) -> Embedded {
    Embedded {
        refused: profile.in_force(context, "cookies.third_party") != "allowed",
        allowed_sites: profile.lists.excepted.clone(),
    }
}

/// The button of About that opens the page of licences and notices.
pub const LICENCES: &str = "licences";

/// The button of Privacy and protection that clears what has been stored: it opens the history
/// page with the form that clears browsing data (rule CL1 of `docs/design/ux/history.md`).
pub const CLEAR_DATA: &str = "clear data";

/// The button beside the folder where what the person does is kept, which opens it.
pub const DATA_FOLDER: &str = "data.folder";

/// The commands whose keys cannot be changed (rule EK6).
const FIXED_COMMANDS: [Command; 4] = [
    Command::NextControl,
    Command::PreviousControl,
    Command::PressFocused,
    Command::Cancel,
];

/// What this copy of the browser is (rule EE10). The search engines are those of
/// [`search_engines::ENGINES`], and Brave Search is the default (decision 2 of the UX direction).
pub fn context() -> Context {
    Context {
        build: Build::only(SHOWN),
        engines: search_engines::ENGINES
            .iter()
            .map(|engine| Engine {
                id: engine.id.to_owned(),
                name: engine.name.to_owned(),
            })
            .collect(),
        default_engine: Some(search_engines::DEFAULT.to_owned()),
        // The two checks are off until a qualified lawyer has answered (own requests, #233).
        release_checks: (false, false),
        // The window reads the environment, with the engine's own reader (`app/startup.rs`).
        system: proxy::Environment {
            named: None,
            windows: cfg!(windows),
            linux: cfg!(target_os = "linux"),
        },
    }
}

/// The commands of the window, with their own keys, as the Keyboard category lists them.
pub fn keymap() -> Keymap {
    Keymap {
        commands: Command::ALL
            .into_iter()
            .map(|command| CommandKeys {
                name: command.name().to_owned(),
                label: command.label().to_owned(),
                keys: command
                    .shortcuts()
                    .iter()
                    .map(|shortcut| shortcut.describe())
                    .collect(),
                fixed: FIXED_COMMANDS.contains(&command),
            })
            .collect(),
        system: SYSTEM_KEYS.iter().map(|key| (*key).to_owned()).collect(),
    }
}

/// The command that these keys send, if the person gave them to one (rule EK2). A command whose
/// keys were changed answers to those and not to its own.
pub fn command_for_keys(profile: &Profile, keys: &str) -> Option<Command> {
    Command::ALL.into_iter().find(|command| {
        profile
            .keys
            .get(command.name())
            .is_some_and(|own| own.iter().any(|key| key == keys))
    })
}

/// Whether the person took these keys away from the command, or gave it others, so that they do
/// not send it any more.
pub fn keys_left(profile: &Profile, command: Command, keys: &str) -> bool {
    profile
        .keys
        .get(command.name())
        .is_some_and(|own| !own.iter().any(|key| key == keys))
}

/// A profile as the window found it.
#[derive(Debug)]
pub struct Loaded {
    pub store: Option<Store>,
    pub profile: Profile,
    /// Why the file of the settings could not be read, if it could not. Nothing is written to it
    /// in this run (follow-up 18 of the specification).
    pub unreadable: Option<String>,
    /// What the file beside the program says.
    pub fixed: Read,
    /// A write failed, or there is no folder to write to.
    pub not_kept: bool,
    /// How many times [`Loaded::keep`] has changed the profile, so that a page of settings knows
    /// when what it holds is old.
    pub changes: u64,
}

/// Opens the profile in `directory` (the folder of `--profile`), and reads the file beside the
/// program at `fixed_file`. `off_sites` is the list that the site button keeps (`switch.rs`).
pub fn load(
    directory: Option<&Path>,
    fixed_file: Option<&Path>,
    off_sites: &BTreeSet<String>,
) -> Loaded {
    let context = context();
    let store = directory.map(Store::new);
    let (mut profile, unreadable) = match &store {
        Some(store) => {
            let opened = store.open(&context);
            (opened.profile, opened.unreadable)
        },
        None => (Profile::new(&context), None),
    };
    profile.lists.off_sites = off_sites.iter().cloned().collect();
    // Rule XP3 of `docs/design/proxy.md`: with a file that cannot be read the browser does not
    // know whether a proxy is used, so no value is chosen and nothing is sent until one is. The
    // choice holds for this run, since the file is left as it is.
    if unreadable.is_some() {
        profile
            .own
            .insert(proxy::CHOICE.to_owned(), proxy::UNCHOSEN.to_owned());
    }
    let text = fixed_file.and_then(|path| std::fs::read_to_string(path).ok());
    let read = fixed::read_file(text.as_deref(), context.build.packaged);
    fixed::apply(&mut profile, &read);
    Loaded {
        not_kept: store.is_none(),
        store,
        profile,
        unreadable,
        fixed: read,
        changes: 0,
    }
}

impl Loaded {
    /// Writes the settings (rule EN3), unless the file could not be read in this run.
    pub fn keep(&mut self, profile: &Profile) {
        self.changes += u64::from(self.profile != *profile);
        self.profile = profile.clone();
        let Some(store) = &self.store else {
            return;
        };
        if self.unreadable.is_some() {
            return;
        }
        if let Err(error) = store.write(profile) {
            note!("preck-shell: the settings could not be written: {error}");
            self.not_kept = true;
        }
    }

    /// Remembers the addresses of the tabs that show a page of the web, in the order of the row,
    /// and their groups (rule GR11 of `docs/design/ux/tab-groups.md`), for the setting
    /// `startup.open` (rule TB11 of `docs/design/ux/tabs.md`). Only while the setting asks for the
    /// tabs of last time: otherwise nothing of them is kept on disk, and a file left from a time
    /// when it did is taken away, as it is when there is no tab to keep. Nothing is touched where
    /// the file of the settings could not be read.
    pub fn remember_tabs(&self, windows: &[SavedTabs]) {
        let Some(store) = &self.store else {
            return;
        };
        if self.unreadable.is_some() {
            return;
        }
        if !opens_last_tabs(&self.profile, &context()) || windows.iter().all(SavedTabs::is_empty) {
            self.forget_tabs();
        } else if let Err(error) = store.write_last_tabs(windows) {
            note!("preck-shell: the tabs could not be remembered: {error}");
        }
    }

    /// Keeps the tabs for the next start, because the window has to be started again (issue
    /// #1032): whatever `startup.open` says, and only for that one start. Answers whether all of
    /// them will come back, which is what the window may say. Nothing of a private window is
    /// kept, and nothing where there is no profile or its settings could not be read.
    pub fn keep_for_restart(&self, windows: &[SavedTabs], window: WindowKind) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        if self.unreadable.is_some() {
            return false;
        }
        let mut kept = windows.to_vec();
        for tabs in &mut kept {
            tabs.retain(|address| parse_address(address).is_ok());
        }
        let count = |windows: &[SavedTabs]| windows.iter().map(|w| w.tabs.len()).sum::<usize>();
        let written = if window == WindowKind::Private || count(&kept) == 0 {
            store.clear_tabs_after_restart().map(|()| false)
        } else {
            store.write_tabs_after_restart(&kept).map(|()| true)
        };
        match written {
            Ok(written) => written && count(&kept) == count(windows),
            Err(error) => {
                note!("preck-shell: the tabs could not be kept for the next start: {error}");
                false
            },
        }
    }

    /// Whether this start opens the tabs that [`Loaded::keep_for_restart`] kept.
    pub fn restarts_with_tabs(&self) -> bool {
        self.unreadable.is_none() &&
            self.store
                .as_ref()
                .is_some_and(Store::has_tabs_after_restart)
    }

    /// The tabs that [`Loaded::keep_for_restart`] kept, once.
    pub fn take_tabs_after_restart(&self) -> Option<Vec<SavedTabs>> {
        if self.unreadable.is_some() {
            return None;
        }
        self.store.as_ref()?.take_tabs_after_restart()
    }

    /// Takes the file of the tabs of last time away, if the profile has one.
    pub fn forget_tabs(&self) {
        if let Some(store) = &self.store &&
            self.unreadable.is_none() &&
            let Err(error) = store.clear_last_tabs()
        {
            note!("preck-shell: the file of the tabs could not be removed: {error}");
        }
    }

    /// The facts the page states (rules EB1, EA2, and follow-up 18).
    pub fn facts(&self) -> Facts {
        let mut notices = Vec::new();
        if let Some(why) = &self.unreadable {
            note!("preck-shell: the file of the settings could not be read: {why}");
            notices.push(words::PROFILE_UNREADABLE.to_owned());
        } else if self.store.is_none() {
            notices.push(words::PROFILE_NONE.to_owned());
        } else if self.not_kept {
            notices.push(words::PROFILE_NOT_WRITTEN.to_owned());
        }
        Facts {
            version: crate::version::version().to_owned(),
            folder: String::new(),
            data_folder: self.store.as_ref().map(|store| {
                std::path::absolute(store.directory())
                    .unwrap_or_else(|_| store.directory().to_owned())
                    .display()
                    .to_string()
            }),
            default_browser: None,
            lists_date: None,
            private: false,
            file_lines: fixed::unread_lines(&self.fixed),
            notices,
            contrast_theme: false,
            system_less_motion: false,
        }
    }
}

/// The file beside the program that fixes settings (rule EA1).
pub fn fixed_file_beside_the_program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(fixed::FILE))
}

/// The palette of the browser's own windows (`appearance.palette`); Fjord for a value that is
/// not one of the four.
pub fn palette(profile: &Profile, context: &Context) -> Scheme {
    Scheme::parse(&profile.in_force(context, "appearance.palette")).unwrap_or_default()
}

/// Whether the browser's own windows are dark (`appearance.theme`), given what the system is
/// set to.
pub fn dark(profile: &Profile, context: &Context, system_dark: bool) -> bool {
    match profile.in_force(context, "appearance.theme").as_str() {
        "light" => false,
        "dark" => true,
        _ => system_dark,
    }
}

/// How large the browser's own windows are drawn: the setting `appearance.text_size`, as a
/// factor (rule EV2).
pub fn text_scale(profile: &Profile, context: &Context) -> f32 {
    let percent: f32 = profile
        .in_force(context, "appearance.text_size")
        .parse()
        .unwrap_or(100.0);
    (percent / 100.0).clamp(1.0, 2.0)
}

/// Whether the window's own parts stand still: the system asks for less motion (`system`), or the
/// person does with the setting `accessibility.motion` (rule EY1).
pub fn reduces_motion(profile: &Profile, context: &Context, system: bool) -> bool {
    system || profile.in_force(context, "accessibility.motion") == "reduce"
}

/// Whether pages run in content processes where that is the default (the setting
/// `pages.separate_processes`). It is read at the start of the program.
pub fn runs_pages_apart(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "pages.separate_processes") != "off"
}

/// Whether the card may draw the pages (the setting `appearance.graphics_card`). It is read at
/// the start of the program.
pub fn draws_on_card(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "appearance.graphics_card") != "off"
}

/// The person turned the card on again, from `before` to `after`: the early ends that
/// `card_mark.rs` counted in `folder` are forgotten.
pub fn forget_early_ends(
    before: &Profile,
    after: &Profile,
    context: &Context,
    folder: Option<&std::path::Path>,
) {
    if !draws_on_card(before, context) &&
        draws_on_card(after, context) &&
        let Some(folder) = folder
    {
        crate::card_mark::start_anew(folder);
    }
}

/// Whether web pages are told that the person wants less motion (the setting
/// `accessibility.motion_pages`).
pub fn asks_less_motion(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "accessibility.motion_pages") == "on"
}

/// The zoom of web pages: the setting `accessibility.zoom`, as a factor (rule EY4).
pub fn zoom(profile: &Profile, context: &Context) -> f32 {
    let percent: f32 = profile
        .in_force(context, "accessibility.zoom")
        .parse()
        .unwrap_or(100.0);
    (percent / 100.0).clamp(0.25, 5.0)
}

/// Whether blocking is on for all sites (the switch `blocking.enabled`).
pub fn blocking_on(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "blocking.enabled") == "on"
}

/// Whether the browser opens the tabs of last time (the setting `startup.open`).
pub fn opens_last_tabs(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "startup.open") == "last_tabs"
}

/// Whether the new tab page counts what was blocked (rule EG5).
pub fn counts_blocked(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "new_tab.blocked_count") != "off"
}

/// Whether the browser adds the pages that are visited to the history (the switch
/// `history.keep`, rule HI3 of `docs/design/ux/history.md`).
pub fn keeps_history(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "history.keep") != "off"
}

/// Whether the new tab page adds the sites visited often (the switch `new_tab.sites_often`).
pub fn shows_sites_often(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "new_tab.sites_often") != "off"
}

/// What the new tab page has on it (the settings `new_tab.*`).
pub fn new_tab_shows(profile: &Profile, context: &Context) -> Shows {
    let on = |id| profile.in_force(context, id) != "off";
    Shows {
        sites: on("new_tab.sites"),
        often: shows_sites_often(profile, context),
        search: on("new_tab.search"),
        cards: on("new_tab.cards"),
        background: Backdrop::from_id(&profile.in_force(context, "new_tab.background")),
    }
}

/// Whether each download waits for the person to choose Save (the switch `downloads.ask`).
pub fn asks_where_to_save(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "downloads.ask") == "on"
}

/// Whether a click with the middle button on a page scrolls it (the switch
/// `scrolling.middle_button`).
pub fn scrolls_with_middle_button(profile: &Profile, context: &Context) -> bool {
    profile.in_force(context, "scrolling.middle_button") == "on"
}

/// The folder that downloads go to, if the person (or the file beside the program) chose one
/// (the setting `downloads.folder`); none means the system's folder for downloads.
pub fn downloads_folder(profile: &Profile, _context: &Context) -> Option<std::path::PathBuf> {
    let chosen = profile
        .fixed
        .get("downloads.folder")
        .or_else(|| profile.own.get("downloads.folder"))?;
    let chosen = chosen.trim();
    (!chosen.is_empty()).then(|| std::path::PathBuf::from(chosen))
}

/// The place that sites that are allowed to know the location are told, if the profile holds one
/// that can be read (the setting `location.place`; rule LP1 of `docs/design/location.md`).
pub fn place(profile: &Profile, context: &Context) -> Option<crate::permission::location::Place> {
    super::place::place_of(profile, context)
}

/// Where a position comes from (the setting `location.source`; rule LO1 of
/// `docs/design/location.md`). The system's service is the source only where this build can ask
/// one and shows the setting (rule LS1): a profile that was copied from another system, or
/// written by hand, with a value that this build does not carry, gives the place, which sends
/// nothing. A value that is not one of the two is the usual value.
pub fn source(profile: &Profile, context: &Context) -> crate::permission::location::Source {
    use crate::permission::location::{Source, System};
    let stored = profile.in_force(context, "location.source");
    match Source::from_id(&stored) {
        Some(Source::System)
            if System::this().is_some() && context.build.carries(super::tree::thing(SOURCE)) =>
        {
            Source::System
        },
        _ => Source::Place,
    }
}

/// The name of the setting that says where a position comes from.
pub const SOURCE: &str = "location.source";

#[cfg(test)]
mod tests {
    #[test]
    fn only_allowed_allows_and_the_excepted_sites_are_kept_in_the_file() {
        let context = context();
        let mut profile = Profile::new(&context);
        assert!(embedded(&profile, &context).refused);
        for value in ["partitioned", "Allowed", ""] {
            profile
                .own
                .insert("cookies.third_party".to_owned(), value.to_owned());
            assert!(embedded(&profile, &context).refused, "{value}");
        }
        profile
            .own
            .insert("cookies.third_party".to_owned(), "allowed".to_owned());
        profile.lists.excepted = vec!["a.example".to_owned(), "b.example".to_owned()];
        assert_eq!(
            embedded(&profile, &context),
            Embedded {
                refused: false,
                allowed_sites: vec!["a.example".to_owned(), "b.example".to_owned()],
            }
        );
        let folder = tempfile::tempdir().expect("a folder");
        let store = Store::new(folder.path());
        store.write(&profile).expect("written");
        assert_eq!(
            store.open(&context).profile.lists.excepted,
            profile.lists.excepted
        );
    }

    #[test]
    fn a_new_profile_is_fjord_and_follows_the_system() {
        let context = super::context();
        let profile = super::Profile::new(&context);
        assert_eq!(super::palette(&profile, &context), super::Scheme::Fjord);
        assert!(super::dark(&profile, &context, true));
        assert!(!super::dark(&profile, &context, false));
        for scheme in super::Scheme::ALL {
            let chosen = profile
                .clone()
                .with_own(&[("appearance.palette", scheme.name())]);
            assert_eq!(super::palette(&chosen, &context), scheme);
        }
        let light = profile.clone().with_own(&[("appearance.theme", "light")]);
        assert!(!super::dark(&light, &context, true));
        let dark = profile.with_own(&[("appearance.theme", "dark")]);
        assert!(super::dark(&dark, &context, false));
    }

    use super::*;
    use crate::settings::tree::thing;

    fn profile_in(folder: &std::path::Path) -> Loaded {
        load(Some(folder), None, &Default::default())
    }

    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().expect("a folder")
    }

    #[test]
    fn the_tabs_come_back_once_whatever_startup_open_says() {
        let folder = folder();
        let loaded = profile_in(folder.path());
        assert!(!opens_last_tabs(&loaded.profile, &context()));
        let tabs = SavedTabs::read("https://example.org/\nhttps://example.net/\n");
        assert!(loaded.keep_for_restart(std::slice::from_ref(&tabs), WindowKind::Ordinary));
        let next = profile_in(folder.path());
        assert!(next.restarts_with_tabs());
        assert_eq!(next.take_tabs_after_restart(), Some(vec![tabs]));
        let after = profile_in(folder.path());
        assert!(!after.restarts_with_tabs());
        assert_eq!(after.take_tabs_after_restart(), None);
    }

    #[test]
    fn nothing_of_a_private_window_is_kept() {
        let folder = folder();
        let loaded = profile_in(folder.path());
        let tabs = SavedTabs::read("https://example.org/\n");
        assert!(!loaded.keep_for_restart(&[tabs], WindowKind::Private));
        assert!(!loaded.restarts_with_tabs());
        assert_eq!(loaded.take_tabs_after_restart(), None);
    }

    #[test]
    fn the_tabs_are_not_promised_where_they_do_not_all_come_back() {
        let tabs = [SavedTabs::read("https://example.org/\n")];
        // No profile folder.
        assert!(
            !load(None, None, &Default::default()).keep_for_restart(&tabs, WindowKind::Ordinary)
        );
        // Settings that cannot be read: nothing is written beside them.
        let unreadable = folder();
        std::fs::write(unreadable.path().join("settings.json"), "{").expect("a file");
        let loaded = profile_in(unreadable.path());
        assert!(!loaded.keep_for_restart(&tabs, WindowKind::Ordinary));
        assert!(!loaded.restarts_with_tabs());
        // The file cannot be written: something else stands in its place.
        let blocked = folder();
        std::fs::create_dir(blocked.path().join("tabs-after-restart.txt")).expect("a folder");
        assert!(!profile_in(blocked.path()).keep_for_restart(&tabs, WindowKind::Ordinary));
        // No tab with a page: what was kept a moment ago is taken away.
        let emptied = folder();
        let loaded = profile_in(emptied.path());
        assert!(loaded.keep_for_restart(&tabs, WindowKind::Ordinary));
        assert!(!loaded.keep_for_restart(&[SavedTabs::default()], WindowKind::Ordinary));
        assert!(!loaded.restarts_with_tabs());
        // One of them has an address that a start would not open: the rest are kept, and the
        // window does not say that the tabs come back.
        let some = SavedTabs::read("https://example.org/\nftp://example.org/\n");
        assert!(!loaded.keep_for_restart(&[some], WindowKind::Ordinary));
        assert_eq!(loaded.take_tabs_after_restart(), Some(tabs.to_vec()));
    }

    /// Issue #963: About says what `--version` says.
    #[test]
    fn about_is_given_the_version_of_this_build() {
        let loaded = load(None, None, &BTreeSet::new());
        assert_eq!(loaded.facts().version, crate::version::version());
    }

    #[test]
    fn licences_is_shown_in_about_and_pressing_it_asks_the_window_to_open_the_page() {
        use crate::settings::page::{OpenAt, Page, Stop};
        use crate::settings::tree::Cat;
        let context = context();
        let mut page = Page::open(
            context.clone(),
            keymap(),
            Profile::new(&context),
            Facts::default(),
            OpenAt::Menu,
        );
        page.show_category(Cat::About);
        assert!(
            page.stops().contains(&Stop::Thing(LICENCES)),
            "About does not show the button"
        );
        assert!(page.take_pressed().is_empty());
        page.click(Stop::Thing(LICENCES));
        assert_eq!(page.take_pressed(), vec![LICENCES]);
        // The press is taken once; the profile is not touched by it.
        assert!(page.take_pressed().is_empty());
        assert_eq!(page.profile, Profile::new(&context));
    }

    #[test]
    fn less_motion_is_shown_in_accessibility_and_pressing_it_turns_it_on() {
        use crate::settings::page::{OpenAt, Page, Stop};
        use crate::settings::tree::Cat;
        let context = context();
        let mut page = Page::open(
            context.clone(),
            keymap(),
            Profile::new(&context),
            Facts::default(),
            OpenAt::Menu,
        );
        page.show_category(Cat::Accessibility);
        let switch = Stop::Thing("accessibility.motion_pages");
        assert!(
            page.stops().contains(&switch),
            "Accessibility does not show the switch"
        );
        assert!(!asks_less_motion(&page.profile, &context));
        page.click(switch);
        assert!(asks_less_motion(&page.profile, &context));
    }

    #[test]
    fn the_card_is_on_until_the_person_turns_it_off_in_appearance() {
        use crate::settings::page::{OpenAt, Page, Stop};
        use crate::settings::tree::Cat;
        let context = context();
        let mut page = Page::open(
            context.clone(),
            keymap(),
            Profile::new(&context),
            Facts::default(),
            OpenAt::Menu,
        );
        page.show_category(Cat::Appearance);
        let switch = Stop::Thing("appearance.graphics_card");
        assert!(page.stops().contains(&switch), "no switch");
        assert!(draws_on_card(&page.profile, &context));
        page.click(switch);
        assert!(!draws_on_card(&page.profile, &context));
    }

    #[cfg(windows)]
    #[test]
    fn content_processes_are_on_until_the_person_turns_them_off_in_general() {
        use crate::settings::page::{OpenAt, Page, Stop};
        let context = context();
        let mut page = Page::open(
            context.clone(),
            keymap(),
            Profile::new(&context),
            Facts::default(),
            OpenAt::Menu,
        );
        let switch = Stop::Thing("pages.separate_processes");
        assert!(page.stops().contains(&switch), "no switch");
        assert!(runs_pages_apart(&page.profile, &context));
        page.click(switch);
        assert!(!runs_pages_apart(&page.profile, &context));
    }

    #[test]
    fn a_profile_can_turn_content_processes_off() {
        let context = context();
        let mut profile = Profile::new(&context);
        assert!(runs_pages_apart(&profile, &context));
        profile
            .own
            .insert("pages.separate_processes".to_owned(), "off".to_owned());
        assert!(!runs_pages_apart(&profile, &context));
    }

    #[test]
    fn only_the_card_turned_on_again_forgets_the_early_ends() {
        let folder = tempfile::tempdir().expect("a folder");
        let folder = folder.path();
        let context = context();
        let on = Profile::new(&context);
        let mut off = on.clone();
        off.own
            .insert("appearance.graphics_card".into(), "off".into());
        crate::card_mark::Mark::put(folder, false, 2, "Intel 1.0");
        for (before, after) in [(&on, &on), (&on, &off), (&off, &off)] {
            forget_early_ends(before, after, &context, Some(folder));
            assert!(crate::card_mark::read(folder).is_some());
        }
        forget_early_ends(&off, &on, &context, Some(folder));
        assert_eq!(crate::card_mark::read(folder), None);
    }

    #[test]
    fn the_window_stands_still_when_the_system_or_the_person_asks() {
        let context = context();
        let mut profile = Profile::new(&context);
        assert!(!reduces_motion(&profile, &context, false));
        assert!(reduces_motion(&profile, &context, true));
        profile
            .own
            .insert("accessibility.motion".to_owned(), "reduce".to_owned());
        assert!(reduces_motion(&profile, &context, false));
        // The setting that tells web pages does not change the window.
        let mut profile = Profile::new(&context);
        profile
            .own
            .insert("accessibility.motion_pages".to_owned(), "on".to_owned());
        assert!(!reduces_motion(&profile, &context, false));
    }

    #[test]
    fn every_setting_the_window_shows_is_a_thing_of_the_specification() {
        for id in SHOWN {
            let _ = thing(id);
        }
    }

    #[test]
    fn the_window_lists_every_command_and_fixes_the_four_of_rule_ek6() {
        let keymap = keymap();
        assert_eq!(keymap.commands.len(), Command::ALL.len());
        let mut fixed: Vec<&str> = keymap
            .commands
            .iter()
            .filter(|command| command.fixed)
            .map(|command| command.name.as_str())
            .collect();
        fixed.sort_unstable();
        assert_eq!(
            fixed,
            [
                "address.cancel",
                "focus.next",
                "focus.press",
                "focus.previous"
            ]
        );
        assert_eq!(
            keymap.get("navigation.back").map(|c| c.keys.clone()),
            Some(vec!["Alt+Left".to_owned()])
        );
        assert_eq!(
            keymap.get("settings.open").map(|c| c.keys.clone()),
            Some(vec!["Ctrl+,".to_owned()])
        );
    }

    #[test]
    fn a_key_given_to_a_command_sends_it_and_takes_the_key_from_no_one_else() {
        let context = context();
        let keymap = keymap();
        let profile = Profile::new(&context);
        let result = keymap.give_key(&profile, "settings.open", "Ctrl+Alt+J", false);
        assert!(result.ok, "{:?}", result.line);
        assert_eq!(
            command_for_keys(&result.profile, "Ctrl+Alt+J"),
            Some(Command::OpenSettings)
        );
        // A command can have several keys: its own stay.
        assert!(!keys_left(&result.profile, Command::OpenSettings, "Ctrl+,"));
        assert_eq!(command_for_keys(&result.profile, "Ctrl+R"), None);
        // Taking a key away from Reload leaves the command with the others, and the key sends
        // nothing.
        let result = keymap.remove_key(&profile, "navigation.reload", "F5");
        assert!(result.ok, "{:?}", result.line);
        assert!(keys_left(&result.profile, Command::Reload, "F5"));
        assert!(!keys_left(&result.profile, Command::Reload, "Ctrl+R"));
        assert!(!keys_left(&result.profile, Command::Back, "Alt+Left"));
    }

    #[test]
    fn nothing_is_sent_to_the_browsers_own_file_when_it_cannot_be_read() {
        let directory = tempfile::tempdir().expect("a folder");
        std::fs::write(directory.path().join("settings.json"), "not json").expect("a file");
        let mut loaded = load(Some(directory.path()), None, &BTreeSet::new());
        assert!(loaded.unreadable.is_some());
        let mut profile = loaded.profile.clone();
        profile
            .own
            .insert("appearance.text_size".to_owned(), "150".to_owned());
        loaded.keep(&profile);
        assert_eq!(
            std::fs::read_to_string(directory.path().join("settings.json")).expect("the file"),
            "not json"
        );
        assert!(loaded.facts().notices[0].contains("could not be read"));
    }

    #[test]
    fn a_damaged_file_of_settings_sends_nothing_and_the_person_gets_out_of_it_on_the_page() {
        use crate::settings::page::{Key, OpenAt, Page, Stop};
        for damaged in [
            "not json",
            r#"{"form": 1, "mode": "user-friendly", "values": {"network.proxy": "automatic"}}"#,
        ] {
            let directory = tempfile::tempdir().expect("a folder");
            let file = directory.path().join("settings.json");
            std::fs::write(&file, damaged).expect("a file");
            let mut loaded = load(Some(directory.path()), None, &BTreeSet::new());
            let mut context = context();
            // Also where the environment names a proxy.
            context.system.named = Some(proxy::Named::default());
            let told = |profile: &Profile| proxy::preferences(&context, profile).mode;
            assert_eq!(told(&loaded.profile), "refuse", "{damaged}");
            assert!(loaded.profile.changed_by_you(&context).is_empty());

            let mut page = Page::open(
                context.clone(),
                keymap(),
                loaded.profile.clone(),
                loaded.facts(),
                OpenAt::Proxy,
            );
            assert_eq!(page.focus, Stop::Thing(proxy::CHOICE));
            assert!(
                page.lines_of(thing(proxy::CHOICE))
                    .contains(&words::PROXY_UNREADABLE.to_owned())
            );
            // "No proxy" asks first, and "Cancel" keeps everything closed.
            page.choose(proxy::CHOICE, "none");
            assert_eq!(page.focus, Stop::Cancel);
            page.press(Key::Enter);
            assert_eq!(told(&page.profile), "refuse");
            page.choose(proxy::CHOICE, "none");
            page.press(Key::Tab);
            page.press(Key::Enter);
            assert_eq!(told(&page.profile), "none");
            assert!(
                !page
                    .lines_of(thing(proxy::CHOICE))
                    .contains(&words::PROXY_UNREADABLE.to_owned())
            );
            // The choice holds for this run, and the file stays as it was.
            loaded.keep(&page.profile);
            assert_eq!(told(&loaded.profile), "none");
            assert_eq!(std::fs::read_to_string(&file).expect("the file"), damaged);
        }
    }

    #[test]
    fn while_a_proxy_is_set_the_page_says_that_opened_downloads_do_not_use_it() {
        use crate::settings::page::{OpenAt, Page};
        use crate::settings::profile::change;
        for (choice, named, windows, says) in [
            ("none", true, false, false),
            ("manual", false, false, true),
            ("manual", false, true, true),
            ("system", true, false, true),
            ("system", false, false, false),
        ] {
            let mut context = context();
            context.system.windows = windows;
            context.system.named = named.then(proxy::Named::default);
            let profile = change(&context, &Profile::new(&context), proxy::CHOICE, choice).after;
            let page = Page::open(
                context,
                keymap(),
                profile,
                Default::default(),
                OpenAt::Proxy,
            );
            assert_eq!(
                page.lines_of(thing(proxy::CHOICE))
                    .contains(&words::PROXY_OPENED_DOWNLOADS.to_owned()),
                says,
                "{choice}, named: {named}, windows: {windows}"
            );
        }
    }

    #[test]
    fn a_choice_of_the_proxy_is_kept_for_the_next_start() {
        use crate::settings::profile::change;
        let directory = tempfile::tempdir().expect("a folder");
        let mut loaded = load(Some(directory.path()), None, &BTreeSet::new());
        let mut context = context();
        context.system.named = Some(proxy::Named::default());
        let mut profile = change(&context, &loaded.profile, proxy::CHOICE, "none").after;
        profile.lists.bypass = vec!["example.org".to_owned()];
        profile.own.insert(
            proxy::SERVER.to_owned(),
            "socks5://proxy.example:".to_owned(),
        );
        loaded.keep(&profile);
        let again = load(Some(directory.path()), None, &BTreeSet::new());
        // "No proxy" is written, so the environment does not win over it.
        assert_eq!(proxy::preferences(&context, &again.profile).mode, "none");
        assert_eq!(again.profile.lists.bypass, ["example.org"]);
        assert_eq!(proxy::Server::of(&again.profile).host, "proxy.example");
    }

    #[test]
    fn a_change_is_kept_for_the_next_start() {
        let directory = tempfile::tempdir().expect("a folder");
        let mut loaded = load(Some(directory.path()), None, &BTreeSet::new());
        assert!(loaded.unreadable.is_none());
        let mut profile = loaded.profile.clone();
        profile
            .own
            .insert("appearance.text_size".to_owned(), "150".to_owned());
        loaded.keep(&profile);
        let again = load(Some(directory.path()), None, &BTreeSet::new());
        assert_eq!(text_scale(&again.profile, &context()), 1.5);
    }
}
