// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Zoom (issue #365; rules PZ1 to PZ7 of `docs/design/ux/find-and-zoom.md`): the steps, what is
//! kept for each site, and when the indicator of the address field is shown. The file in the
//! profile is [`store`]. Nothing here knows of Iced or of the engine.

pub mod store;

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use crate::site::Site;
use crate::strings::find as words;
use crate::tab::TabId;
use crate::window_kind::WindowKind;

/// The zooms that a page can have, in per cent: the list that Chromium has (rule PZ1).
pub const STEPS: [u32; 17] = [
    25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500,
];

/// The least and the most that a page can be zoomed, as a factor.
pub const LEAST: f32 = 0.25;
pub const MOST: f32 = 5.0;

/// A zoom as the per cent that a person reads: 1.5 is 150.
pub fn percent_of(factor: f32) -> u32 {
    (factor * 100.0).round().max(0.0) as u32
}

/// The factor of a number of per cent.
pub fn factor_of(percent: u32) -> f32 {
    percent as f32 / 100.0
}

/// The zoom one step above or below `current`, going `up` or down (rule PZ1). It stays at the
/// end of the list when there is no step beyond.
pub fn step(current: f32, up: bool) -> f32 {
    let now = percent_of(current);
    let next = if up {
        STEPS
            .iter()
            .copied()
            .find(|candidate| *candidate > now)
            .unwrap_or(STEPS[STEPS.len() - 1])
    } else {
        STEPS
            .iter()
            .rev()
            .copied()
            .find(|candidate| *candidate < now)
            .unwrap_or(STEPS[0])
    };
    factor_of(next)
}

/// Whether two zooms are the same to a person.
pub fn same(a: f32, b: f32) -> bool {
    percent_of(a) == percent_of(b)
}

/// What a zoom is kept for (rule PZ2): the host of a page of the web, or else the page that the
/// tab shows now.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Place {
    Host(String),
    /// A page with no host (a file, `about:`): zoomed for its tab, and for as long as the tab
    /// shows it.
    Page(String),
}

impl Place {
    /// The place of the page at `address`.
    pub fn of(address: &str) -> Place {
        match Site::of(address) {
            Some(site) => Place::Host(site.host),
            None => Place::Page(address.to_owned()),
        }
    }
}

/// What the address field shows when the zoom is not the default (rule PZ5).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Indicator {
    pub percent: u32,
    pub default_percent: u32,
}

impl Indicator {
    /// The words drawn in the indicator: `150%`.
    pub fn shown(self) -> String {
        words::zoom_shown(self.percent)
    }

    /// Its name: `Zoom 150%`.
    pub fn name(self) -> String {
        words::zoom_name(self.percent)
    }

    /// What pressing it does: `Press to go back to 100%`.
    pub fn description(self) -> String {
        words::zoom_description(self.default_percent)
    }
}

/// What the window remembers of zoom: the zoom of each host, which is written to the profile, the
/// zoom of the pages that have no host, which lasts as long as the tab shows the page, and the
/// default (the setting). The windows of a profile share all but the pages with no host
/// ([`Memory::another`]): those are known by a tab's number, which is a number of one window.
#[derive(Debug)]
pub struct Memory {
    shared: Rc<RefCell<Levels>>,
    pages: HashMap<TabId, (String, f32)>,
    /// Why the file could not be read, if it could not: nothing is written then (rule PZ3).
    unreadable: Option<String>,
    /// A private window has zooms of hosts of its own (rule PV2 of
    /// `docs/design/ux/windows.md`).
    window: WindowKind,
}

/// The part of [`Memory`] that the windows share.
#[derive(Debug)]
struct Levels {
    hosts: BTreeMap<String, f32>,
    /// What was set in private windows: never written, and forgotten with the last of them.
    private_hosts: BTreeMap<String, f32>,
    default: f32,
    changed: bool,
    /// Changes whenever a zoom that a page has might have changed, so that a window that has
    /// given the engine's pages their zoom knows when to do it again.
    version: u64,
}

impl Default for Memory {
    fn default() -> Self {
        Memory::new(BTreeMap::new(), None)
    }
}

impl Memory {
    pub fn new(hosts: BTreeMap<String, f32>, unreadable: Option<String>) -> Memory {
        Memory {
            shared: Rc::new(RefCell::new(Levels {
                hosts,
                private_hosts: BTreeMap::new(),
                default: 1.0,
                changed: false,
                version: 0,
            })),
            pages: HashMap::new(),
            unreadable,
            window: WindowKind::Ordinary,
        }
    }

    /// Says what kind of window the memory is in. A private window starts at the default for
    /// every host: a zoom kept for a site can be read by its page, and would link two visits.
    pub fn set_window(&mut self, window: WindowKind) {
        self.window = window;
    }

    /// The last private window was closed: the zooms set in private windows are forgotten.
    pub fn forget_private(&self) {
        let mut levels = self.shared.borrow_mut();
        levels.private_hosts.clear();
        levels.version += 1;
    }

    /// The memory of another window of the same profile.
    pub fn another(&self) -> Memory {
        Memory {
            shared: self.shared.clone(),
            pages: HashMap::new(),
            unreadable: self.unreadable.clone(),
            window: WindowKind::Ordinary,
        }
    }

    /// The zoom of a page that has none of its own: the setting "Zoom for web pages".
    pub fn set_default(&mut self, factor: f32) {
        let mut levels = self.shared.borrow_mut();
        levels.default = factor.clamp(LEAST, MOST);
        levels.version += 1;
    }

    /// Changes whenever the zoom that some page has might have changed.
    pub fn version(&self) -> u64 {
        self.shared.borrow().version
    }

    pub fn default_zoom(&self) -> f32 {
        self.shared.borrow().default
    }

    /// The zoom that the page of `tab` at `place` has now.
    pub fn effective(&self, tab: TabId, place: &Place) -> f32 {
        let levels = self.shared.borrow();
        match place {
            Place::Host(host) => if self.window.is_private() {
                &levels.private_hosts
            } else {
                &levels.hosts
            }
            .get(host)
            .copied()
            .unwrap_or(levels.default),
            Place::Page(address) => match self.pages.get(&tab) {
                Some((kept, factor)) if kept == address => *factor,
                _ => levels.default,
            },
        }
    }

    /// Sets the zoom of the page of `tab` at `place`. A zoom that is the default is not kept, so
    /// that a later change of the default is followed (rule PZ4).
    pub fn set(&mut self, tab: TabId, place: &Place, factor: f32) {
        let factor = factor.clamp(LEAST, MOST);
        let mut levels = self.shared.borrow_mut();
        levels.version += 1;
        match place {
            Place::Host(host) if self.window.is_private() => {
                if same(factor, levels.default) {
                    levels.private_hosts.remove(host);
                } else {
                    levels.private_hosts.insert(host.clone(), factor);
                }
            },
            Place::Host(host) => {
                let before = levels.hosts.get(host).copied();
                if same(factor, levels.default) {
                    if levels.hosts.remove(host).is_some() {
                        levels.changed = true;
                    }
                } else if before != Some(factor) {
                    levels.hosts.insert(host.clone(), factor);
                    levels.changed = true;
                }
            },
            Place::Page(address) => {
                if same(factor, levels.default) {
                    self.pages.remove(&tab);
                } else {
                    self.pages.insert(tab, (address.clone(), factor));
                }
            },
        }
    }

    /// Takes the zoom that the tab's page with no host has, for a tab that goes to another
    /// window.
    pub fn take_page(&mut self, tab: TabId) -> Option<(String, f32)> {
        self.pages.remove(&tab)
    }

    /// Keeps what [`Memory::take_page`] took, under the tab's number in this window.
    pub fn put_page(&mut self, tab: TabId, page: Option<(String, f32)>) {
        if let Some(page) = page {
            self.pages.insert(tab, page);
        }
    }

    /// The tab was closed: what it kept goes.
    pub fn forget(&mut self, tab: TabId) {
        self.pages.remove(&tab);
        self.shared.borrow_mut().version += 1;
    }

    /// What the indicator shows for the page, if it is not at the default.
    pub fn indicator(&self, tab: TabId, place: &Place) -> Option<Indicator> {
        let factor = self.effective(tab, place);
        let default = self.default_zoom();
        (!same(factor, default)).then(|| Indicator {
            percent: percent_of(factor),
            default_percent: percent_of(default),
        })
    }

    /// The hosts that have a zoom of their own, for the file.
    pub fn hosts(&self) -> Ref<'_, BTreeMap<String, f32>> {
        Ref::map(self.shared.borrow(), |levels| &levels.hosts)
    }

    /// Whether the hosts changed since the last call, and so the file is to be written. Never
    /// while the file could not be read.
    pub fn take_changed(&mut self) -> bool {
        !self.window.is_private() &&
            std::mem::take(&mut self.shared.borrow_mut().changed) &&
            self.unreadable.is_none()
    }

    /// Why the file could not be read, if it could not.
    pub fn unreadable(&self) -> Option<&str> {
        self.unreadable.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str) -> Place {
        Place::of(&format!("https://{name}/guide"))
    }

    #[test]
    fn the_steps_go_up_and_down_the_list_and_stop_at_its_ends() {
        let mut up = 1.0;
        let mut seen = Vec::new();
        for _ in 0..12 {
            up = step(up, true);
            seen.push(percent_of(up));
        }
        assert_eq!(
            seen,
            [110, 125, 150, 175, 200, 250, 300, 400, 500, 500, 500, 500]
        );
        let mut down = 1.0;
        let mut seen = Vec::new();
        for _ in 0..10 {
            down = step(down, false);
            seen.push(percent_of(down));
        }
        assert_eq!(seen, [90, 80, 75, 67, 50, 33, 25, 25, 25, 25]);
    }

    #[test]
    fn a_zoom_that_is_between_two_steps_goes_to_the_next_one_in_its_direction() {
        assert_eq!(percent_of(step(1.2, true)), 125);
        assert_eq!(percent_of(step(1.2, false)), 110);
        assert_eq!(percent_of(step(0.2, true)), 25);
        assert_eq!(percent_of(step(9.0, false)), 500);
    }

    #[test]
    fn the_list_is_in_order_and_inside_the_limits() {
        assert!(STEPS.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(factor_of(STEPS[0]), LEAST);
        assert_eq!(factor_of(STEPS[STEPS.len() - 1]), MOST);
        assert!(STEPS.contains(&100));
    }

    #[test]
    fn a_page_of_the_web_is_kept_by_its_host_and_a_file_by_its_tab() {
        assert_eq!(host("example.org"), Place::Host("example.org".to_owned()));
        assert_ne!(host("docs.example.org"), host("example.org"));
        assert_eq!(
            Place::of("http://127.0.0.1:8080/a"),
            Place::Host("127.0.0.1".to_owned())
        );
        assert_eq!(
            Place::of("file:///tmp/a.html"),
            Place::Page("file:///tmp/a.html".to_owned())
        );
        assert_eq!(
            Place::of("about:blank"),
            Place::Page("about:blank".to_owned())
        );
    }

    #[test]
    fn a_zoom_is_the_hosts_and_every_tab_of_the_host_has_it() {
        let mut memory = Memory::default();
        memory.set(1, &host("example.org"), 1.5);
        assert!(memory.take_changed());
        assert!(!memory.take_changed());
        assert_eq!(memory.effective(2, &host("example.org")), 1.5);
        assert_eq!(memory.effective(2, &host("docs.example.org")), 1.0);
        let indicator = memory.indicator(1, &host("example.org")).unwrap();
        assert_eq!(indicator.name(), "Zoom 150%");
        assert_eq!(indicator.shown(), "150%");
        assert_eq!(indicator.description(), "Press to go back to 100%");
        assert_eq!(memory.indicator(1, &host("docs.example.org")), None);
    }

    #[test]
    fn going_back_to_the_default_forgets_the_host_and_follows_the_setting() {
        let mut memory = Memory::default();
        memory.set(1, &host("example.org"), 1.5);
        memory.take_changed();
        memory.set(1, &host("example.org"), 1.0);
        assert!(memory.take_changed());
        assert!(memory.hosts().is_empty());
        memory.set_default(1.25);
        assert_eq!(memory.effective(1, &host("example.org")), 1.25);
        // The default is not announced; a zoom away from it is.
        assert_eq!(memory.indicator(1, &host("example.org")), None);
        memory.set(1, &host("example.org"), 1.5);
        let indicator = memory.indicator(1, &host("example.org")).unwrap();
        assert_eq!(indicator.default_percent, 125);
        assert_eq!(indicator.description(), "Press to go back to 125%");
    }

    #[test]
    fn a_page_without_a_host_is_zoomed_for_its_tab_while_it_shows_that_page() {
        let mut memory = Memory::default();
        let page = Place::of("file:///tmp/a.html");
        memory.set(7, &page, 2.0);
        assert!(!memory.take_changed(), "nothing is written for a tab");
        assert_eq!(memory.effective(7, &page), 2.0);
        assert_eq!(memory.effective(8, &page), 1.0);
        assert_eq!(memory.effective(7, &Place::of("file:///tmp/b.html")), 1.0);
        memory.forget(7);
        assert_eq!(memory.effective(7, &page), 1.0);
    }

    #[test]
    fn a_file_that_could_not_be_read_is_never_written() {
        let mut memory = Memory::new(BTreeMap::new(), Some("damaged".to_owned()));
        memory.set(1, &host("example.org"), 1.5);
        assert!(!memory.take_changed());
        assert_eq!(memory.effective(1, &host("example.org")), 1.5);
        assert_eq!(memory.unreadable(), Some("damaged"));
    }

    /// Rule PV2: nothing of the zoom of a site goes between an ordinary and a private window,
    /// and what is set in a private window is not written.
    #[test]
    fn a_private_window_has_zooms_of_its_own_that_are_never_written() {
        let mut ordinary = Memory::default();
        ordinary.set(1, &host("example.org"), 1.5);
        assert!(ordinary.take_changed());
        let mut private = ordinary.another();
        private.set_window(WindowKind::Private);
        assert_eq!(private.effective(1, &host("example.org")), 1.0);
        private.set(1, &host("example.org"), 2.0);
        private.set(1, &host("example.net"), 2.0);
        assert!(!private.take_changed());
        assert!(!ordinary.take_changed());
        assert_eq!(ordinary.effective(1, &host("example.org")), 1.5);
        assert_eq!(ordinary.effective(1, &host("example.net")), 1.0);
        assert_eq!(ordinary.hosts().len(), 1);
        // Another private window has the same, until the last one is closed.
        let mut second = ordinary.another();
        second.set_window(WindowKind::Private);
        assert_eq!(second.effective(1, &host("example.net")), 2.0);
        ordinary.forget_private();
        assert_eq!(second.effective(1, &host("example.net")), 1.0);
    }

    #[test]
    fn a_zoom_outside_the_limits_is_brought_inside() {
        let mut memory = Memory::default();
        memory.set(1, &host("example.org"), 12.0);
        assert_eq!(memory.effective(1, &host("example.org")), MOST);
        memory.set(1, &host("example.org"), 0.01);
        assert_eq!(memory.effective(1, &host("example.org")), LEAST);
    }
}
