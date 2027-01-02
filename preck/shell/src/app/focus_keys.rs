// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where the keyboard is in the window, and what a key does there (`docs/design/ux/commands.md`).

use super::reveal::Reveal;
use super::*;
use crate::group_row::Hit;

/// The scroll that brings the place in the question which has the keyboard into view.
pub(super) fn question_reveal(stop: QuestionStop) -> Reveal {
    let id = match stop {
        QuestionStop::Sentence => widget::Id::new(question_view::SENTENCE_ID),
        QuestionStop::Answer(answer) => question_view::answer_id(answer),
    };
    Reveal::new(id.clone(), id, widget::Id::new(question_view::SCROLL_ID))
}

/// How far a key scrolls a site's question: Up and Down, while the keyboard is in it.
pub(super) fn question_step(focus: Focus, shortcut: Shortcut) -> Option<f32> {
    if !matches!(focus, Focus::Question(_)) || shortcut.ctrl || shortcut.alt {
        return None;
    }
    match shortcut.key {
        Key::Up => Some(-look::TARGET),
        Key::Down => Some(look::TARGET),
        _ => None,
    }
}

impl App {
    /// Gives the keyboard to a control, and says so to Iced's own field: it is given the keyboard
    /// when it is the address field, and is taken from it for any other control. The field's
    /// caret moves when it takes the keyboard (everything is selected), so it is looked at again
    /// afterwards.
    pub(super) fn set_focus(&mut self, focus: Focus) -> Task<Message> {
        // Where the keyboard was before it went into the question comes back when the question
        // closes (rule PK7).
        if matches!(focus, Focus::Question(_)) && !matches!(self.focus, Focus::Question(_)) {
            // The menu of a tab closes for the question: what comes back is where the keyboard
            // was before the menu.
            self.leave_tab_menu();
            self.question_from = self.access_state().focus;
        }
        // The menu of a row of downloads closes when the keyboard goes past it.
        let focus = self.leave_downloads_menu(focus);
        let stays = self.focus == focus;
        self.focus = focus;
        // Whoever has taken the keyboard elsewhere and brings it back means the page that is
        // shown then, also while a typed address is still on its way.
        if focus != Focus::Page &&
            let Some(engine) = &self.engine
        {
            engine.end_wait();
        }
        if let Focus::Select(Some(option)) = focus {
            self.select_moved_to(option);
        }
        // The drop-down list closes when the keyboard goes anywhere else.
        if !matches!(focus, Focus::Select(_)) &&
            let Some(outcome) = self.select_leaving()
        {
            let _ = self.close_select(outcome);
        }
        if focus != Focus::Page {
            self.take_settings_draft();
        }
        // The menu of a tab is closed when the keyboard goes anywhere else.
        if !matches!(focus, Focus::TabMenu(_) | Focus::GroupMenu(_)) {
            self.tab_menu = None;
        }
        // A tab or a label that has the keyboard is brought into sight.
        let scrolled = match focus {
            Focus::Tab(index) => self.reveal_in_row(Hit::Tab(index)),
            Focus::Group(id) => self.reveal_in_row(Hit::Label(id)),
            _ => self.reveal_question(),
        };
        // The suggestions close when the keyboard leaves the field that is typed in (rule G3):
        // those under the search field also when it goes to the address field.
        let left_search = self.suggestions_below && !self.in_search(focus);
        if left_search || (focus != Focus::Address && !(stays && self.in_search(focus))) {
            self.close_panel_of_field();
        }
        if focus != Focus::Page {
            self.leave_row_menus();
        }
        let moved = self
            .report_focus_task(focus)
            .or_else(|| self.password_focus_task(focus))
            .or_else(|| self.side_focus_task(focus))
            .or_else(|| self.tile_focus_task(focus))
            .or_else(|| self.search_focus_task(focus))
            .unwrap_or_else(|| focus_task(focus));
        let moved = scrolled.chain(moved);
        // A message box in a low window scrolls to its field or check box, and the new tab page
        // to the tile or closed page.
        let moved = match focus {
            Focus::Stop(index) => {
                let stop = crate::new_tab_view::stop_id(index);
                let page = widget::Id::new(crate::new_tab_view::SCROLL_ID);
                moved.chain(widget::operate(Reveal::new(stop.clone(), stop, page)))
            },
            Focus::Message(stop) => match page_message::reveal(stop) {
                Some(reveal) => moved.chain(widget::operate(reveal)),
                None => moved,
            },
            _ => moved,
        };
        if self.watched() {
            moved.chain(self.survey())
        } else {
            moved
        }
    }

    /// Scrolls a site's question, in a window too low for all of it, to the answer or the
    /// sentence that has the keyboard (issue #1188).
    pub(super) fn reveal_question(&self) -> Task<Message> {
        let Focus::Question(stop) = self.focus else {
            return Task::none();
        };
        widget::operate(question_reveal(stop))
    }

    /// Up and Down in a site's question scroll it, so that the lines which hold no control (the
    /// last one says where the answer can be changed) can be read with the keyboard.
    pub(super) fn question_key(&self, shortcut: Shortcut) -> Option<Task<Message>> {
        let by = question_step(self.focus, shortcut)?;
        Some(widget::operate(question_view::scrolling(by)))
    }

    /// If the control that was meant to have the keyboard has gone (a button that was disabled
    /// while it had it), moves it to the one that took its place.
    pub(super) fn settle_focus(&mut self) -> Option<Task<Message>> {
        let settled = self.access_state().focus;
        (settled != self.focus).then(|| self.set_focus(settled))
    }

    /// Presses the button of a command, if it can be pressed now.
    pub(super) fn press(&mut self, command: Command) -> Task<Message> {
        if self.access_state().enabled(command) {
            self.press_button(command)
        } else {
            Task::none()
        }
    }

    /// Does what a key press asks, if it is one the window knows.
    pub(super) fn key(&mut self, shortcut: Shortcut) -> Task<Message> {
        // The keys of the box of a page's message.
        if let Some(task) = self.message_key(shortcut) {
            return task;
        }
        // The keys of the open drop-down list of the page.
        if let Some(task) = self.select_key(shortcut) {
            return task;
        }
        // The keys of the open menu.
        if let Some(task) = self.menu_key(shortcut) {
            return task;
        }
        // The keys that open the menu of a tab, and those of the open one.
        if let Some(task) = self.tab_menu_key(shortcut) {
            return task;
        }
        if let Some(task) = self.question_key(shortcut) {
            return task;
        }
        // The menu and the form of the tiles of the new tab page.
        if let Some(task) = self.new_tab_key(shortcut) {
            return task;
        }
        if let Some(task) = self.tile_key(shortcut) {
            return task;
        }
        // The keys that the field of the find bar has for itself: Enter, Shift+Enter and Escape.
        if let Some(task) = self.find_key(shortcut) {
            return task;
        }
        // At the end of the page's round of Tab the keyboard goes to the sidebar.
        if !shortcut.ctrl &&
            !shortcut.alt &&
            shortcut.key == Key::Tab &&
            let Some(task) = self.tab_to_sidebar(shortcut.shift)
        {
            return task;
        }
        // On the settings page, with the keyboard on it, the keys that move about it and press
        // are the page's (section 10.1 of its specification).
        if self.settings_has_the_keyboard() {
            // While a row waits for new keys no key does anything else (rule EK2): the keys
            // arrive as chords, which the page takes.
            if self
                .settings
                .as_ref()
                .is_some_and(SettingsPage::is_waiting_for_keys)
            {
                return if shortcut ==
                    (Shortcut {
                        ctrl: false,
                        alt: false,
                        shift: false,
                        key: Key::Escape,
                    }) {
                    self.settings_key(SettingsKey::Escape)
                } else {
                    Task::none()
                };
            }
            let key = match (shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.key) {
                (false, false, false, Key::Tab) => Some(SettingsKey::Tab),
                (false, false, true, Key::Tab) => Some(SettingsKey::ShiftTab),
                (false, false, false, Key::Space) => Some(SettingsKey::Space),
                (false, false, false, Key::Enter) => Some(SettingsKey::Enter),
                (false, false, false, Key::Escape) => Some(SettingsKey::Escape),
                _ => None,
            };
            if let Some(key) = key {
                return self.settings_key(key);
            }
        }
        // On the bookmarks page, with the keyboard on it, the keys that move about it and press
        // are the page's (rule BK5); Escape that the page does not use is the window's.
        if self.bookmarks_has_the_keyboard() {
            let key = match (shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.key) {
                (false, false, false, Key::Tab) => Some(BookmarkKey::Tab),
                (false, false, true, Key::Tab) => Some(BookmarkKey::ShiftTab),
                (false, false, false, Key::Space) => Some(BookmarkKey::Space),
                (false, false, false, Key::Enter) => Some(BookmarkKey::Enter),
                (false, false, false, Key::Escape) => Some(BookmarkKey::Escape),
                _ => None,
            };
            if let Some(key) = key &&
                let Some(task) = self.bookmarks_key(key)
            {
                return task;
            }
        }
        // The same on the history page (rule HI4).
        if self.history_has_the_keyboard() {
            let key = match (shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.key) {
                (false, false, false, Key::Tab) => Some(HistoryKey::Tab),
                (false, false, true, Key::Tab) => Some(HistoryKey::ShiftTab),
                (false, false, false, Key::Space) => Some(HistoryKey::Space),
                (false, false, false, Key::Enter) => Some(HistoryKey::Enter),
                (false, false, false, Key::Escape) => Some(HistoryKey::Escape),
                _ => None,
            };
            if let Some(key) = key &&
                let Some(task) = self.history_key(key)
            {
                return task;
            }
        }
        // In the search field of the page of downloads Space is a character.
        if !shortcut.ctrl &&
            !shortcut.alt &&
            shortcut.key == Key::Space &&
            self.downloads_search_has_the_keyboard()
        {
            return self.downloads_input(SettingsInput::Text(" ".to_owned()));
        }
        // Down with the panel closed and text that was not sent opens it again (section 7.1).
        if self.suggestions.is_none() &&
            (shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.key) ==
                (false, false, false, Key::Down) &&
            self.tabs.active().address_edited &&
            self.typing_address(self.access_state().focus)
        {
            let typed = self.tabs.active().address.clone();
            self.open_panel(&typed);
            return Task::none();
        }
        // The panel under the address field: Down and Up move the highlight, and Escape
        // closes them (section 7.1 of the address field's specification). Shift+Delete takes a
        // page of the history out of the list (rule HI7).
        if self.suggestions.is_some() && self.typing_address(self.access_state().focus) {
            match (shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.key) {
                (false, false, false, Key::Down) => return self.move_suggestion(true),
                (false, false, false, Key::Up) => return self.move_suggestion(false),
                (false, false, true, Key::Delete) if self.forget_highlighted_suggestion() => {
                    return Task::none();
                },
                (false, false, false, Key::Escape) => {
                    self.close_panel_of_field();
                    return Task::none();
                },
                _ => {},
            }
        }
        // Arrow keys on the group of choices of the report page choose, as in any group.
        if let Some(task) = self.report_arrow(shortcut) {
            return task;
        }
        // A command whose keys the person changed answers to the new ones, and not to its own.
        let command = Command::for_shortcut(shortcut).filter(|command| {
            !settings_window::keys_left(
                &self.loaded.borrow().profile,
                *command,
                &shortcut.describe(),
            )
        });
        if command == Some(Command::GoToAddress) &&
            let Some(task) = self.submit_password()
        {
            return task;
        }
        match command {
            None => Task::none(),
            // Enter belongs to the address field, which sends the command itself when it has the
            // keyboard. On a button it presses the button, and elsewhere it does nothing.
            Some(Command::GoToAddress) => match self.access_state().focus {
                Focus::Tab(index) => self.show_tab(index),
                Focus::Group(id) => self.toggle_group(id),
                Focus::Button(command) => self.press(command),
                Focus::Window(button) => self.window_button(button),
                Focus::Stop(index) => self.activate(index),
                Focus::Line(index) => self.line_press(index),
                Focus::Site => self.toggle_site_panel(),
                Focus::Star => self.bookmark_this_page(),
                Focus::Panel(control) => self.panel_press(control),
                Focus::Blocked => self.blocked_press(),
                Focus::Notification => self.close_notification(),
                Focus::Downloads => self.toggle_downloads(),
                Focus::MenuButton => self.toggle_menu(true),
                Focus::Download(index) => self.downloads_panel_press(index),
                Focus::Side(entry) => self.press_side(entry),
                Focus::Question(QuestionStop::Answer(answer)) => self.answer_question(answer),
                _ => Task::none(),
            },
            Some(command) => self.run_from_keys(command, shortcut.describe()),
        }
    }

    /// Runs a command that keys asked for. A Cancel that gives the page the keyboard, by leaving
    /// the address field or by stopping a typed address, is done with that press: the same press
    /// comes to the page as well, maybe after this, and it is not the page's. Keys that a person
    /// gave the command that sends the address are done with their press too.
    fn run_from_keys(&mut self, command: Command, keys: String) -> Task<Message> {
        let had = self.page_has_keyboard();
        let task = self.run(command);
        if command == Command::GoToAddress ||
            (command == Command::Cancel && !had && self.page_has_keyboard())
        {
            self.key_used = Some(keys);
        }
        task
    }

    /// Whether the window is being read, by an assistive tool (an adapter is attached) or by its
    /// own self-check, which reads the tree on every system.
    pub(super) fn watched(&self) -> bool {
        self.access.attached || self.script.is_some()
    }

    /// Keys that were pressed, written as the table writes them: the row that waits for new keys
    /// takes them, and a command whose keys the person changed is run by them.
    pub(super) fn chord(&mut self, chord: String) -> Task<Message> {
        if self.settings_has_the_keyboard() &&
            let Some(page) = self.settings.as_mut() &&
            page.is_waiting_for_keys()
        {
            if chord != "Escape" {
                page.capture_keys(&chord);
                return self.settings_changed();
            }
            return Task::none();
        }
        let command = settings_window::command_for_keys(&self.loaded.borrow().profile, &chord);
        match command {
            // The keys that a command has of its own are read as shortcuts, which is where it is
            // run from.
            Some(command)
                if !command
                    .shortcuts()
                    .iter()
                    .any(|shortcut| shortcut.describe() == chord) =>
            {
                self.run_from_keys(command, chord)
            },
            _ => Task::none(),
        }
    }

    /// The stops of the page the window is showing itself, if it is.
    pub(super) fn page_stops(&self) -> Vec<Stop> {
        match self.tabs.active().content {
            Content::Start(page) => {
                let tiles = self.tile_controls();
                let own = self.shows_new_tab();
                start_page::stops(
                    page,
                    start_page::Parts {
                        tiles: &tiles,
                        search: own && self.new_tab_shows().search,
                        closed: self.closed_names().len(),
                        customise: own,
                        panel: self.customising(),
                    },
                )
            },
            Content::Web |
            Content::Settings |
            Content::Bookmarks |
            Content::History |
            Content::Report |
            Content::Downloads => Vec::new(),
        }
    }

    /// Presses the stop of the window's own page with this number (Space or Enter on it).
    pub(super) fn activate(&mut self, index: usize) -> Task<Message> {
        if self.tabs.active().content == Content::Downloads {
            return self.downloads_page_press(index);
        }
        if self.tabs.active().content == Content::Report {
            return self.report_press(index);
        }
        if self.ours().is_some() {
            return self.notice_press(index);
        }
        match self.page_stops().get(index) {
            Some(Stop::Tiles(control)) => self.activate_tile_control(*control),
            Some(Stop::Closed(number)) => self.reopen_page(*number),
            // The field is given the keyboard; Space typed in it is a character, and the caret
            // stays where it is.
            Some(Stop::Search) if self.focus == Focus::Stop(index) => Task::none(),
            Some(Stop::Search) => self.set_focus(Focus::Stop(index)),
            Some(Stop::Customise) => self.toggle_customise(),
            Some(Stop::Panel(item)) => self.press_panel(*item),
            Some(Stop::Choice(choice)) => {
                self.choices.toggle(*choice);
                Task::none()
            },
            Some(Stop::Continue) => self.proceed(),
            None => Task::none(),
        }
    }

    /// "Continue" on the welcome page: the tab becomes a new tab page. Bringing bookmarks in from
    /// a file (issue #83), if it was chosen, opens the page of bookmarks with the form of import
    /// open. What cannot be done yet is said in a plain sentence. Nothing is loaded.
    pub(super) fn proceed(&mut self) -> Task<Message> {
        let wants_bookmarks = self.choices.is_chosen(Choice::Bookmarks);
        let notice = self.choices.cannot_yet();
        let opened = start_page::open(StartPage::NewTab);
        let tab = self.tabs.active_mut();
        tab.content = Content::Start(StartPage::NewTab);
        tab.address = opened.address;
        tab.address_edited = false;
        tab.notice = notice.clone();
        self.choices = Choices::default();
        if wants_bookmarks {
            let shown = self.open_bookmarks(BookmarkOpenAt::Import);
            // Showing the page clears the line under the toolbar; what is not possible yet is
            // still said.
            self.tabs.active_mut().notice = notice;
            return shown;
        }
        self.set_focus(Focus::Address)
    }
}

/// What Iced has to do when the keyboard goes to a control: the address field is Iced's own and
/// is given the keyboard (with all its text selected, as in a browser), and from any other control
/// the keyboard is taken from it, so that typing goes nowhere it should not.
pub(super) fn focus_task(focus: Focus) -> Task<Message> {
    match focus {
        Focus::Address => Task::batch([
            operation::focus(ADDRESS_ID),
            operation::select_all(ADDRESS_ID),
        ]),
        // The field of a group's name is Iced's too: what it holds is selected, so that typing
        // replaces it.
        Focus::GroupMenu(Some(crate::group_menu::Stop::Name)) => Task::batch([
            operation::focus(crate::group_menu_view::NAME_ID),
            operation::select_all(crate::group_menu_view::NAME_ID),
        ]),
        // The field of the find bar is Iced's too: the text of the last time is selected, so that
        // typing replaces it (rule FP6).
        Focus::Find => Task::batch([
            operation::focus(find::FIELD_ID),
            operation::select_all(find::FIELD_ID),
        ]),
        // The field of a page's `prompt`: what the page put in it is selected.
        Focus::Message(crate::page_message::Stop::Field) => Task::batch([
            operation::focus(page_message::FIELD_ID),
            operation::select_all(page_message::FIELD_ID),
        ]),
        Focus::Tab(_) |
        Focus::Group(_) |
        Focus::Window(_) |
        Focus::Button(_) |
        Focus::Site |
        Focus::Star |
        Focus::Heading |
        Focus::Panel(_) |
        Focus::Stop(_) |
        Focus::Line(_) |
        Focus::Blocked |
        Focus::Notification |
        Focus::Downloads |
        Focus::Download(_) |
        Focus::MenuButton |
        Focus::Menu(_) |
        Focus::TabMenu(_) |
        Focus::Select(_) |
        Focus::Message(_) |
        Focus::GroupMenu(Some(
            crate::group_menu::Stop::Colour(_) |
            crate::group_menu::Stop::NewTab |
            crate::group_menu::Stop::Ungroup |
            crate::group_menu::Stop::Close,
        )) |
        Focus::GroupMenu(None) |
        Focus::Side(_) |
        Focus::Question(_) |
        Focus::Page => widget::operate(widget::operation::focusable::unfocus::<Message>()),
    }
}
