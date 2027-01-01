// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A tab, and the list of them.
//!
//! The page, its address, its title, whether it is loading and whether back and forward are
//! possible belong to a tab, not to the window. The window holds a list of tabs that is one long
//! for now, and the toolbar shows the active one. Nothing here assumes a tab has a width.

pub mod group;
pub mod saved;

use group::{Group, GroupId};

use crate::address;
use crate::icons::Icon;
use crate::page::PageState;
use crate::report_page::ReportPage;
use crate::start_page::StartPage;

/// What a tab shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Content {
    /// One of the window's own pages. The engine is not asked for anything.
    Start(StartPage),
    /// A page of the web, drawn by the engine.
    Web,
    /// The report page (`about:report`, section 9 of `docs/design/ux/broken-site.md`), drawn by
    /// the window like the two above (`report_view.rs`). The engine is not asked for anything,
    /// and the page it was on stays behind it, as the blank page does behind the new tab page.
    Report,
    /// The settings page (`about:settings`), drawn by the window like the pages above
    /// (`settings_view.rs`). The engine is not asked for anything.
    Settings,
    /// The page of all downloads (`about:downloads`, rule DL7 of `docs/design/ux/downloads.md`),
    /// drawn by the window (`download_view.rs`). The engine is asked for nothing, and the page
    /// the tab was on stays behind it, as it does behind the report page.
    Downloads,
    /// The bookmarks page (`about:bookmarks`, `docs/design/ux/bookmarks.md`, rule BK5), drawn by
    /// the window like the settings page (`bookmarks_view.rs`). The engine is not asked for
    /// anything.
    Bookmarks,
    /// The history page (`about:history`, `docs/design/ux/history.md`, rule HI4), drawn by the
    /// window like the bookmarks page (`history_view.rs`). The engine is not asked for anything.
    History,
}

impl Default for Content {
    /// A tab with no address shows the new tab page.
    fn default() -> Self {
        Content::Start(StartPage::NewTab)
    }
}

impl Content {
    /// Whether this is a page of the window's own that stands in front of the engine's page and
    /// leaves it behind, as it was, with the same document: Settings, the report, the downloads,
    /// the bookmarks and the history. The new tab page is not one: the engine's page behind it is
    /// the blank page.
    pub fn leaves_the_page_behind(self) -> bool {
        matches!(
            self,
            Content::Settings |
                Content::Report |
                Content::Downloads |
                Content::Bookmarks |
                Content::History
        )
    }
}

/// The number of a tab: it never changes while the tab lives, and is never given to another tab
/// of the window, so a place in the row is not a name for it.
pub type TabId = u32;

/// One page, and what is in the address field for it.
#[derive(Clone, Debug, Default)]
pub struct Tab {
    /// Its number, given when the tab is put in the list ([`Tabs::open`]).
    pub id: TabId,
    /// The group that the tab is in, if it is in one.
    pub group: Option<GroupId>,
    pub content: Content,
    pub page: PageState,
    /// What is in the address field.
    pub address: String,
    /// Whether the person has changed the text of the field since the page set it.
    pub address_edited: bool,
    /// A message for the status panel: an address that was refused.
    pub notice: Option<String>,
    /// The words of `notice` when it says why the address that was typed was refused. That
    /// message stands under the address field, where the person is looking, and not at the
    /// corner of the window (issue #472, W5). Only the text that is equal to `notice` counts,
    /// so that a notice that was put after it, whoever put it, is shown in the corner.
    pub refusal: Option<String>,
    /// The report, while the tab shows the report page. It lives and dies with the page (rule
    /// NR13): nothing keeps it.
    pub report: Option<ReportPage>,
    /// What the tab shows again when the report page is left with Back: the page it was opened
    /// from.
    pub return_to: Content,
    /// What the history was last told of this tab's page (rule HI1).
    pub recorded: Recorded,
    /// When it was last in front: a larger number is later, and 0 is never (rule G7 of the
    /// address field).
    pub used: u64,
    /// The address of a page that is not loaded until the person goes to the tab: one that was
    /// open when the window asked to be started again (issue #1032).
    pub unloaded: Option<String>,
    /// The tab whose page asked for this one, while it is in the same window.
    pub opener: Option<TabId>,
    /// A page asked for this tab (rule NT10).
    pub by_page: bool,
}

/// What the history was told of a tab's page: the number of loads then, its address and title.
#[derive(Clone, Debug, Default)]
pub struct Recorded {
    loads: u64,
    url: Option<String>,
    title: Option<String>,
    /// Whether the icon of the visit has been taken.
    icon_taken: bool,
}

/// What a tab's page gives the history (rule HI1).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Visited {
    /// A page finished loading, and is not the one the tab was on: a visit.
    Visit { url: String, title: Option<String> },
    /// The page that was visited set its title after it loaded.
    Retitled { url: String, title: String },
}

/// The address the field shows on the report page: it has the address that a person types to
/// reach a report about the browser (rule NR1).
pub const REPORT_ADDRESS: &str = "about:report";

impl Tab {
    /// The icon that stands on the tab where no site's icon does: the page's own, for a page of
    /// the window, and the plain shape for a page of the web.
    pub fn own_icon(&self) -> Icon {
        match self.content {
            Content::Start(StartPage::NewTab) => Icon::NewTab,
            Content::Settings => Icon::Settings,
            Content::Bookmarks => Icon::Bookmarks,
            Content::History => Icon::History,
            Content::Downloads => Icon::Downloads,
            Content::Web if self.page.failure.is_some() || self.page.crashed.is_some() => {
                Icon::Failed
            },
            Content::Web | Content::Report | Content::Start(_) => Icon::Page,
        }
    }

    /// The site's own icon, if it is what stands on the tab: the tab shows a page of the web that
    /// loaded.
    pub fn site_icon(&self) -> Option<&crate::site_icon::SiteIcon> {
        (self.content == Content::Web && self.own_icon() == Icon::Page)
            .then_some(self.page.icon.as_ref())
            .flatten()
    }

    /// Says why the address that was typed was refused, at the address field (issue #472, W5).
    pub fn refuse_address(&mut self, error: &crate::address::AddressError) {
        let said = error.to_string();
        self.notice = Some(said.clone());
        self.refusal = Some(said);
    }

    /// Whether the notice is the refusal of the address that was typed, which is shown at the
    /// field.
    pub fn notice_is_refusal(&self) -> bool {
        self.notice.is_some() && self.notice == self.refusal
    }

    /// The page of the web that the tab is on, or will load when the person goes to it (issue
    /// #1032): what another tab may offer to switch to (rule G8).
    pub fn open_address(&self) -> Option<String> {
        self.unloaded
            .clone()
            .or_else(|| self.page.url.clone().filter(|url| url != "about:blank"))
    }

    /// The address that the tab is opened again at, if it is one that can be (rule TB8): a page
    /// of the web, or the page of settings. The new tab page and the welcome page have nothing
    /// to open again, and the report page lives and dies with the page it was made on (rule
    /// NR13).
    pub fn closed_address(&self) -> Option<String> {
        match self.content {
            Content::Web => {
                if let Some(address) = &self.unloaded {
                    return Some(address.clone());
                }
                let address = self
                    .page
                    .url
                    .clone()
                    .filter(|url| url != "about:blank")
                    .unwrap_or_else(|| self.address.clone());
                (!address.is_empty()).then_some(address)
            },
            Content::Settings => Some(crate::strings::settings::ADDRESS.to_string()),
            Content::Start(_) | Content::Report | Content::Downloads => None,
            Content::Bookmarks => Some(crate::strings::bookmarks::ADDRESS.to_string()),
            Content::History => Some(crate::strings::history::ADDRESS.to_string()),
        }
    }

    /// The text for the tab's label: the page's title, or a name for a tab with none.
    pub fn label(&self, empty: &str) -> String {
        match self.content {
            Content::Start(page) => page.tab_label(empty),
            Content::Settings => crate::strings::settings::TITLE.to_string(),
            Content::Downloads => crate::strings::downloads::TITLE.to_string(),
            Content::Bookmarks => crate::strings::bookmarks::TITLE.to_string(),
            Content::History => crate::strings::history::TITLE.to_string(),
            // The heading of the page is the tab's title (NA5).
            Content::Report => match &self.report {
                Some(report) => report.screen().heading.to_string(),
                None => empty.to_string(),
            },
            Content::Web => self.web_name().unwrap_or_else(|| empty.to_string()),
        }
    }

    /// What a tab of a page of the web is called: the page's title, or, of a page that has none,
    /// the host and the last part of its address. `None` with neither.
    pub fn web_name(&self) -> Option<String> {
        if let Some(title) = self.page.title.as_deref() &&
            !title.trim().is_empty()
        {
            return Some(title.to_string());
        }
        // A page that has not been loaded yet is on the engine's blank page, or on none: the
        // field says where it goes, unless the person has typed in it since.
        // A blank page that was asked for has its address in the field, and no name.
        let address = self
            .unloaded
            .as_deref()
            .or_else(|| self.page.url.as_deref().filter(|url| *url != "about:blank"))
            .or_else(|| (!self.address_edited).then_some(self.address.as_str()))
            .filter(|address| !address.is_empty() && *address != "about:blank")?;
        Some(address::page_name(address))
    }

    /// Takes what the engine now says of the tab's page. A page of the web that came to be on
    /// screen, whoever asked for it (the address field, a link, Forward), is what the tab shows
    /// and what the field says; the engine's blank page, which Back goes to from the first page,
    /// is where the window's own new tab page stands. Answers the address of a page of the web
    /// that came to be on screen, for what is remembered of the tabs.
    pub fn adopt(&mut self, page: PageState) -> Option<String> {
        let mut remembered = None;
        if page.url != self.page.url &&
            let Some(url) = &page.url
        {
            if url != "about:blank" {
                self.content = Content::Web;
                self.report = None;
                self.address = address::shown_address(url);
                self.address_edited = false;
                self.notice = None;
                remembered = Some(url.clone());
            } else if self.content == Content::Web &&
                self.page
                    .url
                    .as_deref()
                    .is_some_and(|before| before != "about:blank")
            {
                self.content = Content::Start(StartPage::NewTab);
                self.address.clear();
                self.address_edited = false;
                self.notice = None;
            }
        }
        self.page = page;
        remembered
    }

    /// What the tab shows after an address that was typed gave no page: the load was stopped, or
    /// the answer was a file (rule DL1 of
    /// `docs/design/ux/downloads.md`). The tab is still on the page it was on, so the field says
    /// that page's address again, unless the person has typed in it since. A tab that was on
    /// the engine's blank page goes back to the window's new tab page.
    pub fn after_no_page(&mut self) {
        if self.address_edited || self.content != Content::Web {
            return;
        }
        match self.page.url.as_deref() {
            None | Some("about:blank") => {
                self.content = Content::Start(StartPage::NewTab);
                self.address.clear();
                self.notice = None;
            },
            Some(_) => self.restore_address(),
        }
    }

    /// What the tab's page gives the history now, once (rule HI1): a visit when a page of the web
    /// finished loading and is not the one the tab was on (a reload is not a visit), and the
    /// title of that page when it is set later. Nothing for the window's own pages, for a page
    /// that failed or crashed, or for the engine's blank page. The engine says that a load failed
    /// only after it has said that the load is complete (`PageState::failure`), so a page that
    /// may still turn out to be a failure is held back until that is known: a failed load is
    /// never a visit.
    pub fn take_visited(&mut self) -> Option<Visited> {
        if self.content != Content::Web ||
            self.page.failure.is_some() ||
            self.page.crashed.is_some() ||
            self.page.reading_failure
        {
            return None;
        }
        let url = self.page.url.clone().filter(|url| url != "about:blank")?;
        if !self.page.loaded {
            return None;
        }
        if self.page.loads > self.recorded.loads {
            self.recorded.loads = self.page.loads;
            let reload = self.recorded.url.as_deref() == Some(url.as_str());
            self.recorded.url = Some(url.clone());
            // A reload is no visit, so it gives no further icon.
            self.recorded.icon_taken &= reload;
            self.recorded.title.clone_from(&self.page.title);
            return (!reload).then(|| Visited::Visit {
                url,
                title: self.page.title.clone(),
            });
        }
        let title = self
            .page
            .title
            .clone()
            .filter(|title| !title.trim().is_empty())?;
        if self.recorded.url.as_deref() == Some(url.as_str()) &&
            self.recorded.title.as_deref() != Some(title.as_str())
        {
            self.recorded.title = Some(title.clone());
            return Some(Visited::Retitled { url, title });
        }
        None
    }

    /// The icon of the page of the last visit, once for that visit, with the address: the first
    /// that the page shows, which may be after it was counted as visited. A page can change its
    /// icon as often as it likes, and what is taken here is written to the disk.
    pub fn take_icon(&mut self) -> Option<(String, crate::site_icon::SiteIcon)> {
        let url = self.recorded.url.as_ref()?;
        if self.recorded.icon_taken ||
            self.content != Content::Web ||
            self.page.url.as_ref() != Some(url)
        {
            return None;
        }
        let icon = self.page.icon.clone()?;
        self.recorded.icon_taken = true;
        Some((url.clone(), icon))
    }

    /// Puts the page's own address back in the field.
    pub fn restore_address(&mut self) {
        self.address = match self.content {
            Content::Web => address::shown_address(self.page.url.as_deref().unwrap_or_default()),
            // The engine's own blank page is not an address a person typed or was given.
            Content::Start(_) => String::new(),
            Content::Report => REPORT_ADDRESS.to_string(),
            // Rule EL9: the address field shows `about:settings` for every category.
            Content::Settings => crate::strings::settings::ADDRESS.to_string(),
            Content::Downloads => crate::strings::downloads::ADDRESS.to_string(),
            Content::Bookmarks => crate::strings::bookmarks::ADDRESS.to_string(),
            Content::History => crate::strings::history::ADDRESS.to_string(),
        };
        self.address_edited = false;
        self.notice = None;
    }
}

/// How many closed tabs are kept to be opened again (rule TB8).
pub const CLOSED_KEPT: usize = 10;

/// A tab that was closed, as much of it as can be opened again (rule TB8): its address, and the
/// place it had in the row. The page's history, how far it was scrolled and what was typed in it
/// are not kept.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Closed {
    pub content: Content,
    pub address: String,
    /// The page's own name, or the address where it gave none.
    pub title: String,
    pub place: usize,
    /// The group it was in (rule GR10).
    pub group: Option<GroupId>,
}

/// The tabs of a window, in the order of the row. There is always at least one, and one is
/// active.
#[derive(Clone, Debug)]
pub struct Tabs {
    list: Vec<Tab>,
    active: usize,
    /// The number that the next tab is given: a number is never given twice in a window.
    next_id: TabId,
    /// The tabs that were closed, the last one last. They live in memory and are not written
    /// anywhere (rule TB8).
    closed: Vec<Closed>,
    /// How many times another tab was put in front.
    switches: u64,
    /// The groups of the tabs (`group.rs`).
    groups: Vec<Group>,
    /// The number that the next group is given.
    next_group: GroupId,
}

impl Default for Tabs {
    fn default() -> Self {
        Tabs {
            list: vec![Tab::default()],
            active: 0,
            next_id: 1,
            closed: Vec::new(),
            switches: 0,
            groups: Vec::new(),
            next_group: 1,
        }
    }
}

impl Tabs {
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Always false: there is always a tab.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn active(&self) -> &Tab {
        self.list
            .get(self.active)
            .expect("the list always has its active tab")
    }

    /// The number of the active tab in the list, counted from 0.
    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active_mut(&mut self) -> &mut Tab {
        self.list
            .get_mut(self.active)
            .expect("the list always has its active tab")
    }

    pub fn iter(&self) -> impl Iterator<Item = &Tab> {
        self.list.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        self.list.iter_mut()
    }

    pub fn get(&self, index: usize) -> Option<&Tab> {
        self.list.get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut Tab> {
        self.list.get_mut(index)
    }

    /// Puts a tab after the last, in no group, gives it its number, and returns its place. It is
    /// not made active: [`Tabs::select`] does that.
    pub fn open(&mut self, mut tab: Tab) -> usize {
        tab.id = self.next_id;
        tab.group = None;
        // A number that came with the tab is another window's.
        tab.opener = None;
        self.next_id += 1;
        self.list.push(tab);
        self.list.len() - 1
    }

    /// Puts a tab that the page in the tab `opener` asked for right after it and in its group
    /// (rule NT1 of `docs/design/ux/new-tabs.md`), after the last if the opener is gone, and
    /// returns its place. It is not made active.
    pub fn open_after(&mut self, opener: TabId, tab: Tab) -> usize {
        let at = self.place_of(opener);
        let group = at.and_then(|at| self.list[at].group);
        let last = self.open(tab);
        let to = at.map_or(last, |at| at + 1);
        self.shift(last, to);
        self.list[to].group = group;
        self.list[to].opener = at.map(|_| opener);
        self.list[to].by_page = true;
        to
    }

    /// Makes the tab in this place the active one, and opens its group if it is folded (rule
    /// GR9). False if there is none.
    pub fn select(&mut self, index: usize) -> bool {
        if index >= self.list.len() {
            return false;
        }
        self.switches += 1;
        if let Some(left) = self.list.get_mut(self.active) {
            left.used = self.switches;
        }
        self.active = index;
        self.open_shown_group();
        true
    }

    /// Where the tab with this number is now.
    pub fn place_of(&self, id: TabId) -> Option<usize> {
        self.list.iter().position(|tab| tab.id == id)
    }

    /// The place to go to from the active tab to the next (`by` is 1) or the previous (`by` is
    /// -1) tab in sight, coming round from the last to the first and from the first to the last.
    pub fn neighbour(&self, by: isize) -> usize {
        let seen = self.in_sight();
        let Some(at) = seen.iter().position(|index| *index == self.active) else {
            return self.active;
        };
        seen[(at as isize + by).rem_euclid(seen.len() as isize) as usize]
    }

    /// The place that a command by number goes to: from 1 to 8 the tab in that place among those
    /// in sight, if there is one (a number with no tab does nothing, as in both browsers). `None`
    /// is the last tab in sight.
    pub fn place_by_number(&self, number: Option<u8>) -> Option<usize> {
        let seen = self.in_sight();
        match number {
            None => seen.last().copied(),
            Some(number) => usize::from(number)
                .checked_sub(1)
                .and_then(|at| seen.get(at).copied()),
        }
    }

    /// Takes the tab in this place out of the list, and keeps what can be opened again (rule
    /// TB8). The tab that was active stays active, or, if it is this one, the one that was to
    /// its right is (or, the last, the one to its left): rule TB5. A tab in sight goes before
    /// one in a folded group, which opens only when no tab is in sight (rule GR9). The last tab is never
    /// closed here: the window closes with it, and that is not this list's to do. It answers
    /// the tab, or `None` if there was no such tab or it was the last.
    pub fn close(&mut self, index: usize) -> Option<Tab> {
        let tab = self.take(index)?;
        if let Some(address) = tab.closed_address() {
            self.closed.push(Closed {
                content: tab.content,
                // The name of the tab, which never holds a password of the address.
                title: tab.label(crate::strings::NO_TITLE),
                address,
                place: index,
                group: tab.group,
            });
            if self.closed.len() > CLOSED_KEPT {
                self.closed.remove(0);
            }
        }
        Some(tab)
    }

    /// [`Tabs::close`] for a tab that goes to another window: it is not kept to be opened again.
    pub fn take(&mut self, index: usize) -> Option<Tab> {
        if self.list.len() < 2 || index >= self.list.len() {
            return None;
        }
        let tab = self.list.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        if index == self.active {
            let seen = self.in_sight();
            self.active = seen
                .iter()
                .find(|at| **at >= index)
                .or(seen.last())
                .copied()
                .unwrap_or_else(|| index.min(self.list.len() - 1));
        }
        self.drop_empty_groups();
        self.open_shown_group();
        Some(tab)
    }

    /// The tab that was closed last, no longer kept (rule TB8).
    pub fn take_closed(&mut self) -> Option<Closed> {
        self.closed.pop()
    }

    /// Up to `most` pages of the web that were closed, the last one first: what the new tab
    /// page offers.
    pub fn closed_pages(&self, most: usize) -> impl Iterator<Item = &Closed> {
        self.closed
            .iter()
            .rev()
            .filter(|closed| closed.content == Content::Web)
            .take(most)
    }

    /// The page with this number in [`Tabs::closed_pages`], no longer kept.
    pub fn take_closed_page(&mut self, number: usize) -> Option<Closed> {
        let at = self
            .closed
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, closed)| closed.content == Content::Web)
            .nth(number)?
            .0;
        Some(self.closed.remove(at))
    }

    /// Forgets the closed tabs whose address is `gone`: their pages were taken out of the history
    /// (rule CL2 of `docs/design/ux/history.md`), and they are not opened again.
    pub fn forget_closed(&mut self, gone: impl Fn(&str) -> bool) {
        self.closed.retain(|closed| !gone(&closed.address));
    }

    /// How many closed tabs can be opened again.
    pub fn closed_count(&self) -> usize {
        self.closed.len()
    }

    /// Moves the tab in a place to another place, and the active tab stays the same tab. The tab
    /// joins or leaves a group by where it is put (rule GR6). Says whether anything moved.
    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        if !self.shift(from, to) {
            return false;
        }
        self.list[to].group = self.group_where_put(to);
        self.drop_empty_groups();
        self.open_shown_group();
        true
    }

    /// Moves a tab in the list and nothing else: its group is the caller's to see to.
    fn shift(&mut self, from: usize, to: usize) -> bool {
        if from >= self.list.len() || to >= self.list.len() || from == to {
            return false;
        }
        let tab = self.list.remove(from);
        self.list.insert(to, tab);
        self.active = if self.active == from {
            to
        } else if from < self.active && self.active <= to {
            self.active - 1
        } else if to <= self.active && self.active < from {
            self.active + 1
        } else {
            self.active
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::{LoadFailure, LoadFailureKind};

    #[test]
    fn a_page_of_the_window_in_front_leaves_the_document_behind_it_the_new_tab_page_does_not() {
        // Rules PQ9 and PA4 with LQ3 of `docs/design/location.md`: what a page was allowed "this
        // time" goes on while Settings (and the like) stands in front of it.
        for content in [
            Content::Settings,
            Content::Report,
            Content::Downloads,
            Content::Bookmarks,
            Content::History,
        ] {
            assert!(content.leaves_the_page_behind(), "{content:?}");
        }
        assert!(!Content::Web.leaves_the_page_behind());
        assert!(!Content::Start(StartPage::NewTab).leaves_the_page_behind());
    }

    #[test]
    fn each_page_of_the_window_has_its_own_icon() {
        for (content, icon) in [
            (Content::Start(StartPage::NewTab), Icon::NewTab),
            (Content::Start(StartPage::Welcome), Icon::Page),
            (Content::Settings, Icon::Settings),
            (Content::Bookmarks, Icon::Bookmarks),
            (Content::History, Icon::History),
            (Content::Downloads, Icon::Downloads),
            (Content::Report, Icon::Page),
            (Content::Web, Icon::Page),
        ] {
            let tab = Tab {
                content,
                ..Tab::default()
            };
            assert_eq!(tab.own_icon(), icon, "{content:?}");
        }
    }

    #[test]
    fn a_sites_icon_stands_only_on_a_page_of_the_web_that_loaded() {
        let icon = crate::site_icon::SiteIcon::new(1, 1, &[1, 2, 3, 4]);
        let mut tab = Tab {
            content: Content::Web,
            ..Tab::default()
        };
        assert!(tab.site_icon().is_none());
        tab.page.icon = icon.clone();
        assert_eq!(tab.site_icon(), icon.as_ref());
        // A page of the window stands in front of it: its own icon.
        tab.content = Content::Settings;
        assert!(tab.site_icon().is_none());
        // A page that failed or crashed has the mark of that.
        tab.content = Content::Web;
        tab.page.crashed = Some("gone".to_string());
        assert!(tab.site_icon().is_none());
        assert_eq!(tab.own_icon(), Icon::Failed);
        // The same for a page that failed to load and did not crash.
        tab.page.crashed = None;
        tab.page.failure = Some(LoadFailure {
            kind: LoadFailureKind::Error,
            reason: String::new(),
            address: "https://example.org/".to_string(),
        });
        assert!(tab.site_icon().is_none());
        assert_eq!(tab.own_icon(), Icon::Failed);
    }

    #[test]
    fn there_is_one_active_tab_from_the_start() {
        let mut tabs = Tabs::default();
        assert_eq!(tabs.len(), 1);
        assert!(!tabs.is_empty());
        tabs.active_mut().address = "https://example.org/".to_string();
        assert_eq!(tabs.active().address, "https://example.org/");
        assert_eq!(tabs.active_index(), 0);
    }

    #[test]
    fn the_label_is_the_title_or_a_name() {
        let mut tab = Tab {
            content: Content::Web,
            ..Tab::default()
        };
        assert_eq!(tab.label("New tab"), "New tab");
        tab.page.title = Some("Page one".to_string());
        assert_eq!(tab.label("New tab"), "Page one");
    }

    #[test]
    fn a_refused_address_is_said_at_the_field_until_another_notice_comes() {
        use crate::address::AddressError;
        let mut tab = Tab::default();
        assert!(!tab.notice_is_refusal());
        tab.refuse_address(&AddressError::NotAnAddress);
        assert_eq!(tab.notice.as_deref(), Some(crate::strings::NOT_AN_ADDRESS));
        assert!(tab.notice_is_refusal());
        // A notice that something else put after it is not the refusal: it stays at the corner.
        tab.notice = Some(crate::strings::LIST_COPIED.to_owned());
        assert!(!tab.notice_is_refusal());
        // Escape takes the message away with the text.
        tab.refuse_address(&AddressError::NotAnAddress);
        tab.restore_address();
        assert!(!tab.notice_is_refusal());
    }

    #[test]
    fn a_tab_starts_on_the_new_tab_page() {
        let tab = Tab::default();
        assert_eq!(tab.content, Content::Start(StartPage::NewTab));
        assert_eq!(tab.label("New tab"), "New tab");
        assert!(tab.address.is_empty());
    }

    #[test]
    fn a_start_page_keeps_its_own_label_whatever_the_engine_says() {
        let mut tab = Tab {
            content: Content::Start(StartPage::Welcome),
            ..Tab::default()
        };
        tab.page.title = Some("about:blank".to_string());
        assert_eq!(tab.label("New tab"), crate::strings::WELCOME_TAB);
    }

    #[test]
    fn restoring_puts_the_pages_address_back() {
        let mut tab = Tab {
            content: Content::Web,
            ..Tab::default()
        };
        tab.page.url = Some("https://example.org/".to_string());
        tab.address = "exam".to_string();
        tab.address_edited = true;
        tab.notice = Some("old".to_string());
        tab.restore_address();
        assert_eq!(tab.address, "https://example.org/");
        assert!(!tab.address_edited);
        assert!(tab.notice.is_none());
    }

    /// A link can carry a user name and a password: the field keeps neither (rule D3).
    #[test]
    fn a_page_with_a_user_name_is_kept_without_it() {
        let mut tab = Tab::default();
        tab.adopt(loaded("https://ana:secret@example.org/a", "A", 1));
        assert_eq!(tab.address, "https://example.org/a");
        tab.address = "typed".to_string();
        tab.restore_address();
        assert_eq!(tab.address, "https://example.org/a");
    }

    #[test]
    fn a_typed_address_that_was_a_file_leaves_the_tab_on_its_page() {
        let mut tab = Tab {
            content: Content::Web,
            ..Tab::default()
        };
        tab.page.url = Some("https://example.org/".to_string());
        // What `submit_address` leaves: the file's address, not edited since.
        tab.address = "https://example.org/a.zip".to_string();
        tab.after_no_page();
        assert_eq!(tab.address, "https://example.org/");
        assert_eq!(tab.content, Content::Web);
        // The person typed again: what they typed stays.
        tab.address = "exam".to_string();
        tab.address_edited = true;
        tab.after_no_page();
        assert_eq!(tab.address, "exam");
        // From the new tab page, the tab goes back to it.
        let mut blank = Tab {
            content: Content::Web,
            address: "https://example.org/a.zip".to_string(),
            ..Tab::default()
        };
        blank.page.url = Some("about:blank".to_string());
        blank.after_no_page();
        assert_eq!(blank.content, Content::Start(StartPage::NewTab));
        assert!(blank.address.is_empty());
        // A page of the window is left as it is.
        let mut settings = Tab {
            content: Content::Settings,
            address: "about:settings".to_string(),
            ..Tab::default()
        };
        settings.after_no_page();
        assert_eq!(settings.content, Content::Settings);
        assert_eq!(settings.address, "about:settings");
    }

    #[test]
    fn restoring_on_a_start_page_empties_the_field() {
        let mut tab = Tab::default();
        tab.page.url = Some("about:blank".to_string());
        tab.address = "exam".to_string();
        tab.address_edited = true;
        tab.restore_address();
        assert_eq!(tab.address, "");
    }

    /// Three tabs on three pages, named by their addresses.
    fn three() -> Tabs {
        let mut tabs = Tabs::default();
        for (index, address) in [
            "https://one.example/",
            "https://two.example/",
            "https://three.example/",
        ]
        .into_iter()
        .enumerate()
        {
            if index > 0 {
                tabs.open(Tab::default());
            }
            let tab = tabs.get_mut(index).expect("the tab");
            tab.content = Content::Web;
            tab.address = address.to_string();
            tab.page.url = Some(address.to_string());
        }
        tabs
    }

    fn addresses(tabs: &Tabs) -> Vec<String> {
        tabs.iter().map(|tab| tab.address.clone()).collect()
    }

    #[test]
    fn a_tab_has_a_number_that_is_not_given_twice() {
        let mut tabs = three();
        let before: Vec<TabId> = tabs.iter().map(|tab| tab.id).collect();
        assert_eq!(before.len(), 3);
        assert!(before[1] != before[2]);
        // Closing and opening again does not give the number of a closed tab to a new one.
        let closed = tabs.close(1).expect("closed").id;
        let opened = tabs.open(Tab::default());
        assert!(tabs.iter().all(|tab| tab.id != closed));
        assert_eq!(
            tabs.place_of(tabs.get(opened).expect("tab").id),
            Some(opened)
        );
    }

    #[test]
    fn closing_the_active_tab_shows_the_one_to_its_right_or_else_the_left() {
        // Rule TB5.
        let mut tabs = three();
        tabs.select(1);
        tabs.close(1);
        assert_eq!(
            addresses(&tabs),
            ["https://one.example/", "https://three.example/"]
        );
        assert_eq!(tabs.active().address, "https://three.example/");
        tabs.close(1);
        assert_eq!(tabs.active().address, "https://one.example/");
    }

    #[test]
    fn closing_another_tab_keeps_the_active_one() {
        let mut tabs = three();
        tabs.select(2);
        tabs.close(0);
        assert_eq!(tabs.active().address, "https://three.example/");
        assert_eq!(tabs.active_index(), 1);
        tabs.select(0);
        tabs.close(1);
        assert_eq!(tabs.active().address, "https://two.example/");
    }

    #[test]
    fn the_last_tab_is_not_closed_here() {
        let mut tabs = Tabs::default();
        assert!(tabs.close(0).is_none());
        assert_eq!(tabs.len(), 1);
        assert!(tabs.close(5).is_none());
    }

    #[test]
    fn a_closed_page_of_the_web_is_kept_with_its_place_and_opens_again_once() {
        // Rule TB8.
        let mut tabs = three();
        tabs.close(1);
        tabs.close(0);
        assert_eq!(tabs.closed_count(), 2);
        let last = tabs.take_closed().expect("the last closed");
        assert_eq!(last.address, "https://one.example/");
        assert_eq!(last.place, 0);
        let before = tabs.take_closed().expect("the one before");
        assert_eq!(before.address, "https://two.example/");
        assert_eq!(before.place, 1);
        assert!(tabs.take_closed().is_none());
    }

    #[test]
    fn the_new_tab_page_and_the_report_are_not_kept() {
        let mut tabs = three();
        tabs.open(Tab::default());
        let report = tabs.open(Tab {
            content: Content::Report,
            ..Tab::default()
        });
        tabs.close(report);
        tabs.close(3);
        assert_eq!(tabs.closed_count(), 0);
        // The page of settings is.
        let settings = tabs.open(Tab {
            content: Content::Settings,
            ..Tab::default()
        });
        tabs.close(settings);
        assert_eq!(
            tabs.take_closed().map(|closed| closed.address),
            Some("about:settings".to_string())
        );
    }

    #[test]
    fn the_new_tab_page_offers_closed_pages_of_the_web_and_takes_the_one_that_is_asked_for() {
        let mut tabs = three();
        let settings = tabs.open(Tab {
            content: Content::Settings,
            ..Tab::default()
        });
        tabs.close(settings);
        tabs.close(1);
        tabs.close(0);
        let names = |tabs: &Tabs, most| {
            tabs.closed_pages(most)
                .map(|closed| closed.address.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&tabs, 3),
            ["https://one.example/", "https://two.example/"]
        );
        assert_eq!(names(&tabs, 1), ["https://one.example/"]);
        assert!(tabs.take_closed_page(2).is_none());
        let second = tabs.take_closed_page(1).expect("the second");
        assert_eq!(second.address, "https://two.example/");
        assert_eq!(names(&tabs, 3), ["https://one.example/"]);
        // The page of settings is still kept for the keys that open a closed tab.
        assert_eq!(tabs.closed_count(), 2);
    }

    #[test]
    fn the_name_of_a_closed_page_never_holds_a_password() {
        let mut tabs = Tabs::default();
        let index = tabs.open(Tab {
            content: Content::Web,
            address: "https://ana:secret@example.org/a".to_owned(),
            unloaded: Some("https://ana:secret@example.org/a".to_owned()),
            ..Tab::default()
        });
        tabs.close(index);
        let closed = tabs.closed_pages(3).next().expect("kept");
        assert_eq!(closed.title, "example.org/a");
    }

    #[test]
    fn closed_tabs_are_forgotten_by_their_address_and_open_tabs_stay() {
        let mut tabs = Tabs::default();
        for address in [
            "https://a.test/",
            "https://b.test/",
            "https://c.test/",
            "https://a.test/",
        ] {
            tabs.open(Tab {
                content: Content::Web,
                address: address.to_owned(),
                ..Tab::default()
            });
        }
        // The first tab of the window stays; the next three are closed.
        for _ in 0..3 {
            tabs.close(1).expect("closed");
        }
        tabs.forget_closed(|address| address == "https://b.test/");
        assert_eq!(tabs.closed_count(), 2);
        assert_eq!(tabs.len(), 2);
        let left: Vec<String> = std::iter::from_fn(|| tabs.take_closed())
            .map(|closed| closed.address)
            .collect();
        assert_eq!(left, ["https://c.test/", "https://a.test/"]);
    }

    #[test]
    fn a_page_without_a_title_is_called_by_its_address() {
        let mut tab = Tab {
            content: Content::Web,
            address: "https://example.org/docs/report.pdf?page=2".to_owned(),
            ..Tab::default()
        };
        // While it loads, the engine has no address of it yet.
        assert_eq!(tab.label("New tab"), "example.org/report.pdf");
        for title in [None, Some(""), Some("  ")] {
            tab.page.url = Some("https://example.org/supported_browsers".to_owned());
            tab.page.title = title.map(str::to_owned);
            assert_eq!(tab.label("New tab"), "example.org/supported_browsers");
        }
        // A blank page that was asked for.
        tab.address = "about:blank".to_owned();
        tab.page.url = Some("about:blank".to_owned());
        assert_eq!(tab.web_name(), None);
        // What is typed into the field is not the page's.
        tab.page.url = None;
        tab.address_edited = true;
        assert_eq!(tab.label("New tab"), "New tab");
        assert_eq!(tab.web_name(), None);
    }

    #[test]
    fn a_tab_that_is_not_loaded_keeps_and_shows_its_address() {
        // The field leaves out a user name and a password (rule D3); what is loaded, offered
        // and kept is the whole address.
        let mut tab = Tab {
            content: Content::Web,
            address: "https://example.org/a".to_owned(),
            unloaded: Some("https://ana:secret@example.org/a".to_owned()),
            ..Tab::default()
        };
        // The engine's page stands on its blank page until the person goes to the tab.
        tab.adopt(PageState {
            url: Some("about:blank".to_owned()),
            loaded: true,
            loads: 1,
            ..PageState::default()
        });
        assert_eq!(tab.content, Content::Web);
        assert_eq!(tab.label("New tab"), "example.org/a");
        assert_eq!(
            tab.open_address().as_deref(),
            Some("https://ana:secret@example.org/a")
        );
        assert_eq!(
            tab.closed_address().as_deref(),
            Some("https://ana:secret@example.org/a")
        );
        assert_eq!(tab.take_visited(), None);
    }

    #[test]
    fn only_so_many_closed_tabs_are_kept() {
        let mut tabs = three();
        for number in 0..(CLOSED_KEPT + 4) {
            let index = tabs.open(Tab {
                content: Content::Web,
                address: format!("https://{number}.example/"),
                ..Tab::default()
            });
            tabs.close(index);
        }
        assert_eq!(tabs.closed_count(), CLOSED_KEPT);
        // The oldest were let go, and the newest come first.
        let first = tabs.take_closed().expect("closed");
        assert_eq!(
            first.address,
            format!("https://{}.example/", CLOSED_KEPT + 3)
        );
    }

    #[test]
    fn a_tab_moves_and_the_active_tab_stays_the_same_tab() {
        // Rule TB7.
        let mut tabs = three();
        tabs.select(1);
        assert!(tabs.move_tab(1, 0));
        assert_eq!(
            addresses(&tabs),
            [
                "https://two.example/",
                "https://one.example/",
                "https://three.example/"
            ]
        );
        assert_eq!(tabs.active().address, "https://two.example/");
        // Another tab moves past the active one, from either side.
        assert!(tabs.move_tab(2, 0));
        assert_eq!(tabs.active().address, "https://two.example/");
        assert_eq!(tabs.active_index(), 1);
        assert!(tabs.move_tab(0, 2));
        assert_eq!(tabs.active().address, "https://two.example/");
        assert_eq!(tabs.active_index(), 0);
        // Nothing moves to where it is, or from or to a place that is not there.
        assert!(!tabs.move_tab(1, 1));
        assert!(!tabs.move_tab(3, 0));
        assert!(!tabs.move_tab(0, 3));
    }

    #[test]
    fn the_next_and_the_previous_tab_come_round() {
        // Rule TB6.
        let mut tabs = three();
        assert_eq!(tabs.neighbour(1), 1);
        assert_eq!(tabs.neighbour(-1), 2);
        tabs.select(2);
        assert_eq!(tabs.neighbour(1), 0);
        assert_eq!(tabs.neighbour(-1), 1);
        // With one tab the next is that tab.
        assert_eq!(Tabs::default().neighbour(1), 0);
        assert_eq!(Tabs::default().neighbour(-1), 0);
    }

    #[test]
    fn a_number_goes_to_that_tab_if_there_is_one_and_the_last_goes_to_the_last() {
        let tabs = three();
        assert_eq!(tabs.place_by_number(Some(1)), Some(0));
        assert_eq!(tabs.place_by_number(Some(3)), Some(2));
        assert_eq!(tabs.place_by_number(Some(4)), None);
        assert_eq!(tabs.place_by_number(Some(0)), None);
        assert_eq!(tabs.place_by_number(None), Some(2));
    }

    #[test]
    fn a_tab_that_a_page_asked_for_stands_after_it_and_the_shown_tab_stays() {
        let mut tabs = three();
        assert!(tabs.select(2));
        let shown = tabs.active().id;
        let opener = tabs.get(0).expect("the first").id;
        assert_eq!(tabs.open_after(opener, Tab::default()), 1);
        assert_eq!(tabs.active().id, shown);
        let asked = tabs.get(1).expect("the new one");
        assert_eq!((asked.opener, asked.by_page), (Some(opener), true));
        // An opener that is gone: after the last, and no tab is named.
        assert_eq!(tabs.open_after(999, Tab::default()), 4);
        assert_eq!(tabs.get(4).expect("the last").opener, None);
    }

    /// A page of the web as the engine reports it: loaded, the `loads`-th time.
    fn loaded(url: &str, title: &str, loads: u64) -> PageState {
        PageState {
            url: Some(url.to_string()),
            title: Some(title.to_string()),
            loaded: true,
            loads,
            ..PageState::default()
        }
    }

    fn on_the_web() -> Tab {
        Tab {
            content: Content::Web,
            ..Tab::default()
        }
    }

    fn visit_of(url: &str, title: &str) -> Visited {
        Visited::Visit {
            url: url.to_string(),
            title: Some(title.to_string()),
        }
    }

    #[test]
    fn a_page_that_finished_loading_is_one_visit() {
        // Rule HI1.
        let mut tab = on_the_web();
        tab.adopt(loaded("https://one.example/", "One", 1));
        assert_eq!(
            tab.take_visited(),
            Some(visit_of("https://one.example/", "One"))
        );
        // Told once: the same page again gives nothing.
        assert_eq!(tab.take_visited(), None);
        // A page that is still loading is not a visit yet.
        let mut loading = on_the_web();
        let mut page = loaded("https://two.example/", "Two", 0);
        page.loaded = false;
        loading.adopt(page);
        assert_eq!(loading.take_visited(), None);
    }

    #[test]
    fn the_icon_of_a_visit_is_given_once() {
        let icon = |shade| crate::site_icon::SiteIcon::new(1, 1, &[shade; 4]);
        let address = "https://one.example/";
        let mut tab = on_the_web();
        let mut page = loaded(address, "One", 1);
        page.icon = icon(1);
        tab.adopt(page);
        assert_eq!(tab.take_icon(), None, "not visited yet");
        tab.take_visited();
        assert_eq!(
            tab.take_icon().map(|(url, _)| url).as_deref(),
            Some(address)
        );
        // However often the page changes it, and also after a reload.
        for shade in 0..100 {
            tab.page.icon = icon(shade);
            assert_eq!(tab.take_icon(), None);
        }
        tab.adopt(loaded(address, "One", 2));
        tab.take_visited();
        tab.page.icon = icon(2);
        assert_eq!(tab.take_icon(), None, "a reload is no visit");
        // The next visit gives the icon again, and only of the page that was visited.
        tab.adopt(loaded("https://two.example/", "Two", 3));
        tab.take_visited();
        tab.page.url = Some("https://three.example/".to_owned());
        tab.page.icon = icon(3);
        assert_eq!(tab.take_icon(), None, "not the page that was visited");
        tab.page.url = Some("https://two.example/".to_owned());
        assert_eq!(tab.take_icon().map(|(_, new)| new), icon(3));
    }

    #[test]
    fn a_reload_of_the_page_the_tab_is_on_is_not_a_visit() {
        let mut tab = on_the_web();
        tab.adopt(loaded("https://one.example/", "One", 1));
        assert!(tab.take_visited().is_some());
        tab.adopt(loaded("https://one.example/", "One", 2));
        assert_eq!(tab.take_visited(), None);
        // Another page is a visit, and going back to the first is another.
        tab.adopt(loaded("https://two.example/", "Two", 3));
        assert_eq!(
            tab.take_visited(),
            Some(visit_of("https://two.example/", "Two"))
        );
        tab.adopt(loaded("https://one.example/", "One", 4));
        assert_eq!(
            tab.take_visited(),
            Some(visit_of("https://one.example/", "One"))
        );
    }

    #[test]
    fn a_failed_load_is_never_a_visit() {
        // The engine says that the load is complete, and that it failed on a later update.
        let mut tab = on_the_web();
        let mut page = loaded("http://127.0.0.1:1/refused", "Error loading page", 1);
        page.reading_failure = true;
        tab.adopt(page.clone());
        assert_eq!(tab.take_visited(), None);
        page.reading_failure = false;
        page.failure = Some(LoadFailure {
            kind: LoadFailureKind::Error,
            reason: "connection refused".to_string(),
            address: "http://127.0.0.1:1/refused".to_string(),
        });
        tab.adopt(page);
        assert_eq!(tab.take_visited(), None);
        assert_eq!(tab.take_visited(), None);
        // A page that has the engine's title but is not the engine's page is a visit once it
        // has been read.
        let mut like = on_the_web();
        let mut page = loaded("https://one.example/", "Error loading page", 1);
        page.reading_failure = true;
        like.adopt(page.clone());
        assert_eq!(like.take_visited(), None);
        page.reading_failure = false;
        like.adopt(page);
        assert_eq!(
            like.take_visited(),
            Some(visit_of("https://one.example/", "Error loading page"))
        );
    }

    #[test]
    fn a_failure_after_a_page_does_not_make_the_next_load_of_it_a_reload() {
        let mut tab = on_the_web();
        tab.adopt(loaded("https://one.example/", "One", 1));
        assert!(tab.take_visited().is_some());
        let mut failed = loaded("https://two.example/", "Error loading page", 2);
        failed.failure = Some(LoadFailure {
            kind: LoadFailureKind::Certificate,
            reason: "expired".to_string(),
            address: "https://two.example/".to_string(),
        });
        tab.adopt(failed);
        assert_eq!(tab.take_visited(), None);
        // The address works the next time: that is a visit.
        tab.adopt(loaded("https://two.example/", "Two", 3));
        assert_eq!(
            tab.take_visited(),
            Some(visit_of("https://two.example/", "Two"))
        );
    }

    #[test]
    fn a_crashed_page_and_the_blank_page_are_not_visits() {
        let mut crashed = on_the_web();
        let mut page = loaded("https://one.example/", "One", 1);
        page.crashed = Some("gone".to_string());
        crashed.adopt(page);
        assert_eq!(crashed.take_visited(), None);
        let mut blank = on_the_web();
        blank.adopt(loaded("about:blank", "", 1));
        assert_eq!(blank.take_visited(), None);
        // A page of the window's own is none either, whatever the engine holds behind it.
        let mut settings = Tab {
            content: Content::Settings,
            ..Tab::default()
        };
        settings.page = loaded("https://one.example/", "One", 1);
        assert_eq!(settings.take_visited(), None);
    }

    #[test]
    fn a_title_set_after_the_load_retitles_the_visit_and_is_not_a_visit() {
        let mut tab = on_the_web();
        tab.adopt(loaded("https://one.example/", "", 1));
        assert_eq!(
            tab.take_visited(),
            Some(Visited::Visit {
                url: "https://one.example/".to_string(),
                title: Some(String::new()),
            })
        );
        tab.adopt(loaded("https://one.example/", "One", 1));
        assert_eq!(
            tab.take_visited(),
            Some(Visited::Retitled {
                url: "https://one.example/".to_string(),
                title: "One".to_string(),
            })
        );
        // Told once, and a blank title is not one.
        assert_eq!(tab.take_visited(), None);
        tab.adopt(loaded("https://one.example/", "  ", 1));
        assert_eq!(tab.take_visited(), None);
    }
}
