// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bookmarks (`docs/design/ux/bookmarks.md`, issue #345): the star, the page of bookmarks and its
//! keyboard.

use super::*;
use crate::sidebar::Stands;

impl App {
    /// Whether a tab shows the bookmarks page and the keyboard is on the page.
    pub(super) fn bookmarks_has_the_keyboard(&self) -> bool {
        self.tabs.active().content == Content::Bookmarks && self.focus == Focus::Page
    }

    /// Shows the bookmarks page in this tab (rule BK5).
    pub(super) fn show_bookmarks(&mut self, at: BookmarkOpenAt) {
        // A proxy server that was typed is taken before its page is left.
        self.take_settings_draft();
        self.bookmarks.open(at);
        let tab = self.tabs.active_mut();
        tab.content = Content::Bookmarks;
        tab.address = strings::bookmarks::ADDRESS.to_string();
        tab.address_edited = false;
        tab.notice = None;
        self.close_panel_of_field();
        self.refresh_bookmarks();
    }

    /// The command "Bookmarks": the page is shown, with the keyboard on it.
    pub(super) fn open_bookmarks(&mut self, at: BookmarkOpenAt) -> Task<Message> {
        self.site.close_panel();
        // There is one bookmarks page in a window, as there is one page of settings: a tab that
        // shows it is brought forward.
        if let Some(place) = self.bookmarks_tab() &&
            place != self.tabs.active_index()
        {
            self.bookmarks.open(at);
            self.close_panel_of_field();
            return Task::batch([self.show_tab(place), self.set_focus(Focus::Page)]);
        }
        self.show_bookmarks(at);
        self.set_focus(Focus::Page)
    }

    /// The place of the tab that shows the bookmarks page, if one does.
    pub(super) fn bookmarks_tab(&self) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.content == Content::Bookmarks)
    }

    /// Makes the list of what the page shows again, or lets go of it when no tab shows the page.
    pub(super) fn refresh_bookmarks(&mut self) {
        self.bookmarks_items = if self.tabs.active().content == Content::Bookmarks {
            bookmarks_describe::describe(&self.bookmarks)
        } else {
            Vec::new()
        };
    }

    pub(super) fn bookmarks_for_tree(&self) -> Option<access::BookmarksTree> {
        if self.tabs.active().content != Content::Bookmarks {
            return None;
        }
        Some(access::BookmarksTree {
            items: self.bookmarks_items.clone(),
            keyboard: bookmarks_describe::keyboard_index(&self.bookmarks, &self.bookmarks_items),
        })
    }

    /// What the star of the address field can do now, and says (rule BK1): it can be pressed
    /// for a page of the web that the engine shows, if bookmarks can be written.
    pub(super) fn star_state(&self) -> access::Star {
        let tab = self.tabs.active();
        if tab.content != Content::Web || !self.bookmarks.can_write() || self.ours().is_some() {
            return access::Star::default();
        }
        match tab.page.url.as_deref() {
            Some(url) if bookmarks::model::can_keep(url) => access::Star {
                available: true,
                kept: self.bookmarks.kept_at(url).is_some(),
            },
            _ => access::Star::default(),
        }
    }

    /// Writes the bookmarks if they changed, and says so if they could not be written.
    pub(super) fn save_bookmarks(&mut self) {
        if let Err(error) =
            bookmarks::write_changes(&mut self.bookmarks, self.bookmarks_store.as_ref())
        {
            note!("preck-shell: the bookmarks could not be written: {error}");
            self.tabs.active_mut().notice = Some(strings::bookmarks::NOT_KEPT.to_owned());
        }
    }

    /// The star, or Ctrl+D: keeps the page on screen (rule BK2), or, if it is kept, opens the
    /// page of bookmarks with that bookmark to edit (rule BK3).
    pub(super) fn bookmark_this_page(&mut self) -> Task<Message> {
        let tab = self.tabs.active();
        if tab.content != Content::Web || self.ours().is_some() {
            return Task::none();
        }
        let (Some(url), title) = (tab.page.url.clone(), tab.page.title.clone()) else {
            return Task::none();
        };
        if !self.bookmarks.can_write() {
            self.tabs.active_mut().notice = Some(strings::bookmarks::UNREADABLE.to_owned());
            return Task::none();
        }
        match self
            .bookmarks
            .keep(title.as_deref(), &url, bookmarks::now())
        {
            BookmarkKept::New(_) => {
                self.save_bookmarks();
                if self.tabs.active().notice.is_none() {
                    self.tabs.active_mut().notice = self.bookmarks.line.clone();
                }
                Task::none()
            },
            BookmarkKept::Already(path) => self.open_bookmarks(BookmarkOpenAt::Edit(path)),
            BookmarkKept::Refused => Task::none(),
        }
    }

    /// A key that the bookmarks page used, or `None` for one that it did not (Escape with nothing
    /// to do is the window's).
    pub(super) fn bookmarks_key(&mut self, key: BookmarkKey) -> Option<Task<Message>> {
        self.bookmarks.press(key).then(|| self.bookmarks_changed())
    }

    /// Up, Down, typing and Backspace, for the bookmarks page.
    pub(super) fn bookmarks_input(&mut self, input: SettingsInput) -> Task<Message> {
        match input {
            SettingsInput::Key(SettingsKey::Up) => {
                self.bookmarks.press(BookmarkKey::Up);
            },
            SettingsInput::Key(SettingsKey::Down) => {
                self.bookmarks.press(BookmarkKey::Down);
            },
            SettingsInput::Key(_) => return Task::none(),
            SettingsInput::Text(typed) => self.bookmarks.text(&typed),
            SettingsInput::Backspace => self.bookmarks.backspace(),
        }
        self.bookmarks_changed()
    }

    /// A stop of the page was pressed with the pointer or an assistive tool.
    pub(super) fn bookmarks_act(&mut self, stop: BookmarkStop) -> Task<Message> {
        self.site.close_panel();
        let moved = self.set_focus(Focus::Page);
        self.bookmarks.click(stop);
        Task::batch([moved, self.bookmarks_changed()])
    }

    /// What the page changed: the bookmarks are written when they changed, a page that was
    /// pressed is opened, and the list shows the stop that has the keyboard. A press on the
    /// button that chooses a file also opens the system's file window.
    pub(super) fn bookmarks_changed(&mut self) -> Task<Message> {
        let dialog = if self.bookmarks.take_choose() {
            self.open_file_window()
        } else {
            Task::none()
        };
        Task::batch([dialog, self.bookmarks_updated()])
    }

    /// Opens the system's file window over this window, to choose the file of bookmarks to import
    /// (issue #472, W2). The window is asked on a thread of its own, because it does not return
    /// until the person has closed it, and this window goes on in the meantime; the answer comes
    /// back as [`Message::FileChosen`]. A system that has no such window, or a person who closes
    /// it, gives `None`, and the form is as it was: the place can still be typed.
    fn open_file_window(&mut self) -> Task<Message> {
        let Some(id) = self.access.window else {
            self.bookmarks.chosen(None);
            return Task::none();
        };
        let start = bookmarks::transfer::path_of(
            self.bookmarks
                .transfer
                .as_ref()
                .map_or("", |transfer| transfer.file.as_str()),
        );
        window::run(id, move |parent| {
            let mut dialog = rfd::FileDialog::new()
                .set_title(strings::bookmarks::CHOOSE_FILE_TITLE)
                .add_filter(strings::bookmarks::HTML_FILES, &["html", "htm"])
                .set_parent(parent);
            // The folder of what was typed, if it is one that exists.
            if let Some(folder) = start.parent().filter(|folder| folder.is_dir()) {
                dialog = dialog.set_directory(folder);
            }
            dialog
        })
        .then(|dialog| {
            let (send, wait) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let _ = send.send(dialog.pick_file());
            });
            Task::perform(
                async move {
                    wait.await
                        .ok()
                        .flatten()
                        .map(|place| place.display().to_string())
                },
                Message::FileChosen,
            )
        })
    }

    /// The system's file window was closed, with the file the person chose or without one.
    pub(super) fn file_chosen(&mut self, place: Option<String>) -> Task<Message> {
        match &place {
            Some(_) => note!("preck-shell: the file window gave a file"),
            None => note!("preck-shell: the file window gave no file"),
        }
        self.bookmarks.chosen(place.as_deref());
        let moved = self.set_focus(Focus::Page);
        Task::batch([moved, self.bookmarks_updated()])
    }

    /// The part of [`Self::bookmarks_changed`] that follows what the page asked of the files.
    fn bookmarks_updated(&mut self) -> Task<Message> {
        // A file that the page asked to read or write (rule BK13) is read or written first, so
        // that what it brought in is saved with the rest.
        bookmarks::transfer::run(&mut self.bookmarks, bookmarks::now());
        self.save_bookmarks();
        if let Some(address) = self.bookmarks.take_open() {
            self.tabs.active_mut().address = address;
            let opened = self.submit_address();
            return Task::batch([opened, self.set_focus(Focus::Page)]);
        }
        self.refresh_bookmarks();
        self.reveal_bookmarks_keyboard()
    }

    /// A press outside the menu of a row closes it.
    pub(super) fn close_bookmarks_menu(&mut self) -> Task<Message> {
        self.bookmarks.close_menu();
        self.refresh_bookmarks();
        Task::none()
    }

    /// The stop of the bookmarks page that has the keyboard is brought into view.
    pub(super) fn reveal_bookmarks_keyboard(&self) -> Task<Message> {
        // The bar with "Undo" stands still under the page, so there is nothing to scroll to.
        if self.bookmarks.focus == BookmarkStop::Undo {
            return Task::none();
        }
        match self
            .bookmarks_items
            .iter()
            .position(|item| bookmarks_describe::has_keyboard(&self.bookmarks, item))
        {
            Some(at) => {
                let id = bookmarks_view::item_id(at);
                self.reveal(Stands::Main, id.clone(), id)
            },
            None => Task::none(),
        }
    }

    /// Something an assistive tool asked of an item of the bookmarks page.
    pub(super) fn bookmarks_node_action(&mut self, request: &ActionRequest) -> Task<Message> {
        let Some((stop, expanded)) = access::bookmarks_item_of(request.target_node)
            .and_then(|index| self.bookmarks_items.get(index))
            .and_then(|item| Some((item.stop.clone()?, item.expanded)))
        else {
            return Task::none();
        };
        note!(
            "preck-shell: an assistive tool asked {:?} of {stop:?} on the bookmarks page",
            request.action
        );
        match request.action {
            AccessAction::Click => self.bookmarks_act(stop),
            // A folder or the dots of a row: pressed only where that gives what was asked for.
            AccessAction::Expand | AccessAction::Collapse => {
                if expanded == Some(request.action == AccessAction::Collapse) {
                    self.bookmarks_act(stop)
                } else {
                    Task::none()
                }
            },
            _ => {
                if self.bookmarks.stops().contains(&stop) {
                    self.bookmarks.focus = stop;
                    self.bookmarks.close_menu_if_left();
                }
                let moved = self.set_focus(Focus::Page);
                Task::batch([moved, self.bookmarks_changed()])
            },
        }
    }
}
