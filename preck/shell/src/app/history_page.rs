// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with the history (`docs/design/ux/history.md`, rules HI1 to HI7): hands
//! the pages that finished loading to the list, writes the list to the profile, opens the page
//! `about:history`, and passes its keys and clicks on to the page as a machine
//! (`history/page.rs`). Nothing of this asks the engine for anything.

use super::*;
use crate::history::clear::{Data, Request};
use crate::history::model::Deleted;
use crate::sidebar::Stands;
use crate::tab::Visited;

impl App {
    /// Brings the history page forward, or shows it in this tab, with the form that clears
    /// browsing data open (rule CL1): what the command Ctrl+Shift+Delete and the button "Clear
    /// data" of Settings do.
    pub(super) fn open_clearing(&mut self) -> Task<Message> {
        self.site.close_panel();
        self.history.now = history::now();
        if let Some(place) = self.history_tab() &&
            place != self.tabs.active_index()
        {
            self.history.open_clearing();
            self.close_panel_of_field();
            let shown = self.show_tab(place);
            self.refresh_history();
            return Task::batch([shown, self.set_focus(Focus::Page)]);
        }
        self.show_history();
        self.history.open_clearing();
        self.refresh_history();
        self.set_focus(Focus::Page)
    }

    /// Does what the form asked for besides the history, which the page cleared itself (rule
    /// CL2): the closed tabs, those that can be opened again and those that the engine keeps,
    /// the cookies and site data and the cache through the engine, the list of downloads, and the
    /// answers given to sites. Nothing is sent (rule CL5).
    pub(super) fn carry_out_clearing(&mut self, request: Request) {
        // Whatever was ticked and whatever the range: a crash report is no visit with a time.
        if let Some(profile) = &self.options.profile {
            crate::crash::remove(profile);
        }
        // Whatever the range: neither list of closed tabs keeps the time of a visit.
        if request.has(Data::History) {
            self.tabs.forget_closed(|_| true);
            self.clear_sites();
        }
        if let Some(engine) = &self.engine {
            if request.has(Data::History) {
                engine.forget_closed_tabs();
            }
            if request.has(Data::Cookies) && engine.clear_cookies_and_site_data().is_none() {
                self.history.cookies_not_saved();
            }
            if request.has(Data::Cache) {
                engine.clear_cache();
            }
        }
        if request.has(Data::Downloads) {
            self.change_downloads(|app| app.downloads.borrow_mut().clear_since(request.since));
        }
        if request.has(Data::Answers) {
            self.forget_the_answers();
        }
    }

    /// A page or a site was deleted from the history: its closed tabs go, those that can be
    /// opened again and those that the engine keeps (rule CL2). Open tabs stay.
    fn forget_closed_tabs_of(&mut self, deleted: &Deleted) {
        self.tabs.forget_closed(|address| deleted.covers(address));
        if let Some(engine) = &self.engine {
            engine.forget_closed_tabs_at(|address| deleted.covers(address));
        }
    }

    /// Takes away every answer that was given to a site, and what was taken back and not
    /// answered since (the list "Your answers to sites" of Settings), and the sites that may
    /// open tabs by themselves (issue #2511), and lets the permissions and the page of
    /// Settings, if one is open, know.
    fn forget_the_answers(&mut self) {
        let mut profile = self.loaded.borrow().profile.clone();
        profile.lists.answers.clear();
        profile.lists.taken_back.clear();
        profile.lists.popups.clear();
        self.apply_profile(&profile);
        // What private windows were told is kept beside the profile (rule PV6).
        self.program.answers.forget_private();
        if let Some(page) = self.settings.as_mut() {
            page.profile.lists.answers.clear();
            page.profile.lists.taken_back.clear();
            page.profile.lists.popups.clear();
            page.revision += 1;
        }
    }

    /// The history page is told the time before it takes a key, so that "Last hour" is the hour
    /// before the key and not before the page was last drawn.
    fn history_clock(&mut self) {
        self.history.now = history::now();
    }

    /// Whether a tab shows the history page and the keyboard is on the page.
    pub(super) fn history_has_the_keyboard(&self) -> bool {
        self.tabs.active().content == Content::History && self.focus == Focus::Page
    }

    /// Shows the history page in this tab (rule HI4).
    pub(super) fn show_history(&mut self) {
        // A proxy server that was typed is taken before its page is left.
        self.take_settings_draft();
        self.history.open();
        let tab = self.tabs.active_mut();
        tab.content = Content::History;
        tab.address = strings::history::ADDRESS.to_string();
        tab.address_edited = false;
        tab.notice = None;
        self.close_panel_of_field();
        self.refresh_history();
    }

    /// The command "History": the page is shown, with the keyboard on it.
    pub(super) fn open_history(&mut self) -> Task<Message> {
        self.site.close_panel();
        // There is one history page in a window, as there is one page of settings: a tab that
        // shows it is brought forward.
        if let Some(place) = self.history_tab() &&
            place != self.tabs.active_index()
        {
            self.history.open();
            self.close_panel_of_field();
            return Task::batch([self.show_tab(place), self.set_focus(Focus::Page)]);
        }
        self.show_history();
        self.set_focus(Focus::Page)
    }

    /// The place of the tab that shows the history page, if one does.
    pub(super) fn history_tab(&self) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.content == Content::History)
    }

    /// Makes the list of what the page shows again, or lets go of it when no tab shows the page.
    pub(super) fn refresh_history(&mut self) {
        self.history.now = history::now();
        self.history.zone = jiff::tz::TimeZone::system();
        self.history_items = if self.tabs.active().content == Content::History {
            history_describe::describe(&self.history)
        } else {
            Vec::new()
        };
    }

    pub(super) fn history_for_tree(&self) -> Option<access::HistoryTree> {
        if self.tabs.active().content != Content::History {
            return None;
        }
        Some(access::HistoryTree {
            items: self.history_items.clone(),
            keyboard: history_describe::keyboard_index(&self.history, &self.history_items),
        })
    }

    /// Writes the history if it changed, and says so if it could not be written.
    pub(super) fn save_history(&mut self) {
        if self.history.is_changed() {
            self.sites_follow_history();
        }
        if let Err(error) = history::write_changes(&mut self.history, self.history_store.as_ref()) {
            note!("preck-shell: the history could not be written: {error}");
            self.tabs.active_mut().notice = Some(strings::history::NOT_KEPT.to_owned());
        }
    }

    /// The page that a tab finished loading, or the title it set later, goes to the list (rule
    /// HI1). Nothing is added while the setting is off (rule HI3).
    pub(super) fn note_visits(&mut self, visited: Vec<Visited>) {
        // Nothing of a private window goes to the history (rule PV2).
        if visited.is_empty() || self.kind.is_private() {
            return;
        }
        let now = history::now();
        for visit in visited {
            match visit {
                Visited::Visit { url, title } => {
                    self.history.visit(&url, title.as_deref(), now);
                },
                Visited::Retitled { url, title } => self.history.retitle(&url, &title),
            }
        }
        self.save_history();
    }

    /// The setting `history.keep` changed, or was read (rule HI3).
    pub(super) fn apply_history_setting(&mut self) {
        self.history.keeping =
            settings_window::keeps_history(&self.loaded.borrow().profile, &self.context);
    }

    /// Shift+Delete on a highlighted row of the address field's suggestions that is a page of the
    /// history takes it out of the list, and the row goes (rule HI7). Answers whether it did.
    pub(super) fn forget_highlighted_suggestion(&mut self) -> bool {
        let Some(panel) = self.suggestions.as_mut() else {
            return false;
        };
        let Some(index) = panel.highlighted else {
            return false;
        };
        let Some(row) = panel.rows.get(index).filter(|row| row.can_forget()) else {
            return false;
        };
        let url = row.url.clone();
        panel.rows.remove(index);
        panel.highlighted = (!panel.rows.is_empty()).then(|| index.min(panel.rows.len() - 1));
        self.history.forget(&url);
        self.forget_closed_tabs_of(&Deleted::Page(url));
        self.save_history();
        true
    }

    /// A key that the history page used, or `None` for one that it did not (Escape with nothing
    /// to do is the window's).
    pub(super) fn history_key(&mut self, key: HistoryKey) -> Option<Task<Message>> {
        self.history_clock();
        self.history.press(key).then(|| self.history_changed())
    }

    /// Up, Down, typing and Backspace, for the history page.
    pub(super) fn history_input(&mut self, input: SettingsInput) -> Task<Message> {
        self.history_clock();
        match input {
            SettingsInput::Key(SettingsKey::Up) => {
                self.history.press(HistoryKey::Up);
            },
            SettingsInput::Key(SettingsKey::Down) => {
                self.history.press(HistoryKey::Down);
            },
            SettingsInput::Key(_) => return Task::none(),
            SettingsInput::Text(typed) => self.history.text(&typed),
            SettingsInput::Backspace => self.history.backspace(),
        }
        self.history_changed()
    }

    /// A stop of the page was pressed with the pointer or an assistive tool.
    pub(super) fn history_act(&mut self, stop: HistoryStop) -> Task<Message> {
        self.site.close_panel();
        self.history_clock();
        let moved = self.set_focus(Focus::Page);
        self.history.click(stop);
        Task::batch([moved, self.history_changed()])
    }

    /// A press outside the menu of a row closes it.
    pub(super) fn close_history_menu(&mut self) -> Task<Message> {
        self.history.close_menu();
        self.refresh_history();
        Task::none()
    }

    /// The menu of a row closes when the keyboard leaves the page another way than by the
    /// page's own keys and presses: to the address field, or to another tab.
    pub(super) fn leave_row_menus(&mut self) {
        if self.bookmarks.menu.is_some() {
            self.bookmarks.close_menu();
            self.refresh_bookmarks();
        }
        if self.history.menu.is_some() {
            self.history.close_menu();
            self.refresh_history();
        }
    }

    /// What the page changed: the history is written when it changed, a page that was pressed is
    /// opened, and the list shows the stop that has the keyboard.
    fn history_changed(&mut self) -> Task<Message> {
        self.save_history();
        if let Some(request) = self.history.take_clear() {
            self.carry_out_clearing(request);
        }
        if let Some(deleted) = self.history.take_deleted() {
            self.forget_closed_tabs_of(&deleted);
        }
        if let Some(address) = self.history.take_open() {
            self.tabs.active_mut().address = address;
            let opened = self.submit_address();
            return Task::batch([opened, self.set_focus(Focus::Page)]);
        }
        if let Some(address) = self.history.take_new_tab() {
            let opened = match url::Url::parse(&address) {
                Ok(url) => self.open_tab(Some(url), true),
                Err(_) => Task::none(),
            };
            self.refresh_history();
            return opened;
        }
        self.refresh_history();
        self.reveal_history_keyboard()
    }

    /// The stop of the history page that has the keyboard is brought into view.
    pub(super) fn reveal_history_keyboard(&self) -> Task<Message> {
        // The bar with "Undo" stands still under the page, so there is nothing to scroll to.
        if self.history.focus == HistoryStop::Undo {
            return Task::none();
        }
        match self
            .history_items
            .iter()
            .position(|item| history_describe::has_keyboard(&self.history, item))
        {
            Some(at) => {
                let id = history_view::item_id(at);
                self.reveal(Stands::Main, id.clone(), id)
            },
            None => Task::none(),
        }
    }

    /// Something an assistive tool asked of an item of the history page.
    pub(super) fn history_node_action(&mut self, request: &ActionRequest) -> Task<Message> {
        let Some((stop, expanded)) = access::history_item_of(request.target_node)
            .and_then(|index| self.history_items.get(index))
            .and_then(|item| Some((item.stop.clone()?, item.expanded)))
        else {
            return Task::none();
        };
        self.history_clock();
        note!("{}", node_action_line(request.action, &stop));
        match request.action {
            AccessAction::Click => self.history_act(stop),
            // The dots of a row: pressed only where that gives what was asked for.
            AccessAction::Expand | AccessAction::Collapse => {
                if expanded == Some(request.action == AccessAction::Collapse) {
                    self.history_act(stop)
                } else {
                    Task::none()
                }
            },
            _ => {
                if self.history.stops().contains(&stop) {
                    self.history.focus = stop;
                    self.history.close_menu_if_left();
                }
                let moved = self.set_focus(Focus::Page);
                Task::batch([moved, self.history_changed()])
            },
        }
    }
}

/// What the window writes to its output when an assistive tool acts on an item of the page: the
/// kind of item, never the address or the site that its stop holds (issue #2029).
fn node_action_line(action: AccessAction, stop: &HistoryStop) -> String {
    let item = match stop {
        HistoryStop::Open(_) => "the name of a page",
        HistoryStop::Delete(_) => "the button that deletes a page",
        HistoryStop::DeleteSite(_) => "the button that deletes a site",
        HistoryStop::More(_) => "the menu button of a row",
        HistoryStop::NewTab(_) => "\"Open in a new tab\"",
        HistoryStop::Search => "the search field",
        HistoryStop::Undo => "\"Undo\"",
        HistoryStop::ClearOpen |
        HistoryStop::Range(_) |
        HistoryStop::Box(_) |
        HistoryStop::ClearYes |
        HistoryStop::ClearCancel => "a control of the form that clears browsing data",
    };
    format!("preck-shell: an assistive tool asked {action:?} of {item} on the history page")
}

#[cfg(test)]
mod tests {
    use std::process::Command as Process;

    use super::*;
    use crate::cli;

    const RUN: &str = "PRECK_SHELL_HISTORY_RUN";
    const TEST: &str = "app::history_page::tests::what_leaves_the_history_leaves_the_closed_tabs";

    #[test]
    fn the_line_of_an_assistive_tool_names_no_address_and_no_site() {
        let kept = || "https://madeupword.example/madeupword?q=madeupword".to_owned();
        for stop in [
            HistoryStop::Open(kept()),
            HistoryStop::Delete(kept()),
            HistoryStop::DeleteSite("madeupword.example".to_owned()),
            HistoryStop::More(kept()),
            HistoryStop::NewTab(kept()),
        ] {
            let line = node_action_line(AccessAction::Click, &stop);
            assert!(line.contains("Click"), "{line}");
            assert!(!line.contains("madeupword"), "{line}");
        }
    }

    /// The window with its engine, as `preck-shell` with no arguments starts it.
    fn window() -> App {
        let Ok(cli::Command::Run(options)) = cli::parse(Vec::<String>::new()) else {
            panic!("the command line of a window");
        };
        let (app, _) = App::boot(options);
        assert!(app.engine.is_some(), "{:?}", app.problem);
        app
    }

    /// Opens a tab on each address, waits until the engine has each page, and closes them, all
    /// with the window's own calls.
    fn open_and_close(app: &mut App, addresses: &[&String]) {
        for address in addresses {
            let url = Url::parse(address).expect("an address");
            let _ = app.open_tab(Some(url.clone()), true);
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                let page = app.engine.as_ref().expect("an engine").page();
                if page.loaded && page.url.as_deref() == Some(url.as_str()) {
                    break;
                }
                assert!(Instant::now() < deadline, "{address} was not loaded");
                let _ = app.update(Message::Wake);
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = app.close_tab(app.tabs.active_index());
        }
    }

    /// Both lists of closed tabs hold these pages, in the order of closing, and no others.
    fn assert_closed(app: &App, pages: &[&String]) {
        let pages: Vec<String> = pages.iter().map(|page| page.to_string()).collect();
        let engine = app.engine.as_ref().expect("an engine");
        assert_eq!(
            engine.closed_tab_pages(),
            pages,
            "what the engine remembers"
        );
        let mut tabs = app.tabs.clone();
        let mut again: Vec<String> = std::iter::from_fn(|| tabs.take_closed())
            .map(|closed| closed.address)
            .collect();
        again.reverse();
        assert_eq!(again, pages, "what can be opened again");
    }

    // One test, because the engine starts once in a process.
    fn one_run() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = |name: &str| {
            let path = folder.path().join(name);
            std::fs::write(&path, name).expect("a page");
            Url::from_file_path(path).expect("an address").to_string()
        };
        let [one, two, kept] = [file("one"), file("two"), file("kept")];
        // A file has no site. Nothing answers on this port, so the tab shows the engine's page
        // for the failure, at this address.
        let site = "http://127.0.0.1:1/".to_owned();
        let mut app = window();
        for page in [&one, &two, &kept, &site] {
            app.history.visit(page, None, history::now());
        }
        let open_tabs = app.tabs.len();
        app.show_history();

        // "Delete" on a row, and Undo, which brings back the history only.
        open_and_close(&mut app, &[&one, &two, &site]);
        assert_closed(&app, &[&one, &two, &site]);
        let _ = app.history_act(HistoryStop::Delete(one.clone()));
        assert_closed(&app, &[&two, &site]);
        let _ = app.history_act(HistoryStop::Undo);
        assert!(app.history.history.borrow().get(&one).is_some());
        assert_closed(&app, &[&two, &site]);

        // Shift+Delete on a row of the address field's suggestions.
        app.open_panel("two");
        let panel = app.suggestions.as_mut().expect("the panel");
        assert_eq!(panel.rows[0].url, two);
        panel.highlighted = Some(0);
        assert!(app.forget_highlighted_suggestion());
        assert_closed(&app, &[&site]);

        // "Delete all from this site".
        open_and_close(&mut app, &[&kept]);
        let _ = app.history_act(HistoryStop::More(site.clone()));
        let _ = app.history_act(HistoryStop::DeleteSite(site.clone()));
        assert_closed(&app, &[&kept]);

        // Clearing something else leaves them; clearing "History" for the last hour takes all.
        let clear = |app: &mut App, data| {
            let _ = app.history_act(HistoryStop::ClearOpen);
            let _ = app.history_act(HistoryStop::Box(data));
            let _ = app.history_act(HistoryStop::ClearYes);
        };
        clear(&mut app, Data::Downloads);
        assert_closed(&app, &[&kept]);
        clear(&mut app, Data::History);
        assert_closed(&app, &[]);
        assert_eq!(app.tabs.len(), open_tabs, "open tabs stay open");
    }

    /// The engine starts once in a process, and the pictures it takes of its pages count for the
    /// whole program (`pace.rs`), so the test runs in a program of its own.
    #[test]
    fn what_leaves_the_history_leaves_the_closed_tabs() {
        if std::env::var_os(RUN).is_some() {
            one_run();
            return;
        }
        let status = Process::new(std::env::current_exe().expect("this program"))
            .args(["--exact", TEST, "--nocapture"])
            .env(RUN, "1")
            .status()
            .expect("started");
        assert!(status.success(), "the run failed");
    }
}
