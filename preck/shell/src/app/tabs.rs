// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with its tabs (`docs/design/ux/tabs.md`, rules TB1 to TB11): opening,
//! closing, showing, moving, reopening, what each tab keeps while another is shown, and the tabs
//! of last time.
//!
//! The list of tabs ([`crate::tab::Tabs`]), the engine's pages ([`crate::engine::Engine`]) and the
//! permission questions ([`crate::permission::window::Permissions`]) each have the tabs in the
//! same order, or name them by the same number, and every change here is made to all three. What
//! belongs to the tab that is shown lives in the window's own fields; what belongs to a tab that
//! is behind is in [`Parked`], by the tab's number, and [`App::exchange`] swaps the two when
//! another tab is shown.

use iced::widget::scrollable::AbsoluteOffset;
use servo::LinkLoad;

use super::*;
use crate::engine::NewTab;
use crate::group_row::{self, Hit, Sizes, Strip};
use crate::permission::Kind;
use crate::tab::Closed;
use crate::tab::group::GroupId;
use crate::{data_folder, group_view, private_mark, title_bar};

/// What stands on a tab, given what its page is using now.
fn mark_of(tab: &Tab, in_use: &[Kind]) -> tab_view::Mark {
    tab_view::Mark {
        icon: tab.own_icon(),
        site: tab.site_icon().cloned(),
        camera: in_use.contains(&Kind::Camera),
    }
}

/// Where the pointer is on the row of tabs after a message: it is where it was last moved to,
/// and nowhere once it has left.
pub(super) fn follow_pointer(pointer: &mut Option<f32>, message: &Message) {
    match message {
        Message::TabsMoved(point) => *pointer = Some(point.x),
        Message::TabsLeft => *pointer = None,
        _ => {},
    }
}

/// The room and the sizes of the row of tabs in a window of this width.
fn row_sizes(window_width: f32, own_buttons: bool, mark: f32) -> Sizes {
    let width = window_width - 2.0 * look::GAP;
    // The window's own buttons take their room at the right of the row.
    let taken = if own_buttons {
        title_bar::BUTTONS_ROOM
    } else {
        0.0
    } + mark;
    // The ring of a tab is drawn in the space round it, which is the space between two tabs.
    let pad = look::RING_WIDTH;
    // The button that opens a tab, with its own room for the ring.
    let button = look::NEW_TAB_TARGET + 2.0 * pad;
    Sizes {
        room: (width - button - taken).max(0.0),
        pad,
        inside: look::GROUP_PAD,
        least: look::TAB_MIN_WIDTH,
        most: look::TAB_MAX_WIDTH,
    }
}

impl App {
    /// The room that the mark of a private window takes at the left of the row.
    pub(super) fn mark_room(&self) -> f32 {
        if self.kind.is_private() {
            private_mark::width() + look::GAP
        } else {
            0.0
        }
    }

    /// The labels of the groups of tabs.
    pub(super) fn group_labels(&self) -> Vec<group_view::Label> {
        let mut labels: Vec<group_view::Label> = Vec::new();
        for id in self.tabs.iter().filter_map(|tab| tab.group) {
            if labels.iter().all(|label| label.group != id) &&
                let Some(group) = self.tabs.group(id)
            {
                labels.push(group_view::Label::new(group, self.tabs.tabs_of(id).len()));
            }
        }
        labels
    }

    /// Where everything in the row of tabs is (`group_row.rs`).
    pub(super) fn tab_strip(&self, labels: &[group_view::Label]) -> Strip {
        let entries = group_row::entries(self.tabs.iter().map(|tab| tab.group), |id| {
            labels
                .iter()
                .find(|label| label.group == id)
                .map(|label| (label.width, label.folded))
        });
        let sizes = row_sizes(self.window_width, self.chrome.is_some(), self.mark_room());
        Strip::new(&entries, sizes)
    }

    /// The row as it is now.
    pub(super) fn strip_now(&self) -> Strip {
        self.tab_strip(&self.group_labels())
    }

    /// What the pointer is on in the row.
    pub(super) fn pointed_at(&self) -> Option<Hit> {
        self.strip_now().hit(self.tabs_pointer?, self.tab_scroll)
    }

    /// What stands on each tab beside its words.
    pub(super) fn tab_marks(&self) -> Vec<tab_view::Mark> {
        self.tabs
            .iter()
            .map(|tab| mark_of(tab, &self.permissions.in_use(tab.id)))
            .collect()
    }

    /// The groups of tabs, for the accessibility tree and the keyboard.
    pub(super) fn group_facts(&self) -> Vec<access::GroupFact> {
        let mut facts: Vec<access::GroupFact> = Vec::new();
        for (first, tab) in self.tabs.iter().enumerate() {
            let Some(group) = tab.group.and_then(|id| self.tabs.group(id)) else {
                continue;
            };
            if facts.last().is_none_or(|fact| fact.id != group.id) {
                facts.push(access::GroupFact {
                    id: group.id,
                    name: group.label().to_owned(),
                    folded: group.folded,
                    first,
                    count: self.tabs.tabs_of(group.id).len(),
                });
            }
        }
        facts
    }

    /// The tab that the pointer is on.
    pub(super) fn pointed_tab(&self) -> Option<usize> {
        match self.pointed_at()? {
            Hit::Tab(index) => Some(index),
            Hit::Label(_) => None,
        }
    }

    /// The words of a tab: its title, and what its page is using, if it is using something (rule
    /// TB10).
    pub(super) fn tab_name(&self, tab: &Tab) -> String {
        let label = tab.label(strings::NO_TITLE);
        let in_use = self.permissions.in_use(tab.id);
        if in_use.is_empty() {
            return label;
        }
        let kinds: Vec<String> = in_use
            .iter()
            .map(|kind| kind.what().to_lowercase())
            .collect();
        let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
        strings::permission::tab_in_use(&label, &kinds)
    }

    /// Takes what belongs to the tab that is shown out of the window's fields and puts `other` in
    /// their place; answers what was taken out.
    pub(super) fn exchange(&mut self, other: Parked) -> Parked {
        Parked {
            site: self.site.swap_page(other.site),
            notice: self.notice.swap_page(other.notice),
            notice_shown: std::mem::replace(&mut self.notice_shown, other.notice_shown),
            load: std::mem::replace(&mut self.load, other.load),
            load_began_at: std::mem::replace(&mut self.load_began_at, other.load_began_at),
            loaded_at: std::mem::replace(&mut self.loaded_at, other.loaded_at),
            panel_closed_by_page: std::mem::replace(
                &mut self.panel_closed_by_page,
                other.panel_closed_by_page,
            ),
            held: std::mem::replace(&mut self.held, other.held),
            new_document: std::mem::replace(&mut self.new_document, other.new_document),
            question_from: std::mem::replace(&mut self.question_from, other.question_from),
        }
    }

    /// Where the keyboard goes when a tab has just been shown: if it was in the row, it stays
    /// there, on the tab that is shown; otherwise it is where a new page of that kind puts it.
    fn focus_after_showing(&self) -> Focus {
        if let Some(in_row) = self.focus.after_showing(self.tabs.active_index()) {
            return in_row;
        }
        match self.tabs.active().content {
            Content::Start(StartPage::NewTab) => Focus::Address,
            Content::Report => Focus::Stop(0),
            Content::Start(_) if self.page_stops().is_empty() => Focus::Page,
            Content::Start(_) => Focus::Stop(0),
            Content::Downloads => Focus::Page,
            Content::Web | Content::Settings | Content::Bookmarks | Content::History => Focus::Page,
        }
    }

    /// What has to be looked at again when another tab is on screen.
    pub(super) fn tab_shown(&mut self) -> Task<Message> {
        // The person has gone to a tab that was not loaded: it is loaded now (issue #1032).
        if let Some(address) = self.tabs.active_mut().unloaded.take() &&
            let Ok(url) = parse_address(&address) &&
            let Some(engine) = &self.engine
        {
            engine.load(url);
        }
        self.refresh_report_text();
        self.refresh_settings();
        self.refresh_bookmarks();
        self.close_panel_of_field();
        self.hand.release();
        // An assistive tool that has asked for the page's tree is given the tree of this page.
        if self.access.page_tree.is_some() &&
            let Some(engine) = &self.engine
        {
            self.access.page_tree = engine.start_page_tree();
            self.access.page_sent = false;
            // The node that the new tree hangs from is handed over before anything of the tree.
            self.publish_tree(false);
        }
        let focus = self.focus_after_showing();
        let scroll = self.reveal_active();
        Task::batch([self.set_focus(focus), scroll])
    }

    /// Scrolls the row, if it has to be, so that the tab that is shown is in sight.
    pub(super) fn reveal_active(&mut self) -> Task<Message> {
        self.reveal_in_row(Hit::Tab(self.tabs.active_index()))
    }

    /// Scrolls the row, if it has to be, so that a tab or a label is in sight.
    pub(super) fn reveal_in_row(&mut self, hit: Hit) -> Task<Message> {
        let wanted = self.strip_now().reveal(hit, self.tab_scroll);
        if (wanted - self.tab_scroll).abs() < 0.5 {
            return Task::none();
        }
        self.tab_scroll = wanted;
        operation::scroll_to(
            tab_view::scroll_id(),
            AbsoluteOffset {
                x: Some(wanted),
                y: None,
            },
        )
    }

    /// Folds or opens a group, as a press on its label does (rules GR8 and GR9).
    pub(super) fn toggle_group(&mut self, id: GroupId) -> Task<Message> {
        let Some(name) = self.tabs.group(id).map(|group| group.label().to_owned()) else {
            return Task::none();
        };
        let show = match self.tabs.toggle_folded(id) {
            Ok(show) => show,
            Err(_) => {
                self.tabs_said = Some(strings::GROUP_CANNOT_FOLD.to_owned());
                return Task::none();
            },
        };
        let before = self.focus;
        let shown = show.map_or_else(Task::none, |index| self.show_tab(index));
        let folded = self.tabs.group(id).is_some_and(|group| group.folded);
        self.tabs_said = Some(strings::group_folded(&name, folded));
        let kept = before.after_folding(id, self.focus);
        if kept != self.focus {
            return shown.chain(self.set_focus(kept));
        }
        shown.chain(self.reveal_in_row(Hit::Label(id)))
    }

    /// Shows the tab in this place (rule TB6). What the tab that was shown kept for itself goes
    /// to [`Parked`], and what this one kept comes back.
    pub(super) fn show_tab(&mut self, index: usize) -> Task<Message> {
        if index == self.tabs.active_index() || index >= self.tabs.len() {
            return Task::none();
        }
        let (Some(left), Some(coming)) = (
            self.tabs.get(self.tabs.active_index()).map(|tab| tab.id),
            self.tabs.get(index).map(|tab| tab.id),
        ) else {
            return Task::none();
        };
        // A proxy server that was typed is taken before its page is left.
        self.take_settings_draft();
        self.leave_row_menus();
        let incoming = self.parked.remove(&coming).unwrap_or_default();
        let outgoing = self.exchange(incoming);
        self.parked.insert(left, outgoing);
        self.tabs.select(index);
        if let Some(engine) = &mut self.engine {
            engine.select_tab(index);
        }
        self.permissions.select_tab(coming);
        self.tab_shown()
    }

    /// Opens a tab after the last, and shows it if `show` (rule TB4). `web` is the address that it
    /// loads; without one it shows the new tab page.
    pub(super) fn open_tab(&mut self, web: Option<Url>, show: bool) -> Task<Message> {
        self.add_tab(web, None, show)
    }

    /// Opens a tab behind for the link `url` of a page, which the request says.
    pub(super) fn open_link_tab(&mut self, url: Url, link: LinkLoad) -> Task<Message> {
        self.add_tab(Some(url), Some(link), false)
    }

    fn add_tab(&mut self, web: Option<Url>, link: Option<LinkLoad>, show: bool) -> Task<Message> {
        let Some(engine) = &mut self.engine else {
            return Task::none();
        };
        let mut tab = Tab::default();
        let load = match &web {
            Some(url) => {
                tab = web_tab(url);
                url.clone()
            },
            None => {
                let opened = start_page::open(StartPage::NewTab);
                tab.content = Content::Start(StartPage::NewTab);
                tab.address = opened.address;
                opened
                    .load
                    .unwrap_or_else(|| Url::parse("about:blank").expect("a fixed address"))
            },
        };
        match link {
            Some(link) => engine.open_link_tab(load, link),
            None => engine.open_tab(load),
        };
        let place = self.tabs.open(tab);
        if let Some(id) = self.tabs.get(place).map(|tab| tab.id) {
            self.permissions.open_tab(id);
        }
        if show {
            self.show_tab(place)
        } else {
            Task::none()
        }
    }

    /// Opens what second starts of the program handed over (rule DF5): each in a new tab, and
    /// the window asks to be in front.
    pub(super) fn take_second_starts(&mut self) -> Task<Message> {
        if !self.options.takes_second_starts {
            return Task::none();
        }
        let Some(folder) = self.options.profile.clone() else {
            return Task::none();
        };
        // What comes from outside never opens in a private window (rule WN10): it is another
        // program's, or another start's, and the person did not ask for it there. An ordinary
        // window takes it, and one is opened if there is none.
        if self.kind.is_private() {
            if self.program.ordinary_windows() == 0 && data_folder::has_requests(&folder) {
                self.wants_window = Some(WindowKind::Ordinary);
            }
            return Task::none();
        }
        if self.engine.is_none() {
            return Task::none();
        }
        self.open_handed_over(&folder)
    }

    /// An ordinary window's part of [`App::take_second_starts`]: a tab for each request.
    pub(super) fn open_handed_over(&mut self, folder: &Path) -> Task<Message> {
        let addresses = data_folder::take_requests(folder);
        if addresses.is_empty() {
            return Task::none();
        }
        let mut tasks = Vec::new();
        for address in addresses {
            tasks.push(self.open_in_front(address));
        }
        tasks.push(
            self.window_task(|id| {
                Task::batch([window::minimize(id, false), window::gain_focus(id)])
            }),
        );
        Task::batch(tasks)
    }

    /// Opens a tab in front on an address that was given from outside the window; with an empty
    /// one, the new tab page with the cursor in the address field.
    pub(super) fn open_in_front(&mut self, address: String) -> Task<Message> {
        let opened = self.open_tab(None, true);
        let given = if address.is_empty() {
            self.set_focus(Focus::Address)
        } else {
            // What the command line would refuse is refused here too, and not searched for as
            // words typed in the field are.
            match parse_address(&address) {
                Ok(_) => {
                    self.tabs.active_mut().address = address;
                    self.submit_address()
                },
                Err(error @ AddressError::CannotOpen(_)) => {
                    note!("{}", refused_line(&error));
                    self.notice.sent_to(address);
                    Task::none()
                },
                Err(error) => {
                    note!("{}", refused_line(&error));
                    let tab = self.tabs.active_mut();
                    tab.address = address;
                    tab.refuse_address(&error);
                    Task::none()
                },
            }
        };
        Task::batch([opened, given])
    }

    /// Gives the tabs that pages asked for their places, and closes those that a script closed
    /// (`docs/design/ux/new-tabs.md`).
    pub(super) fn pump_page_tabs(&mut self) -> Task<Message> {
        let Some(engine) = &self.engine else {
            return Task::none();
        };
        // The numbers of the engine's pages are those of the tabs until one is put in or closed.
        let closed: Vec<TabId> = engine
            .take_closed_by_page()
            .into_iter()
            .filter_map(|index| self.tabs.get(index).map(|tab| tab.id))
            .collect();
        let opened: Vec<_> = engine
            .take_new_tabs()
            .into_iter()
            .filter_map(|(index, new)| self.tabs.get(index).map(|tab| (tab.id, new)))
            .collect();
        let mut tasks = Vec::new();
        for (opener, new) in opened {
            tasks.push(self.place_page_tab(opener, new));
        }
        for tab in closed {
            tasks.push(self.close_for_page(tab));
        }
        Task::batch(tasks)
    }

    fn place_page_tab(&mut self, opener: TabId, new: NewTab) -> Task<Message> {
        // Shown only if the person still looks at the page that asked (rule NT1).
        let front = new.front && self.tabs.active().id == opener;
        // What is there until the page that is asked for has come (rule NT4).
        let blank = Tab {
            content: Content::Web,
            address: "about:blank".to_owned(),
            ..Tab::default()
        };
        let place = self.tabs.open_after(opener, blank);
        if let Some(engine) = &mut self.engine {
            engine.adopt_tab(place, new);
        }
        if let Some(id) = self.tabs.get(place).map(|tab| tab.id) {
            self.permissions.open_tab(id);
        }
        if let Focus::Tab(at) = self.focus &&
            at >= place
        {
            self.focus = Focus::Tab(at + 1);
        }
        if front {
            let shown = self.show_tab(place);
            Task::batch([shown, self.set_focus(Focus::Page)])
        } else {
            self.reveal_active()
        }
    }

    /// A script closed the page of this tab (rules NT9 and NT10).
    fn close_for_page(&mut self, id: TabId) -> Task<Message> {
        let Some(tab) = self.tabs.get(self.tabs.place_of(id).unwrap_or(usize::MAX)) else {
            return Task::none();
        };
        // A script does not close a window that the person opened.
        if !crate::new_tab::script_may_close(self.tabs.len(), tab.by_page) {
            // The engine has taken the page away already: a new tab page takes its place.
            let opened = self.open_in_front(String::new());
            let closed = match self.tabs.place_of(id) {
                Some(place) => self.close_tab(place),
                None => Task::none(),
            };
            return Task::batch([opened, closed]);
        }
        let opener = tab.opener.and_then(|opener| self.tabs.place_of(opener));
        // Back to the page that opened it, if this one was in front.
        let shown = match opener {
            Some(place) if self.tabs.active().id == id => self.show_tab(place),
            _ => Task::none(),
        };
        match self.tabs.place_of(id) {
            Some(place) => Task::batch([shown, self.close_tab(place)]),
            None => shown,
        }
    }

    /// Closes the tab in this place (rule TB5). The last tab closes the window.
    pub(super) fn close_tab(&mut self, index: usize) -> Task<Message> {
        // A proxy server that was typed is taken before its page can go.
        self.take_settings_draft();
        if self.tabs.len() < 2 {
            return self.request_close();
        }
        let Some(gone) = self.tabs.get(index).map(|tab| tab.id) else {
            return Task::none();
        };
        let was_shown = index == self.tabs.active_index();
        let had_settings = self
            .tabs
            .get(index)
            .is_some_and(|tab| tab.content == Content::Settings);
        if self.tabs.close(index).is_none() {
            return Task::none();
        }
        if let Some(engine) = &mut self.engine {
            // The list says which tab comes, which may be past a folded group (rule GR9).
            engine.close_tab(index, self.tabs.active_index());
        }
        if was_shown {
            // Another tab is shown in its place: what the closed tab kept goes with it (what it
            // asked and nobody answered is refused, because the questions are dropped), and what
            // the one that is shown now kept is there again.
            let coming = self.tabs.active().id;
            let incoming = self.parked.remove(&coming).unwrap_or_default();
            drop(self.exchange(incoming));
            self.permissions.select_tab(coming);
            self.permissions.close_tab(gone);
        } else {
            self.parked.remove(&gone);
            self.permissions.close_tab(gone);
        }
        self.refresh_bookmarks();
        if had_settings {
            self.refresh_settings();
        }
        if let Focus::Tab(at) = self.focus &&
            at > index
        {
            self.focus = Focus::Tab(at - 1);
        }
        if was_shown {
            self.tab_shown()
        } else {
            self.reveal_active()
        }
    }

    /// Opens the tab that was closed last, in its place (rule TB8).
    fn reopen_tab(&mut self) -> Task<Message> {
        let Some(closed) = self.tabs.take_closed() else {
            return Task::none();
        };
        self.open_closed(closed)
    }

    /// A page of "Recently closed" on the new tab page: it opens again as a tab, in its place.
    pub(super) fn reopen_page(&mut self, number: usize) -> Task<Message> {
        match self.tabs.take_closed_page(number) {
            Some(closed) => self.open_closed(closed),
            None => Task::none(),
        }
    }

    /// The names of the pages that the new tab page offers again. A private window offers none,
    /// and nor does a page without cards.
    pub(super) fn closed_names(&self) -> Vec<String> {
        if self.kind.is_private() || !self.new_tab_shows().cards {
            return Vec::new();
        }
        self.tabs
            .closed_pages(3)
            .map(|closed| closed.title.clone())
            .collect()
    }

    fn open_closed(&mut self, closed: Closed) -> Task<Message> {
        match closed.content {
            Content::Web => {
                let Ok(url) = parse_address(&closed.address) else {
                    return Task::none();
                };
                let shown = self.open_tab(Some(url), true);
                let moved = self.move_to_place(&closed);
                Task::batch([shown, moved])
            },
            Content::Settings => {
                let shown = self.open_tab(None, true);
                let moved = self.move_to_place(&closed);
                Task::batch([shown, moved, self.open_settings(OpenAt::Menu)])
            },
            Content::Bookmarks => {
                let shown = self.open_tab(None, true);
                let moved = self.move_to_place(&closed);
                Task::batch([shown, moved, self.open_bookmarks(BookmarkOpenAt::Top)])
            },
            Content::History => {
                let shown = self.open_tab(None, true);
                let moved = self.move_to_place(&closed);
                Task::batch([shown, moved, self.open_history()])
            },
            Content::Start(_) | Content::Report | Content::Downloads => Task::none(),
        }
    }

    /// Moves the tab that is shown, which was just opened after the last, to the place it had,
    /// in the group it had (rules TB8 and GR10).
    fn move_to_place(&mut self, closed: &Closed) -> Task<Message> {
        let from = self.tabs.active_index();
        match self.tabs.put_back(from, closed.place, closed.group) {
            Some((from, to)) => self.follow_move(from, to),
            None => Task::none(),
        }
    }

    /// Moves the tab in a place to another place (rule TB7): the list, the engine's pages, and the
    /// keyboard if it is on the tab. Whatever the tabs keep is theirs by number, and does not move.
    pub(super) fn move_tab(&mut self, from: usize, to: usize) -> Task<Message> {
        if !self.tabs.move_tab(from, to) {
            return Task::none();
        }
        self.follow_move(from, to)
    }

    /// Moves what goes with a tab that the list has moved.
    pub(super) fn follow_move(&mut self, from: usize, to: usize) -> Task<Message> {
        self.carry_move(from, to);
        self.reveal_active()
    }

    /// The same without scrolling the row.
    pub(super) fn carry_move(&mut self, from: usize, to: usize) {
        if let Some(engine) = &mut self.engine {
            engine.move_tab(from, to);
        }
        if self.focus == Focus::Tab(from) {
            self.focus = Focus::Tab(to);
        }
    }

    /// Moves the shown tab one step, as the keys do (rules TB7 and GR6).
    fn step_tab(&mut self, by: isize) -> Task<Message> {
        // With the keyboard on a label the whole group moves (rule GR7).
        if let Focus::Group(id) = self.focus {
            let moves = self.tabs.move_group(id, by);
            let mut tasks: Vec<Task<Message>> = moves
                .into_iter()
                .map(|(from, to)| self.follow_move(from, to))
                .collect();
            tasks.push(self.reveal_in_row(Hit::Label(id)));
            return Task::batch(tasks);
        }
        match self.tabs.step(self.tabs.active_index(), by) {
            Some((from, to)) => self.follow_move(from, to),
            None => Task::none(),
        }
    }

    /// The commands of the tabs, from a key or a button.
    pub(super) fn run_tab_command(&mut self, command: Command) -> Task<Message> {
        let active = self.tabs.active_index();
        match command {
            Command::NewTab => self.open_tab(None, true),
            Command::CloseTab => self.close_tab(active),
            Command::NextTab => self.show_tab(self.tabs.neighbour(1)),
            Command::PreviousTab => self.show_tab(self.tabs.neighbour(-1)),
            Command::ReopenTab => self.reopen_tab(),
            Command::MoveTabLeft => self.step_tab(-1),
            Command::MoveTabRight => self.step_tab(1),
            Command::GoToTab(number) => match self.tabs.place_by_number(Some(number)) {
                Some(place) => self.show_tab(place),
                None => Task::none(),
            },
            Command::GoToLastTab => match self.tabs.place_by_number(None) {
                Some(place) => self.show_tab(place),
                None => Task::none(),
            },
            _ => Task::none(),
        }
    }

    /// The place of the tab that shows the settings page, if one does: there is one page of
    /// settings in a window, and the command that opens it goes to it.
    pub(super) fn settings_tab(&self) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.content == Content::Settings)
    }

    // ---------- the pointer on the row ----------

    /// The pointer moved over the row: what is held is dragged along it (rules TB7 and GR5 to
    /// GR7). While nothing is held it moves nothing.
    pub(super) fn tabs_moved(&mut self, point: Point) -> Task<Message> {
        self.drag_to(point.x)
    }

    /// The left button was pressed on the row. A tab is shown, and it can be dragged; a label
    /// can be dragged too, and folds its group when the button is let go on it.
    pub(super) fn tabs_pressed(&mut self) -> Task<Message> {
        self.label_pressed = None;
        self.tabs_said = None;
        let Some(x) = self.tabs_pointer else {
            return Task::none();
        };
        let index = match self.pointed_at() {
            Some(Hit::Tab(index)) => index,
            Some(Hit::Label(id)) => {
                self.label_pressed = Some(id);
                self.take_hold_of(Hit::Label(id), x);
                self.hold_group(id, x);
                return Task::none();
            },
            None => return Task::none(),
        };
        self.take_hold_of(Hit::Tab(index), x);
        let shown = self.show_tab(index);
        self.hold_tab(index, x);
        shown
    }

    /// The left button was let go over the row: a dragged tab joins what is marked, and on the
    /// label that it was pressed on, without a drag, that folds or opens the group.
    pub(super) fn tabs_released(&mut self) -> Task<Message> {
        let (dragged, joined) = self.drop_held();
        match self.label_pressed.take() {
            Some(id) if !dragged && self.pointed_at() == Some(Hit::Label(id)) => {
                self.toggle_group(id)
            },
            _ => joined,
        }
    }

    /// The middle button was let go over the row: the tab under it closes (rule TB5).
    pub(super) fn tabs_middle(&mut self) -> Task<Message> {
        match self.pointed_tab() {
            Some(index) => self.close_tab(index),
            None => Task::none(),
        }
    }

    // ---------- the tabs that are behind ----------

    /// What the tabs that are not shown are told by their pages: their titles and addresses,
    /// what was counted for the site button, what the line says, and what they ask of the person
    /// (refused, because a tab that is behind may not ask: rule PG4).
    pub(super) fn pump_behind(&mut self) {
        let Some(engine) = &self.engine else {
            return;
        };
        let shown = self.tabs.active_index();
        let mut visited = Vec::new();
        for index in (0..self.tabs.len()).filter(|index| *index != shown) {
            let Some(page) = engine.page_of(index) else {
                continue;
            };
            let seen = engine.take_seen_of(index);
            let refused = engine.take_refused_of(index);
            let asks = engine.take_permission_asks_of(index);
            let loading = engine.is_loading_of(index);
            let pending = engine.pending_url_of(index).is_some();
            let Some(tab) = self.tabs.get_mut(index) else {
                continue;
            };
            let id = tab.id;
            let parked = self.parked.entry(id).or_default();
            for seen in seen {
                if matches!(seen, Seen::NewDocument(_)) {
                    parked.notice.document_started(tab.content != Content::Web);
                    parked.new_document = true;
                }
                // A private window adds nothing to the count (rule PV2).
                if !self.kind.is_private() {
                    self.blocked_days
                        .borrow_mut()
                        .see(&seen, blocked_days::today());
                }
                parked.site.see(seen);
            }
            for address in refused {
                parked.notice.sent_to(address);
            }
            tab.adopt(page);
            // A page that finished loading in a tab that is behind is a visit as well (rule HI1).
            visited.extend(tab.take_visited());
            let address = tab
                .page
                .url
                .clone()
                .filter(|url| tab.content == Content::Web && url != "about:blank");
            let shows_a_page = loading::shows_a_page(
                tab.content == Content::Web,
                pending,
                address.as_deref(),
                (tab.page.failure.is_some() && !loading) || tab.page.crashed.is_some(),
            );
            let loads = tab.page.loads;
            // A page that a page of the window's own stands in front of is the same document
            // (section 3.6 of `docs/design/location.md`, rule PQ9 with LQ3): what it was
            // allowed "this time" goes on.
            let kept_address = tab
                .page
                .url
                .clone()
                .filter(|url| tab.content.leaves_the_page_behind() && url != "about:blank")
                .or_else(|| address.clone());
            let new_document = std::mem::take(&mut parked.new_document);
            let held = &mut parked.held;
            self.permissions.in_tab(id, |permissions| {
                held.step_in(
                    permissions,
                    kept_address.as_deref(),
                    new_document,
                    asks,
                    false,
                )
            });
            let before = parked.load;
            parked.load = before.next(loading, shows_a_page, loads > parked.load_began_at);
            if before != Load::Loading && parked.load == Load::Loading {
                parked.load_began_at = loads;
            }
            if before == Load::Loading && parked.load == Load::Loaded {
                parked.loaded_at = Some(Instant::now());
            }
        }
        self.note_visits(visited);
    }

    // ---------- the tabs of last time (rule TB11) ----------

    /// Opens the tabs that were open last time round the one that the window started with,
    /// which stays the one that is shown, and makes their groups again.
    pub(super) fn restore_tabs(&mut self) {
        // The tabs of last time are ordinary ones (rule WN8).
        if self.kind.is_private() {
            return;
        }
        let restarted = self.loaded.borrow().take_tabs_after_restart();
        if let Some(windows) = restarted {
            let mut windows = windows.into_iter();
            if let Some(saved) = windows.next() {
                self.restore_unloaded(saved);
            }
            self.more_windows = windows.map(|tabs| (tabs, true)).collect();
            self.keep_in_list();
            return;
        }
        let Some((saved, shown)) = self.restore.take() else {
            return;
        };
        for (place, address) in saved.others(shown) {
            let Ok(url) = parse_address(address) else {
                continue;
            };
            let _ = self.open_tab(Some(url), false);
            let _ = self.move_tab(self.tabs.len() - 1, place);
        }
        if self.tabs.len() == saved.tabs.len() {
            let places: Vec<Option<usize>> = saved.tabs.iter().map(|(_, group)| *group).collect();
            self.tabs.restore_groups(&saved.groups, &places);
        }
        self.keep_in_list();
    }

    /// Opens the tabs that were open when the window asked to be started again (issue #1032):
    /// before the tab the window started with, which stays the one that is shown, in their
    /// order and groups. None of them is loaded: a page of one may be what ended the drawing,
    /// so each is loaded when the person goes to it (`tab_shown`).
    pub(super) fn restore_unloaded(&mut self, saved: SavedTabs) {
        let mut places = Vec::new();
        for (address, group) in &saved.tabs {
            let Ok(url) = parse_address(address) else {
                continue;
            };
            let Some(engine) = &mut self.engine else {
                return;
            };
            engine.open_tab(Url::parse("about:blank").expect("a fixed address"));
            let mut tab = web_tab(&url);
            tab.unloaded = Some(url.to_string());
            let last = self.tabs.open(tab);
            if let Some(id) = self.tabs.get(last).map(|tab| tab.id) {
                self.permissions.open_tab(id);
            }
            let _ = self.move_tab(last, places.len());
            places.push(*group);
        }
        places.resize(self.tabs.len(), None);
        self.tabs.restore_groups(&saved.groups, &places);
    }

    /// Writes the addresses of the tabs that show a page of the web and their groups, if they
    /// changed (rules TB11 and GR11), with those of the other windows (rule WN8). While the
    /// setting does not ask for the tabs of last time nothing of them is kept. Once the engine
    /// draws a window no more they are kept for the next start whatever the setting says (issue
    /// #1032).
    pub(super) fn remember_tabs(&mut self) {
        // Nothing of a private window is ever in the file (rules WN8 and PV2).
        if self.kind.is_private() {
            return;
        }
        // The window does not hold what it was to open: the files stay as they are.
        if self.engine_failed() {
            return;
        }
        let tabs = SavedTabs::of(&self.tabs);
        let stopped = self.engine.as_ref().is_some_and(Engine::drawing_stopped);
        let news = self
            .program
            .open_tabs
            .borrow_mut()
            .set(self.row, &tabs, stopped);
        let first_stop = stopped &&
            self.after_restart
                .as_ref()
                .is_none_or(|(kept, _)| *kept != tabs);
        if first_stop || (news && self.program.open_tabs.borrow().any_stopped()) {
            let come_back = self.keep_all_for_restart();
            if stopped {
                self.after_restart = Some((tabs.clone(), come_back));
            }
        }
        if news || tabs != self.remembered {
            self.write_last_tabs();
            self.remembered = tabs;
        }
    }

    /// Whether the engine of this window did not start.
    pub(super) fn engine_failed(&self) -> bool {
        self.engine.is_none() && self.problem.is_some()
    }

    /// Says what this window holds without writing anything: at the start, so that the first
    /// write of any window has the tabs of all of them.
    pub(super) fn keep_in_list(&mut self) {
        let tabs = SavedTabs::of(&self.tabs);
        self.program
            .open_tabs
            .borrow_mut()
            .set(self.row, &tabs, false);
    }

    /// The window is closed while another stays open: the person put its tabs away, and they
    /// leave the files (rules WN7 and WN8). Not called for the last window, whose tabs stay.
    pub(super) fn put_tabs_away(&mut self) {
        let stopped = self.program.open_tabs.borrow_mut().remove(self.row);
        if stopped || self.program.open_tabs.borrow().any_stopped() {
            self.keep_all_for_restart();
        }
        self.write_last_tabs();
    }

    fn write_last_tabs(&self) {
        let all = self.program.open_tabs.borrow().all();
        self.loaded.borrow().remember_tabs(&all);
    }

    /// Writes the file for a restart, or takes it away where the engine draws every window that
    /// is left. Answers whether all the tabs will come back.
    fn keep_all_for_restart(&self) -> bool {
        let open = self.program.open_tabs.borrow();
        let all = if open.any_stopped() {
            open.all()
        } else {
            Vec::new()
        };
        self.loaded
            .borrow()
            .keep_for_restart(&all, WindowKind::Ordinary)
    }

    // ---------- the page test of the tabs (`check_tabs.rs`) ----------

    /// What the window says of its tabs, for the page test.
    pub(super) fn tab_facts(&self) -> Vec<check_tabs::TabFact> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| check_tabs::TabFact {
                url: tab
                    .page
                    .url
                    .clone()
                    .filter(|url| tab.content == Content::Web && url != "about:blank"),
                title: tab.page.title.clone(),
                loaded: tab.page.loaded,
                // Only if the engine really was asked for nothing but its blank page.
                waiting: tab.unloaded.clone().filter(|_| {
                    self.engine.as_ref().is_some_and(|engine| {
                        engine
                            .requested_of(index)
                            .iter()
                            .all(|url| url == "about:blank")
                    })
                }),
            })
            .collect()
    }

    /// What the window says of the field and its panel, for the page test of typing.
    pub(super) fn typing_facts(&self) -> check_typing::Facts {
        check_typing::Facts {
            field: self.tabs.active().address.clone(),
            panel: self.suggestions.as_ref().map(|panel| {
                (
                    panel.rows.len(),
                    panel.enter_line().spoken(),
                    panel.highlighted,
                )
            }),
        }
    }

    /// Writes the two pages of the page test of typing into the folder of the profile, keeps the
    /// bookmark that the run starts with, and sets the script up.
    pub(super) fn start_typing_check(&mut self) -> Result<(), String> {
        let folder = self
            .options
            .profile
            .clone()
            .ok_or("the page test of typing needs a profile folder")?
            .join("typing-pages");
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("the folder of the pages could not be made: {error}"))?;
        let mut addresses = Vec::new();
        for (name, contents) in check_tabs::PAGES.into_iter().take(2) {
            let path = folder.join(name);
            std::fs::write(&path, contents)
                .map_err(|error| format!("{name} could not be written: {error}"))?;
            let url = Url::from_file_path(&path)
                .map_err(|()| format!("{name} has no file address"))?
                .to_string();
            addresses.push(url);
        }
        let pages: [String; 2] = addresses
            .try_into()
            .map_err(|_| "there are not two pages".to_owned())?;
        let (title, address) = check_typing::BOOKMARK;
        self.bookmarks
            .bookmarks
            .borrow_mut()
            .add_link(&[], title, address, history::now());
        self.options.address = Some(pages[0].clone());
        self.script = Some(Script::typing(
            pages,
            self.options.check_typing_enter.as_deref(),
            self.options.screenshot.clone(),
        ));
        Ok(())
    }

    /// Writes the three pages of the page test into the folder of the profile, and sets the script
    /// up. In the first run the profile is made to ask for the tabs of last time, and the first
    /// page is the one that the window starts with; in the second, the window starts as it does
    /// for a person who has asked for them. The third follows the end of drawing that the second
    /// brings about, with the setting left as it is: the restart must bring the tabs once, and
    /// unloaded, and not the setting a second time.
    pub(super) fn start_tabs_check(&mut self, run: check_tabs::Run) -> Result<(), String> {
        let folder = self
            .options
            .profile
            .clone()
            .ok_or("the page test of the tabs needs a profile folder")?
            .join("tab-pages");
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("the folder of the pages could not be made: {error}"))?;
        let mut addresses = Vec::new();
        for (name, contents) in check_tabs::PAGES {
            let path = folder.join(name);
            std::fs::write(&path, contents)
                .map_err(|error| format!("{name} could not be written: {error}"))?;
            let url = Url::from_file_path(&path)
                .map_err(|()| format!("{name} has no file address"))?
                .to_string();
            addresses.push(url);
        }
        let pages: [String; 3] = addresses
            .try_into()
            .map_err(|_| "there are not three pages".to_owned())?;
        self.script = Some(Script::tabs(
            pages.clone(),
            run,
            self.options.screenshot.clone(),
        ));
        if run == check_tabs::Run::First {
            let profile = crate::settings::profile::change(
                &self.context,
                &self.loaded.borrow().profile,
                "startup.open",
                "last_tabs",
            )
            .after;
            self.loaded.borrow_mut().keep(&profile);
            let [first, ..] = pages;
            self.options.address = Some(first);
        }
        Ok(())
    }
}

/// A tab that is about to load `url`. The field holds the address without a user name and a
/// password from the start, not only once the engine reports the page (rule D3).
fn web_tab(url: &Url) -> Tab {
    Tab {
        content: Content::Web,
        address: crate::address::shown_address(url.as_str()),
        ..Tab::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_tab_never_holds_a_user_name_or_a_password() {
        let url = Url::parse("https://ana:secret@example.org/a").expect("an address");
        assert_eq!(web_tab(&url).address, "https://example.org/a");
    }

    #[test]
    fn a_parked_tab_starts_with_nothing_kept() {
        let parked = Parked::default();
        assert_eq!(parked.load, Load::Idle);
        assert!(parked.held.is_empty());
        assert!(!parked.new_document);
    }

    #[test]
    fn a_full_row_is_as_wide_as_the_window() {
        let button = look::NEW_TAB_TARGET + 2.0 * look::RING_WIDTH;
        let entries = group_row::entries((0..40).map(|_| None), |_| None);
        let row = Strip::new(&entries, row_sizes(600.0, true, 0.0));
        let used = 2.0 * look::GAP + row.seen_width() + button + title_bar::BUTTONS_ROOM;
        assert_eq!(used, 600.0);
    }

    #[test]
    fn the_windows_buttons_take_their_room_from_the_row() {
        let with = row_sizes(600.0, true, 0.0).room;
        let without = row_sizes(600.0, false, 0.0).room;
        assert_eq!(without - with, title_bar::BUTTONS_ROOM);
    }

    #[test]
    fn only_a_camera_in_use_puts_the_camera_on_a_tab() {
        let tab = Tab::default();
        assert!(mark_of(&tab, &[Kind::Camera]).camera);
        assert!(!mark_of(&tab, &[Kind::Microphone]).camera);
        assert!(!mark_of(&tab, &[]).camera);
    }

    #[test]
    fn no_tab_is_pointed_at_after_the_pointer_leaves_the_row() {
        let mut pointer = None;
        follow_pointer(&mut pointer, &Message::TabsMoved(Point::new(40.0, 10.0)));
        assert_eq!(pointer, Some(40.0));
        follow_pointer(&mut pointer, &Message::PointerReleased);
        assert_eq!(pointer, Some(40.0));
        follow_pointer(&mut pointer, &Message::TabsLeft);
        assert_eq!(pointer, None);
    }
}
