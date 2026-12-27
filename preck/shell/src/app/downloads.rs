// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with downloads (`docs/design/ux/downloads.md`, rules DL1 to DL8): takes
//! the files that the engine hands over, opens and closes the panel, presses the buttons of the
//! panel and of the page, and opens the page `about:downloads`. The list itself, and the files,
//! are the manager's (`download_manager.rs`).

use super::*;
use crate::check_downloads;
use crate::download_page::{Bar as DownloadBar, Press as DownloadPress, Screen as DownloadScreen};

impl App {
    /// The button and, while it is open, the panel: what the window shows of downloads in its
    /// toolbar (rule DL5). None before the first download of the window.
    pub(super) fn downloads_bar(&self) -> Option<DownloadBar> {
        let mut bar = DownloadBar::of(
            self.downloads.borrow().list_of(self.kind),
            self.downloads_open,
        )?;
        if let Some(panel) = bar.panel.as_mut() {
            panel.menu = self.downloads_menu;
        }
        Some(bar)
    }

    /// The page of all downloads, while the tab that is shown has it.
    pub(super) fn downloads_screen(&self) -> Option<DownloadScreen> {
        (self.tabs.active().content == Content::Downloads).then(|| {
            let zone = jiff::tz::TimeZone::system();
            let mut screen = DownloadScreen::page(self.downloads.borrow().list_of(self.kind))
                .arranged(&self.downloads_search, &zone, history::now());
            // While the panel is open the menu is the panel's.
            screen.menu = self.downloads_menu.filter(|_| !self.downloads_open);
            screen.time_left(|id| self.downloads.borrow().seconds_left(id));
            screen
        })
    }

    /// What the keyboard going to `focus` does to the open menu of a row: it stays for its
    /// three dots and what is in it, and closes for anything else. Answers where the keyboard
    /// then is, since the controls after the menu move up when it closes.
    pub(super) fn leave_downloads_menu(&mut self, focus: Focus) -> Focus {
        if self.downloads_menu.is_none() {
            return focus;
        }
        let (screen, index, at): (_, _, fn(usize) -> Focus) = match focus {
            Focus::Stop(index) => (self.downloads_screen(), index, Focus::Stop),
            Focus::Download(index) => (
                self.downloads_bar().and_then(|bar| bar.panel),
                index,
                Focus::Download,
            ),
            _ => {
                self.downloads_menu = None;
                return focus;
            },
        };
        match screen.filter(|screen| screen.menu.is_some()) {
            Some(screen) => match screen.leave_menu(index) {
                Some(index) => {
                    self.downloads_menu = None;
                    at(index)
                },
                None => focus,
            },
            None => {
                self.downloads_menu = None;
                focus
            },
        }
    }

    /// Escape, or a press outside the open menu of a row: it closes, and the keyboard is on
    /// its three dots if it was in it.
    pub(super) fn close_downloads_menu(&mut self) -> Task<Message> {
        let Some(menu) = self.downloads_menu else {
            return Task::none();
        };
        let dots = if self.downloads_open {
            self.downloads_bar()
                .and_then(|bar| bar.panel)
                .and_then(|screen| screen.index_of(DownloadPress::More(menu)))
                .map(Focus::Download)
        } else {
            self.downloads_screen()
                .and_then(|screen| screen.index_of(DownloadPress::More(menu)))
                .map(Focus::Stop)
        };
        // The dots keep their place when the menu closes: it opens after them.
        self.downloads_menu = None;
        dots.map_or_else(Task::none, |dots| self.set_focus(dots))
    }

    /// Changes the list of downloads, and keeps the keyboard on its control (rule DL8), also
    /// where it comes back to from a question or from the menu of a tab.
    pub(super) fn change_downloads(&mut self, change: impl FnOnce(&mut Self)) {
        let page = self.downloads_screen();
        let panel = self.downloads_bar().and_then(|bar| bar.panel);
        change(self);
        // The menu of a row that has gone is not open.
        self.downloads_menu = self
            .downloads_menu
            .filter(|id| self.downloads.borrow().get(*id).is_some());
        let page = page.zip(self.downloads_screen());
        let panel = panel.zip(self.downloads_bar().and_then(|bar| bar.panel));
        let follow = |focus: &mut Focus| match (*focus, &page, &panel) {
            (Focus::Stop(index), Some((before, now)), _) => {
                *focus = Focus::Stop(now.follow(before, index));
            },
            (Focus::Download(index), _, Some((before, now))) => {
                *focus = Focus::Download(now.follow(before, index));
            },
            _ => {},
        };
        follow(&mut self.focus);
        follow(&mut self.question_from);
        if let Some(menu) = self.tab_menu.as_mut() {
            follow(&mut menu.back);
        }
    }

    /// The search field of the page, while it has the keyboard.
    pub(super) fn downloads_search_has_the_keyboard(&self) -> bool {
        matches!(self.focus, Focus::Stop(index) if self
            .downloads_screen()
            .is_some_and(|screen| screen.press_of(index) == Some(DownloadPress::Search)))
    }

    /// What is typed, and Backspace, in the search field of the page.
    pub(super) fn downloads_input(&mut self, input: SettingsInput) -> Task<Message> {
        match input {
            SettingsInput::Text(typed) => self
                .downloads_search
                .extend(typed.chars().filter(|c| !c.is_control())),
            SettingsInput::Backspace => {
                self.downloads_search.pop();
            },
            SettingsInput::Key(_) => {},
        }
        Task::none()
    }

    /// Escape on the search field: what it holds goes. Answers whether there was anything.
    pub(super) fn clear_downloads_search(&mut self) -> bool {
        if !self.downloads_search_has_the_keyboard() || self.downloads_search.is_empty() {
            return false;
        }
        self.downloads_search.clear();
        true
    }

    /// Takes the files that the engine has handed over since the last call, and moves the
    /// transfers on. Answers whether the window must be drawn again.
    pub(super) fn pump_downloads(&mut self) {
        self.change_downloads(|app| {
            if let Some(engine) = &app.engine {
                for offered in engine.take_downloads() {
                    let view = offered.view;
                    let mut downloads = app.downloads.borrow_mut();
                    let id = downloads.accept(offered);
                    downloads.belongs_to(id, app.number);
                    drop(downloads);
                    // The tab stays on its page (rule DL1): what an address that turned out to
                    // be a file left in the field goes.
                    if let Some(tab) = app.tabs.get_mut(view) {
                        tab.after_no_page();
                    }
                }
            }
            app.downloads.borrow_mut().tick();
        });
        // The announcements for a screen reader are the line at the foot of the page, which the
        // tree reads as the status.
        if let Some(said) = self
            .downloads
            .borrow_mut()
            .take_said(self.number, self.kind)
            .pop()
        {
            self.downloads_said = Some(said);
        }
    }

    /// The button was pressed (or Enter or Space on it): the panel opens, or closes if it was
    /// open (rule DL6).
    pub(super) fn toggle_downloads(&mut self) -> Task<Message> {
        self.site.close_panel();
        self.downloads_menu = None;
        if self.downloads_open {
            self.downloads_open = false;
            return self.set_focus(Focus::Downloads);
        }
        self.downloads_open = true;
        self.downloads_said = None;
        self.set_focus(Focus::Download(0))
    }

    /// Closes the panel, with the keyboard back on the button, if it was in the panel (rule DL6).
    pub(super) fn close_downloads_panel(&mut self) -> Task<Message> {
        self.downloads_open = false;
        self.downloads_menu = None;
        match self.access_state().focus {
            Focus::Download(_) | Focus::Downloads => self.set_focus(Focus::Downloads),
            _ => Task::none(),
        }
    }

    /// Does what the stop with this number says, on the panel or on the page. A button of a row
    /// does what the row's state allows (`Manager::press`); the three dots open and close the
    /// row's menu; "Show all downloads" opens the page; "Clear the list" empties the list. The
    /// keyboard stays with the control, or goes where [`DownloadScreen::follow`] says.
    fn press_downloads(&mut self, index: usize, panel: bool) -> Task<Message> {
        let screen = |app: &App| {
            if panel {
                app.downloads_bar().and_then(|bar| bar.panel)
            } else {
                app.downloads_screen()
            }
        };
        let Some(before) = screen(self) else {
            return Task::none();
        };
        let Some(press) = before.press_of(index) else {
            return Task::none();
        };
        match press {
            DownloadPress::ShowAll => return self.open_downloads(),
            DownloadPress::More(id) => {
                self.downloads_menu = (self.downloads_menu != Some(id)).then_some(id);
            },
            DownloadPress::Search => self.downloads_menu = None,
            DownloadPress::OpenFolder => {
                self.downloads_menu = None;
                self.downloads.borrow().open_folder();
            },
            DownloadPress::Clear => {
                self.downloads_menu = None;
                self.downloads.borrow_mut().clear(self.kind);
            },
            DownloadPress::Row(id, action) => {
                self.downloads_menu = None;
                if let Some(engine) = self.engine.as_ref() {
                    self.downloads.borrow_mut().press(engine, id, action);
                }
            },
        }
        let index = screen(self).map_or(index, |now| now.follow(&before, index));
        self.set_focus(if panel {
            Focus::Download(index)
        } else {
            Focus::Stop(index)
        })
    }

    /// A button of the open panel was pressed, by its number.
    pub(super) fn downloads_panel_press(&mut self, index: usize) -> Task<Message> {
        self.press_downloads(index, true)
    }

    /// A button of the page was pressed, by its number.
    pub(super) fn downloads_page_press(&mut self, index: usize) -> Task<Message> {
        self.press_downloads(index, false)
    }

    /// The place of the tab that shows the page of downloads, if one does.
    fn downloads_tab(&self) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.content == Content::Downloads)
    }

    /// The command "Downloads" (Ctrl+J), and "Show all downloads": the page is shown in this
    /// tab, or the tab that already shows it is brought forward (rule DL7). The engine is asked
    /// for nothing.
    pub(super) fn open_downloads(&mut self) -> Task<Message> {
        // A proxy server that was typed is taken before its page is left.
        self.take_settings_draft();
        self.site.close_panel();
        self.downloads_open = false;
        self.downloads_said = None;
        if let Some(place) = self.downloads_tab() &&
            place != self.tabs.active_index()
        {
            return Task::batch([self.show_tab(place), self.set_focus(Focus::Page)]);
        }
        if self.tabs.active().content != Content::Downloads {
            let tab = self.tabs.active_mut();
            if tab.content != Content::Downloads {
                tab.return_to = tab.content;
            }
            tab.content = Content::Downloads;
            tab.address = crate::strings::downloads::ADDRESS.to_string();
            tab.address_edited = false;
            tab.notice = None;
        }
        self.downloads_menu = None;
        self.downloads_search.clear();
        self.set_focus(Focus::Stop(0))
    }

    /// Leaves the page of downloads for the page it was opened from (Back, as on the report
    /// page); nothing is asked of the engine.
    pub(super) fn close_downloads_page(&mut self) -> Task<Message> {
        let tab = self.tabs.active_mut();
        let back = match tab.return_to {
            Content::Downloads | Content::Report => Content::default(),
            other => other,
        };
        tab.content = back;
        tab.restore_address();
        if back == Content::Settings && self.settings.is_none() {
            self.show_settings(OpenAt::Menu);
        }
        self.set_focus(Focus::Page)
    }
}

impl App {
    /// Starts the page test of downloads (`check_downloads.rs`): a server of its own on the
    /// loopback address, whose page is the first the window loads, and the folder the files go
    /// to, which the command line gave.
    pub(super) fn start_downloads_check(&mut self) -> Result<(), String> {
        let folder = self
            .options
            .downloads_folder
            .clone()
            .ok_or("the page test of downloads needs a folder for the files")?;
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("the folder of the files could not be made: {error}"))?;
        // A run starts from nothing: what an earlier run left of its file, and of its list, is
        // taken away, so that the file has its own name.
        for name in [
            check_downloads::FILE_NAME.to_string(),
            format!("{}.part", check_downloads::FILE_NAME),
        ] {
            let _ = std::fs::remove_file(folder.join(name));
        }
        self.downloads.borrow_mut().clear(self.kind);
        let server = check_downloads::serve()
            .map_err(|error| format!("the server of the test could not start: {error}"))?;
        self.script = Some(Script::downloads(
            server.clone(),
            folder,
            self.options.screenshot.clone(),
        ));
        self.options.address = Some(server.page);
        Ok(())
    }

    /// What the window says of downloads, for the page test.
    pub(super) fn downloads_facts(&self) -> check_downloads::Facts {
        let bar = self.downloads_bar();
        let page = self.downloads_screen();
        check_downloads::Facts {
            title: self.tabs.active().page.title.clone(),
            button: bar.is_some(),
            panel_open: bar.as_ref().is_some_and(|bar| bar.panel.is_some()),
            panel_rows: bar
                .as_ref()
                .and_then(|bar| bar.panel.as_ref())
                .map_or(0, |panel| panel.rows.len()),
            on_page: page.is_some(),
            page_rows: page.as_ref().map_or(0, |page| page.rows.len()),
            rows: self
                .downloads
                .borrow()
                .list_of(self.kind)
                .all()
                .map(|row| check_downloads::RowFact {
                    name: row.name.clone(),
                    finished: row.state == crate::download::State::Finished,
                    received: row.received,
                })
                .collect(),
            button_name: bar.map(|bar| bar.name),
            focus: Some(self.access_state().focus),
            field_is_page: {
                let tab = self.tabs.active();
                !tab.address_edited && tab.page.url.as_deref() == Some(tab.address.as_str())
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::download::{Action, Entry, State};

    fn entry(folder: &Path, name: &str) -> Entry {
        Entry {
            id: 0,
            name: name.to_string(),
            folder: folder.to_string_lossy().into_owned(),
            url: format!("https://example.org/{name}"),
            ask_url: String::new(),
            host: "example.org".to_string(),
            state: State::Running,
            received: 0,
            total: None,
            accepts_ranges: true,
            validator: Some("\"v\"".to_string()),
            referrer: None,
            repeatable: true,
            started: 0,
        }
    }

    fn held(app: &App) -> Option<DownloadPress> {
        match app.focus {
            Focus::Stop(index) => app.downloads_screen()?.press_of(index),
            Focus::Download(index) => app.downloads_bar()?.panel?.press_of(index),
            _ => None,
        }
    }

    /// A download starts, ends and is removed, with the keyboard on the page and on the panel.
    #[test]
    fn the_keyboard_stays_on_its_download_while_the_list_changes() {
        for panel in [false, true] {
            let folder = tempfile::tempdir().expect("a folder");
            let system = look::System {
                dark: false,
                contrast: appearance::contrast(),
            };
            let mut app = App::without_engine(Options::default(), system).0;
            app.downloads.borrow_mut().list = crate::download_list::List::in_memory();
            let first = app
                .downloads
                .borrow_mut()
                .list
                .add(entry(folder.path(), "a.zip"));
            if panel {
                let _ = app.toggle_downloads();
            } else {
                let _ = app.open_downloads();
            }
            let stop = |app: &App, press| {
                let screen = if panel {
                    app.downloads_bar()?.panel
                } else {
                    app.downloads_screen()
                };
                let at = screen?.index_of(press)?;
                Some(if panel {
                    Focus::Download(at)
                } else {
                    Focus::Stop(at)
                })
            };
            let pause = DownloadPress::Row(first, Action::Pause);
            app.focus = stop(&app, pause).expect("Pause");
            app.question_from = app.focus;

            // Another starts.
            app.change_downloads(|app| {
                app.downloads
                    .borrow_mut()
                    .list
                    .add(entry(folder.path(), "b.zip"));
            });
            assert_eq!(held(&app), Some(pause), "panel: {panel}");
            assert_eq!(app.question_from, app.focus);
            // The menu of a tab comes back to it too.
            if !panel {
                let kept = app.focus;
                app.focus = stop(&app, pause).expect("Pause");
                let _ = app.open_tab_menu(0, true);
                app.change_downloads(|app| {
                    app.downloads
                        .borrow_mut()
                        .list
                        .add(entry(folder.path(), "c.zip"));
                });
                let back = app.tab_menu.as_ref().expect("the menu").back;
                assert_ne!(back, kept);
                assert_eq!(Some(back), stop(&app, pause));
                app.tab_menu = None;
                app.focus = back;
                app.question_from = back;
            }

            // The first ends, as the window takes it in.
            app.downloads.borrow_mut().end_transfer_of(first);
            let deadline = Instant::now() + Duration::from_secs(60);
            while app.downloads.borrow().is_busy() {
                assert!(Instant::now() < deadline, "the transfer did not end");
                std::thread::sleep(Duration::from_millis(10));
                app.pump_downloads();
            }
            assert_eq!(
                held(&app),
                Some(DownloadPress::More(first)),
                "panel: {panel}"
            );
            assert_eq!(app.question_from, app.focus);

            // It is removed, with its menu open.
            app.downloads_menu = Some(first);
            app.focus = stop(&app, DownloadPress::Row(first, Action::Remove)).expect("Remove");
            app.change_downloads(|app| {
                app.downloads.borrow_mut().list.remove(first);
            });
            let safe = if panel {
                DownloadPress::ShowAll
            } else {
                DownloadPress::Search
            };
            assert_eq!(held(&app), Some(safe), "panel: {panel}");
            assert_eq!(app.downloads_menu, None);
        }
    }

    /// "Clear the list" goes as it is pressed: the keyboard is not left at its number.
    #[test]
    fn a_pressed_control_that_goes_leaves_the_keyboard_on_no_file() {
        let folder = tempfile::tempdir().expect("a folder");
        let system = look::System {
            dark: false,
            contrast: appearance::contrast(),
        };
        let mut app = App::without_engine(Options::default(), system).0;
        app.downloads.borrow_mut().list = crate::download_list::List::in_memory();
        let mut finished = entry(folder.path(), "a.zip");
        finished.state = State::Finished;
        app.downloads.borrow_mut().list.add(finished);
        let _ = app.open_downloads();
        let clear = app
            .downloads_screen()
            .and_then(|screen| screen.index_of(DownloadPress::Clear))
            .expect("Clear the list");
        let _ = app.downloads_page_press(clear);
        assert_eq!(held(&app), Some(DownloadPress::Search));
    }
}
