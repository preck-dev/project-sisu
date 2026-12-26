// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The switch for this site, and the list of sites where blocking is off (section 7 of
//! `docs/design/ux/site-button.md`: rules SW1 to SW10, and setting `blocking.off_for_sites` of
//! section 13).
//!
//! [`Settings`] holds the choices, [`blocking_for`] says whether blocking is on for a site in a
//! window, and [`flip`] turns the switch in one tab and says what happens to every tab. The five
//! cases of section 7.3 are tests of it. The list in the profile is read and written by
//! [`Profile`]. [`Shared`] is the part of the settings that the engine's thread reads for every
//! request, so that the blocker is not asked for a page of a site where blocking is off (rule
//! SE4). Nothing here knows about Iced or the engine.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::site::site_key;
use crate::site_button::Blocking;
use crate::window_kind::WindowKind;

/// Whether blocking works at all (the setting `blocking.enabled`, and the blocker starting).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Blocker {
    On,
    /// Turned off for all sites: in the settings, or by not giving the program a lists file.
    Off,
    /// The lists could not be loaded (rule SE6).
    Unavailable,
}

/// The choices of the person.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settings {
    pub blocker: Blocker,
    /// The sites for which the person turned blocking off. They are kept in the profile (rule
    /// SW6).
    pub off_sites: BTreeSet<String>,
    /// Choices made in private windows: sites for which blocking was turned off there, and
    /// sites for which it was turned on there although the list says off. They are forgotten
    /// some minutes after the last private window has closed, or when the next one opens,
    /// whichever is first (rule PV4).
    pub private_off: BTreeSet<String>,
    pub private_on: BTreeSet<String>,
}

impl Settings {
    pub fn new(blocker: Blocker) -> Settings {
        Settings {
            blocker,
            off_sites: BTreeSet::new(),
            private_off: BTreeSet::new(),
            private_on: BTreeSet::new(),
        }
    }

    /// The private session is over, and the time for its late requests too: what was chosen in
    /// private windows is forgotten.
    pub fn forget_private(&mut self) {
        self.private_off.clear();
        self.private_on.clear();
    }
}

/// Whether blocking is on for the page of a site in a window (rules SW1, SW6, SW7).
pub fn blocking_for(site: &str, settings: &Settings, window: WindowKind) -> Blocking {
    match settings.blocker {
        Blocker::Unavailable => return Blocking::NotWorking,
        Blocker::Off => return Blocking::OffEverywhere,
        Blocker::On => {},
    }
    if window == WindowKind::Private {
        if settings.private_on.contains(site) {
            return Blocking::On;
        }
        if settings.private_off.contains(site) {
            return Blocking::OffHere;
        }
    }
    if settings.off_sites.contains(site) {
        Blocking::OffHere
    } else {
        Blocking::On
    }
}

/// Turns blocking off (or on) for a site in a window, as the switch does (rule SW6). In a
/// private window the change is kept in memory only, so that the list in the profile is not a
/// record of a site visited privately.
pub fn set(settings: &mut Settings, site: &str, window: WindowKind, turn_off: bool) {
    match window {
        WindowKind::Private => {
            settings.private_off.remove(site);
            settings.private_on.remove(site);
            if turn_off {
                settings.private_off.insert(site.to_owned());
            } else if settings.off_sites.contains(site) {
                settings.private_on.insert(site.to_owned());
            }
        },
        WindowKind::Ordinary => {
            if turn_off {
                settings.off_sites.insert(site.to_owned());
            } else {
                settings.off_sites.remove(site);
            }
        },
    }
}

/// A tab, as far as the switch is concerned.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tab {
    pub id: u32,
    pub window: WindowKind,
    pub site: String,
    /// Whether the page on screen was loaded with blocking on.
    pub loaded_with_blocking: bool,
    /// The page is the answer to a form that was sent (rule SW4).
    pub form: bool,
    /// The page asks before it is left (rule SW4).
    pub asks: bool,
}

/// What happened to a tab when the switch was turned in another or in the same one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Flipped {
    pub id: u32,
    pub now: Blocking,
    pub reloaded: bool,
    /// Why it was not reloaded, in the specification's words (section 7.3).
    pub why: &'static str,
}

/// There is no switch to turn: the page is not from a site, or blocking is off for all sites or
/// does not work (rule SW7).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NoSwitch;

/// Turns the switch in the panel of one tab, and says what happens to every tab (rules SW3 to
/// SW5). `stays` is the person's answer to a page that asks before it is left. The tab that was
/// turned in is reloaded unless it must not be, and no other tab is reloaded.
pub fn flip(
    settings: &mut Settings,
    tabs: &mut [Tab],
    id: u32,
    stays: bool,
) -> Result<Vec<Flipped>, NoSwitch> {
    let turned = tabs.iter().find(|tab| tab.id == id).ok_or(NoSwitch)?;
    let before = blocking_for(&turned.site, settings, turned.window);
    let turn_off = match before {
        Blocking::On => true,
        Blocking::OffHere => false,
        _ => return Err(NoSwitch),
    };
    let (site, window) = (turned.site.clone(), turned.window);
    set(settings, &site, window, turn_off);
    let mut result = Vec::new();
    for tab in tabs.iter_mut() {
        let now = blocking_for(&tab.site, settings, tab.window);
        let wanted = now.is_on();
        if tab.id == id {
            // Rules SW3 and SW4: the tab whose panel was used.
            let (reloaded, why) = if tab.form {
                (false, "it would send the form again")
            } else if tab.asks && stays {
                (false, "the person chose to stay")
            } else {
                tab.loaded_with_blocking = wanted;
                (true, "")
            };
            result.push(Flipped {
                id: tab.id,
                now,
                reloaded,
                why,
            });
        } else {
            // Rule SW5: no other tab is reloaded.
            let why = if tab.loaded_with_blocking == wanted {
                "not affected"
            } else {
                "waits for a reload"
            };
            result.push(Flipped {
                id: tab.id,
                now,
                reloaded: false,
                why,
            });
        }
    }
    Ok(result)
}

/// The part of the choices that the engine's thread reads for every request: the sites where
/// blocking is off in ordinary windows. The window changes it when the switch is turned.
#[derive(Clone, Debug, Default)]
pub struct Shared(
    Arc<Mutex<BTreeSet<String>>>,
    Arc<AtomicBool>,
    /// What private windows chose: off for these sites, and on for those.
    Arc<Mutex<(BTreeSet<String>, BTreeSet<String>)>>,
);

impl Shared {
    pub fn new(sites: &BTreeSet<String>) -> Shared {
        Shared(
            Arc::new(Mutex::new(sites.clone())),
            Arc::new(AtomicBool::new(false)),
            Arc::default(),
        )
    }

    /// What private windows chose ([`Settings::private_off`], [`Settings::private_on`]).
    pub fn replace_private(&self, off: &BTreeSet<String>, on: &BTreeSet<String>) {
        *self
            .2
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = (off.clone(), on.clone());
    }

    /// [`Shared::is_off_for`] for a page of a private window: what was chosen there goes before
    /// the list.
    pub fn is_off_for_private(&self, address: &str) -> bool {
        if !self.1.load(Ordering::SeqCst) &&
            let Some(site) = site_key(address)
        {
            let private = self
                .2
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if private.1.contains(&site) {
                return false;
            }
            if private.0.contains(&site) {
                return true;
            }
        }
        self.is_off_for(address)
    }

    pub fn replace(&self, sites: &BTreeSet<String>) {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = sites.clone();
    }

    /// Blocking is off for all sites (the switch `blocking.enabled` of the settings page): every
    /// page is then one where it is off.
    pub fn set_all_off(&self, off: bool) {
        self.1.store(off, Ordering::SeqCst);
    }

    /// Whether blocking is off for the page at `address`, which is the page that causes a
    /// request (rule SW1: the switch follows the tab's own page; a frame from another site
    /// inside it is blocked or not as the page's site says).
    pub fn is_off_for(&self, address: &str) -> bool {
        if self.1.load(Ordering::SeqCst) {
            return true;
        }
        let Some(site) = site_key(address) else {
            return false;
        };
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(&site)
    }
}

/// The profile's file of the sites where blocking is off: one site to a line.
#[derive(Clone, Debug)]
pub struct Profile {
    directory: PathBuf,
}

/// The name of the file in the profile.
pub const OFF_FOR_SITES_FILE: &str = "blocking-off-for-sites.txt";

impl Profile {
    pub fn new(directory: impl Into<PathBuf>) -> Profile {
        Profile {
            directory: directory.into(),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    fn file(&self) -> PathBuf {
        self.directory.join(OFF_FOR_SITES_FILE)
    }

    /// The sites in the file. A file that is not there is an empty list; a line that is blank
    /// or begins with `#` is left out.
    pub fn read(&self) -> io::Result<BTreeSet<String>> {
        match std::fs::read_to_string(self.file()) {
            Ok(text) => Ok(parse(&text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeSet::new()),
            Err(error) => Err(error),
        }
    }

    /// Writes the list, so that a file is never left half written: it is written beside the
    /// file and put in its place.
    pub fn write(&self, sites: &BTreeSet<String>) -> io::Result<()> {
        std::fs::create_dir_all(&self.directory)?;
        let temporary = self.directory.join(format!("{OFF_FOR_SITES_FILE}.new"));
        std::fs::write(&temporary, text_of(sites))?;
        std::fs::rename(&temporary, self.file())
    }
}

fn parse(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn text_of(sites: &BTreeSet<String>) -> String {
    let mut text = String::from(
        "# The sites where blocking is turned off, one to a line. The browser's window writes\n\
         # this file when the switch in the site panel is turned.\n",
    );
    for site in sites {
        text.push_str(site);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs() -> Vec<Tab> {
        let tab = |id, window, site: &str| Tab {
            id,
            window,
            site: site.to_owned(),
            loaded_with_blocking: true,
            form: false,
            asks: false,
        };
        vec![
            tab(1, WindowKind::Ordinary, "example.org"),
            tab(2, WindowKind::Ordinary, "example.org"),
            tab(3, WindowKind::Ordinary, "example.com"),
            tab(4, WindowKind::Private, "example.org"),
        ]
    }

    /// What the table of a case says about each tab: the words, and the line of its panel.
    fn rows(settings: &Settings, tabs: &[Tab], flipped: &[Flipped]) -> Vec<(String, String)> {
        flipped
            .iter()
            .map(|result| {
                let tab = tabs.iter().find(|tab| tab.id == result.id).expect("a tab");
                let what = if result.reloaded {
                    "reloaded".to_owned()
                } else {
                    format!("not reloaded: {}", result.why)
                };
                let line = crate::site_button::waiting(
                    tab.loaded_with_blocking,
                    blocking_for(&tab.site, settings, tab.window).is_on(),
                    tab.form,
                )
                .map(|waiting| waiting.line())
                .unwrap_or_default();
                (format!("{}: {}", result.now.name(), what), line)
            })
            .collect()
    }

    const LOADED_ON: &str =
        "This page was loaded with blocking on. Reload it to load what was blocked.";
    const LOADED_OFF: &str =
        "This page was loaded with blocking off. Reload it to block what it loads.";

    fn row(what: &str, line: &str) -> (String, String) {
        (what.to_owned(), line.to_owned())
    }

    #[test]
    fn case_1_the_switch_is_turned_off_in_tab_1() {
        let mut settings = Settings::new(Blocker::On);
        let mut tabs = tabs();
        let flipped = flip(&mut settings, &mut tabs, 1, false).expect("a switch");
        assert_eq!(
            rows(&settings, &tabs, &flipped),
            [
                row("off for this site: reloaded", ""),
                row(
                    "off for this site: not reloaded: waits for a reload",
                    LOADED_ON
                ),
                row("on: not reloaded: not affected", ""),
                row(
                    "off for this site: not reloaded: waits for a reload",
                    LOADED_ON
                ),
            ]
        );
        assert_eq!(
            settings.off_sites.iter().collect::<Vec<_>>(),
            ["example.org"]
        );
    }

    #[test]
    fn case_2_after_case_1_the_switch_is_turned_on_again_in_tab_2() {
        let mut settings = Settings::new(Blocker::On);
        let mut tabs = tabs();
        flip(&mut settings, &mut tabs, 1, false).expect("a switch");
        let flipped = flip(&mut settings, &mut tabs, 2, false).expect("a switch");
        assert_eq!(
            rows(&settings, &tabs, &flipped),
            [
                row("on: not reloaded: waits for a reload", LOADED_OFF),
                row("on: reloaded", ""),
                row("on: not reloaded: not affected", ""),
                row("on: not reloaded: not affected", ""),
            ]
        );
        assert!(settings.off_sites.is_empty());
    }

    #[test]
    fn case_3_the_page_is_the_answer_to_a_form_that_was_sent() {
        let mut settings = Settings::new(Blocker::On);
        let mut tabs = tabs();
        tabs[0].form = true;
        let flipped = flip(&mut settings, &mut tabs, 1, false).expect("a switch");
        assert_eq!(
            rows(&settings, &tabs, &flipped),
            [
                row(
                    "off for this site: not reloaded: it would send the form again",
                    "Blocking is now off for this site. This page was not reloaded, because that would send your form again."
                ),
                row(
                    "off for this site: not reloaded: waits for a reload",
                    LOADED_ON
                ),
                row("on: not reloaded: not affected", ""),
                row(
                    "off for this site: not reloaded: waits for a reload",
                    LOADED_ON
                ),
            ]
        );
        assert_eq!(settings.off_sites.len(), 1);
    }

    #[test]
    fn case_4_the_page_asks_before_it_is_left_and_the_person_stays() {
        let mut settings = Settings::new(Blocker::On);
        let mut tabs = tabs();
        tabs[0].asks = true;
        let flipped = flip(&mut settings, &mut tabs, 1, true).expect("a switch");
        assert_eq!(
            rows(&settings, &tabs, &flipped),
            [
                row(
                    "off for this site: not reloaded: the person chose to stay",
                    LOADED_ON
                ),
                row(
                    "off for this site: not reloaded: waits for a reload",
                    LOADED_ON
                ),
                row("on: not reloaded: not affected", ""),
                row(
                    "off for this site: not reloaded: waits for a reload",
                    LOADED_ON
                ),
            ]
        );
        assert_eq!(settings.off_sites.len(), 1);
    }

    #[test]
    fn case_5_the_switch_is_turned_off_in_a_private_window() {
        let mut settings = Settings::new(Blocker::On);
        let mut tabs = tabs();
        let flipped = flip(&mut settings, &mut tabs, 4, false).expect("a switch");
        assert_eq!(
            rows(&settings, &tabs, &flipped),
            [
                row("on: not reloaded: not affected", ""),
                row("on: not reloaded: not affected", ""),
                row("on: not reloaded: not affected", ""),
                row("off for this site: reloaded", ""),
            ]
        );
        // Kept in the profile: nothing.
        assert!(settings.off_sites.is_empty());
        // After the last private window is closed, blocking for the site in a new private window
        // is on.
        settings.forget_private();
        assert_eq!(
            blocking_for("example.org", &settings, WindowKind::Private),
            Blocking::On
        );
    }

    #[test]
    fn a_private_window_can_turn_blocking_on_where_the_list_says_off_and_forgets_it() {
        let mut settings = Settings::new(Blocker::On);
        settings.off_sites.insert("example.org".to_owned());
        assert_eq!(
            blocking_for("example.org", &settings, WindowKind::Private),
            Blocking::OffHere
        );
        set(&mut settings, "example.org", WindowKind::Private, false);
        assert_eq!(
            blocking_for("example.org", &settings, WindowKind::Private),
            Blocking::On
        );
        // The ordinary window and the list are not changed by it.
        assert_eq!(
            blocking_for("example.org", &settings, WindowKind::Ordinary),
            Blocking::OffHere
        );
        assert_eq!(settings.off_sites.len(), 1);
        settings.forget_private();
        assert_eq!(
            blocking_for("example.org", &settings, WindowKind::Private),
            Blocking::OffHere
        );
    }

    #[test]
    fn there_is_no_switch_when_blocking_is_off_for_all_sites_or_does_not_work() {
        for blocker in [Blocker::Off, Blocker::Unavailable] {
            let mut settings = Settings::new(blocker);
            let mut tabs = tabs();
            assert_eq!(flip(&mut settings, &mut tabs, 1, false), Err(NoSwitch));
            assert!(settings.off_sites.is_empty());
        }
        assert_eq!(
            blocking_for(
                "example.org",
                &Settings::new(Blocker::Off),
                WindowKind::Ordinary
            ),
            Blocking::OffEverywhere
        );
        assert_eq!(
            blocking_for(
                "example.org",
                &Settings::new(Blocker::Unavailable),
                WindowKind::Ordinary
            ),
            Blocking::NotWorking
        );
    }

    #[test]
    fn the_engine_side_knows_the_page_by_its_site() {
        let sites = BTreeSet::from(["example.org".to_owned()]);
        let shared = Shared::new(&sites);
        // Every name of the site, not another site, and not a page that is not from a site.
        assert!(shared.is_off_for("https://www.example.org/a"));
        assert!(shared.is_off_for("https://shop.example.org/"));
        assert!(!shared.is_off_for("https://example.com/"));
        assert!(!shared.is_off_for("file:///tmp/example.org"));
        shared.replace(&BTreeSet::new());
        assert!(!shared.is_off_for("https://www.example.org/a"));
    }

    #[test]
    fn the_list_in_the_profile_is_written_and_read_back() {
        let directory = tempfile::tempdir().expect("a directory");
        let profile = Profile::new(directory.path().join("profile"));
        // No file is an empty list.
        assert_eq!(profile.read().expect("read"), BTreeSet::new());
        let sites = BTreeSet::from(["example.org".to_owned(), "evil.test".to_owned()]);
        profile.write(&sites).expect("written");
        assert_eq!(profile.read().expect("read"), sites);
        // Taking a site off is a new list.
        let fewer = BTreeSet::from(["evil.test".to_owned()]);
        profile.write(&fewer).expect("written");
        assert_eq!(profile.read().expect("read"), fewer);
        // Nothing is left beside the file.
        let names: Vec<String> = std::fs::read_dir(profile.directory())
            .expect("a directory")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [OFF_FOR_SITES_FILE]);
    }

    #[test]
    fn comments_and_blank_lines_in_the_file_are_left_out() {
        assert_eq!(
            parse("# a comment\n\n example.org \nevil.test\n"),
            BTreeSet::from(["example.org".to_owned(), "evil.test".to_owned()])
        );
    }
}
