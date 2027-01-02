// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window tells the accessibility interface of the system: the look at the window's
//! parts, the tree made from it, and what a screen reader asks the window to do.

use super::*;
use crate::start_page::PanelItem;

#[cfg(test)]
mod expand_tests;
#[cfg(test)]
mod tests;

impl App {
    /// The new tab page for the tree. `None` for another page, and for a private window's, whose
    /// words have nodes of their own.
    fn start_for_tree(&self) -> Option<access::StartTree> {
        if self.kind.is_private() || self.tabs.active().content != Content::Start(StartPage::NewTab)
        {
            return None;
        }
        let controls = self.tile_controls();
        let shows = self.new_tab_shows();
        let customising = self.customising();
        Some(access::StartTree {
            stops: controls
                .iter()
                .map(|control| {
                    let name = new_tab_view::label(*control, &self.tiles).to_owned();
                    (name, self.tile_field_text(*control))
                })
                .collect(),
            tiles: controls
                .iter()
                .filter(|control| matches!(control, crate::sites::edit::Control::Tile(_)))
                .count(),
            note: new_tab_view::note(&self.tile_edit),
            blocked: self.blocked_card(),
            closed: self.closed_names(),
            search: shows.search.then(|| {
                (
                    strings::search_placeholder(self.search_engine().name),
                    self.tabs.active().address.clone(),
                )
            }),
            customising,
            panel: PanelItem::ALL
                .into_iter()
                .filter(|_| customising)
                .map(|item| access::StartChoice {
                    name: item.words().to_owned(),
                    on: item.is_on(shows),
                    one_of: matches!(item, PanelItem::Background(_)),
                })
                .collect(),
        })
    }

    /// What the window shows, as far as a screen reader is concerned. The window is drawn from
    /// this, and so is its accessibility tree, so that the two cannot disagree about it.
    pub(super) fn access_state(&self) -> access::State {
        let tab = self.tabs.active();
        let ours = self.ours();
        let report = self.report_screen();
        let mut tabs: Vec<String> = self.tabs.iter().map(|tab| self.tab_name(tab)).collect();
        if let Some(title) = ours.as_ref().and_then(notice::Screen::title) &&
            let Some(label) = tabs.get_mut(self.tabs.active_index())
        {
            // The heading of a page of ours is the tab's title (NA5).
            title.clone_into(label);
        }
        let mut state = access::State {
            title: self.title(),
            private: self.kind.is_private(),
            private_page: self.kind.is_private() &&
                tab.content == Content::Start(StartPage::NewTab),
            start: self.start_for_tree(),
            tabs,
            active_tab: self.tabs.active_index(),
            groups: self.group_facts(),
            can_go_back: tab.page.can_go_back ||
                matches!(
                    tab.content,
                    Content::Report | Content::Downloads | Content::Settings
                ),
            can_go_forward: tab.page.can_go_forward,
            can_reload: self.engine.is_some() && tab.content == Content::Web,
            stop: self.can_stop(),
            address: tab.address.clone(),
            caret: self.access.caret,
            site: self.site.button(&self.page_address()),
            panel: self.site_panel(),
            status: self.status_text(),
            settings: self.settings_for_tree(),
            side: self.sidebar(),
            bookmarks: self.bookmarks_for_tree(),
            history: self.history_for_tree(),
            star: self.star_state(),
            find: self.find.bar.facts(),
            zoom: self.zoom_indicator(),
            suggestions: self
                .suggestions
                .as_ref()
                .map(|panel| access::SuggestionList {
                    enter: panel.enter_line().spoken(),
                    announced: self.announced.text().to_owned(),
                    rows: panel.rows.iter().map(|row| row.name()).collect(),
                    highlighted: panel.highlighted,
                }),
            question: if self.shows_a_site() {
                self.permissions.question()
            } else {
                None
            },
            blocked: if self.shows_a_site() && self.permissions.question().is_none() {
                // A label that says something is blocked comes before the one that says that no
                // place is chosen (rule PI8 with LQ3).
                self.permissions
                    .blocked_label()
                    .or_else(|| {
                        self.engine
                            .as_ref()
                            .is_some_and(Engine::told_no_place)
                            .then(|| strings::location::NO_PLACE_LABEL.to_owned())
                    })
                    .or_else(|| {
                        self.site
                            .tab_blocked()
                            .then(|| strings::NEW_TAB_BLOCKED_LABEL.to_owned())
                    })
            } else {
                None
            },
            line: self.notice.row(&self.line_host()),
            notification: self.notifications.shown(),
            downloads: self.downloads_bar(),
            downloads_page: self.downloads_screen(),
            menu: self.open_menu_data(),
            select: self.select_data(),
            page_message: self.page_message.clone(),
            tab_menu: self.tab_menu_data(),
            group_menu: self.group_menu_data(),
            close_question: self.close_question,
            menu_dot: self
                .menu
                .update
                .as_ref()
                .is_some_and(crate::menu::Update::dot),
            page_stops: match (&ours, &report) {
                (Some(screen), _) => screen.buttons.len(),
                (None, Some(screen)) => screen.stops.len(),
                (None, None) => match self.downloads_screen() {
                    Some(screen) => screen.stops().len(),
                    None => self.page_stops().len(),
                },
            },
            window_buttons: self.chrome.map(|chrome| chrome.maximised),
            focus: Focus::default(),
            page_tree: self.access.page_tree.map(|id| access::PageTree {
                id,
                sent: self.access.page_sent,
                shown: tab.content == Content::Web && ours.is_none(),
            }),
            ours,
            report,
        };
        // The control that has the keyboard, or the one that took its place if it has gone.
        state.focus = self.focus.settled(&state);
        state
    }

    /// What the window shows, as far as a survey is concerned: the same as the tree's, without
    /// the caret, which only a survey finds out.
    pub(super) fn surveyable_state(&self) -> access::State {
        access::State {
            caret: None,
            ..self.access_state()
        }
    }

    /// Asks Iced where the parts of the window are, and where the address field's caret is. The
    /// answer comes back as [`Message::Surveyed`], and the tree is made again from it.
    pub(super) fn survey(&mut self) -> Task<Message> {
        self.access.surveyed = Some(self.surveyable_state());
        self.access.looks += 1;
        widget::operate(self.look_at_window()).map(Message::Surveyed)
    }

    /// The look itself: the parts that are asked for, and what is known of them before Iced
    /// answers.
    pub(super) fn look_at_window(&self) -> Survey {
        let mut wanted = surveyed_parts(
            self.tabs.len(),
            self.group_facts().into_iter().map(|group| group.id),
            self.site_panel().as_ref(),
            self.settings_items.len(),
        );
        wanted.extend(menu_view::wanted(&self.surveyable_state()));
        wanted.extend(crate::select_view::wanted(&self.surveyable_state()));
        wanted.extend(page_message::wanted(self.page_message.as_ref()));
        wanted.extend(crate::tab_menu_view::wanted(&self.surveyable_state()));
        wanted.extend(crate::group_menu_view::wanted(&self.surveyable_state()));
        wanted.extend(self.sidebar().into_iter().flat_map(|side| {
            side.entries()
                .into_iter()
                .map(|entry| (sidebar_view::entry_id(entry), Part::Side(entry)))
        }));
        wanted.extend(notice_view::wanted(&self.surveyable_state()));
        wanted.extend(self.find_parts(&self.surveyable_state()));
        wanted.extend(question_view::wanted(&self.surveyable_state()));
        wanted.extend(notification_view::wanted(&self.surveyable_state()));
        wanted.extend(report_view::wanted(&self.surveyable_state()));
        wanted.extend(new_tab_view::wanted(&self.surveyable_state()));
        wanted.extend(private::close_question_wanted(
            self.close_question.is_some(),
        ));
        wanted.extend(download_view::wanted(&self.surveyable_state()));
        wanted.extend(bookmarks_view::wanted(
            &self.surveyable_state(),
            self.bookmarks_items.len(),
        ));
        wanted.extend(history_view::wanted(
            &self.surveyable_state(),
            self.history_items.len(),
        ));
        // The pages of bookmarks and of history scroll as one, all but the bar under them.
        // Only one of the two is shown when it has items.
        let bookmarks_scrolls = self
            .bookmarks_items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                let line = self.bookmarks.line.as_deref();
                !crate::bookmarks::describe::is_said(item.kind, &item.name, line) &&
                    item.stop != Some(crate::bookmarks::page::Stop::Undo)
            })
            .map(|(index, _)| index);
        let history_scrolls = self
            .history_items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                let line = self.history.line.as_deref();
                !crate::bookmarks::describe::is_said(item.kind, &item.name, line) &&
                    item.stop != Some(crate::history::page::Stop::Undo)
            })
            .map(|(index, _)| index);
        Survey {
            wanted,
            found: Surveyed {
                of: Some(Box::new(self.surveyable_state())),
                look: self.access.looks,
                ..Surveyed::default()
            },
            scrolled: self
                .settings_items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.region == crate::settings::describe::Region::Main)
                .map(|(index, _)| index)
                .chain(bookmarks_scrolls)
                .chain(history_scrolls)
                .collect(),
            scroll: 0.0,
            tab_scroll: 0.0,
            side_scroll: 0.0,
            question_scroll: 0.0,
            areas: HashMap::new(),
            narrow: self.is_narrow(),
            side_items: self
                .settings_items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.region == crate::settings::describe::Region::Side)
                .map(|(index, _)| index)
                .collect(),
        }
    }

    /// Looks for the parts again, if the window shows something other than it did last time.
    pub(super) fn survey_if_changed(&mut self) -> Option<Task<Message>> {
        if !self.watched() || self.access.surveyed.as_ref() == Some(&self.surveyable_state()) {
            return None;
        }
        self.access.survey_retries = 0;
        Some(self.survey())
    }

    /// A look at the window that was made before Iced had drawn the page of settings as it now
    /// is does not find every item of it. The look is made again a moment later, a few times at
    /// most, so that the tree has a place for every item (and says so, if it still has not).
    pub(super) fn look_again_if_items_are_missing(&mut self) -> Task<Message> {
        const LIMIT: u8 = 30;
        if self.tabs.active().content != Content::Settings || self.settings.is_none() {
            return Task::none();
        }
        let wanted = self
            .settings_items
            .iter()
            .filter(|item| settings_view::drawn(item))
            .count();
        let found = self
            .access
            .parts
            .keys()
            .filter(|part| matches!(part, Part::Settings(_)))
            .count();
        if found >= wanted {
            self.access.survey_retries = 0;
            return Task::none();
        }
        if self.access.survey_retries >= LIMIT {
            if self.access.survey_retries == LIMIT {
                self.access.survey_retries += 1;
                note!(
                    "preck-shell: the window found the place of {found} of {wanted} items of the \
                     settings page"
                );
            }
            return Task::none();
        }
        if self.access.survey_retries == 0 {
            note!(
                "preck-shell: the look at the window found the place of {found} of {wanted} items \
                 of the settings page; it is made again"
            );
        }
        self.access.survey_retries += 1;
        let (send, wait) = iced::futures::channel::oneshot::channel::<()>();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let _ = send.send(());
        });
        Task::perform(
            async move {
                let _ = wait.await;
            },
            |()| Message::Input,
        )
    }

    /// Makes the tree from what the window shows and where it is, and hands it to the adapter,
    /// unless the adapter has it already. With `again`, it is handed over in any case. The
    /// self-check has no adapter on most systems, and reads what the adapter would be given.
    pub(super) fn publish_tree(&mut self, again: bool) {
        if !self.access.attached && self.script.is_none() {
            return;
        }
        let state = self.access_state();
        // The places of the settings page's items are those of the items of the last survey, and
        // are numbered by their place in the list: after the list has changed and before the
        // window has been looked at again, they would be those of other items.
        let mut parts = self.access.parts.clone();
        if self.access.answered.as_deref() != Some(&self.surveyable_state()) {
            parts.retain(|part, _| !matches!(part, Part::Settings(_)));
        }
        let layout = Layout {
            scale: f64::from(self.pixel_scale()),
            parts,
        };
        if !again && self.access.published.as_ref() == Some(&(state.clone(), layout.clone())) {
            return;
        }
        let update = access::build(&state, &layout);
        self.access.published = Some((state, layout));
        if self.script.is_some() {
            match &mut self.access.reader {
                Some(reader) => {
                    reader.apply(update.clone());
                },
                None => self.access.reader = Some(Reader::new(update.clone())),
            }
        }
        if !self.access.attached {
            return;
        }
        let Some(window) = self.access.window else {
            return;
        };
        let handed_over = bridge::publish(window, vec![update]);
        if self.access.handed_over != Some(handed_over) {
            note!("preck-shell: the window's tree was handed to the adapter: {handed_over:?}");
            self.access.handed_over = Some(handed_over);
        }
    }

    /// Hands over what the engine has sent of the page's tree since the last time, in order. The
    /// window's own tree follows when this changes it (the keyboard may now be on the page).
    pub(super) fn forward_page_updates(&mut self) {
        let Some(updates) = self.engine.as_ref().map(Engine::take_tree_updates) else {
            return;
        };
        if updates.is_empty() {
            return;
        }
        let Some(id) = self.access.page_tree else {
            return;
        };
        let first = updates.iter().any(|update| update.tree_id == id);
        // The node that the tree hangs from comes first, whatever changed it.
        self.publish_tree(false);
        let mut read = false;
        if let Some(reader) = &mut self.access.reader {
            for update in &updates {
                read |= reader.apply(update.clone());
            }
        }
        // The keyboard may only be put on the node of a tree that was taken: by the adapter, or
        // by the self-check's reader, whose adapter no assistive tool has woken.
        let mut taken = true;
        if self.access.attached &&
            let Some(window) = self.access.window
        {
            taken = bridge::publish_page(window, updates) == bridge::Published::Sent || read;
        }
        if first && taken {
            self.access.page_sent = true;
        }
        self.publish_tree(false);
    }

    /// Does what an assistive tool asked of a node of the page's tree: the request goes to the
    /// engine, which knows the node (press it, give it the keyboard). When it is the keyboard
    /// that was asked for, the window's own idea of where the keyboard is follows: it is on the
    /// page, and the window's tree says so (issue #119).
    pub(super) fn page_action(&mut self, request: ActionRequest) -> Task<Message> {
        if self.access.page_tree.is_none() {
            return Task::none();
        }
        if !self.page_takes(request.action) {
            note!(
                "preck-shell: the page's message box is open: an assistive tool's {:?} is not \
                 passed on",
                request.action
            );
            return Task::none();
        }
        note!(
            "preck-shell: an assistive tool asked the page for {:?}",
            request.action
        );
        let keyboard = request.action == AccessAction::Focus;
        let press = request.action == AccessAction::Click;
        if let Some(engine) = &self.engine {
            engine.forward_page_action(request);
        }
        if keyboard {
            self.set_focus(Focus::Page)
        } else if press {
            // A press by an assistive tool counts as a click on the page (rule PG1).
            self.page_clicked()
        } else {
            Task::none()
        }
    }

    /// Whether the page is given what an assistive tool asks of it. Under a message box it is
    /// given only what reading needs, the scrolling of a node into view (rule PM9).
    pub(super) fn page_takes(&self, action: AccessAction) -> bool {
        self.page_message.is_none() || action == AccessAction::ScrollIntoView
    }

    /// Does what an assistive tool asked for: pressing a button, putting the keyboard on a
    /// control, and, in the address field, putting in a new text or moving the caret.
    pub(super) fn access_action(&mut self, request: ActionRequest) -> Task<Message> {
        // While the question before closing is open, only its two answers take anything.
        if self.close_question.is_some() {
            let answer = access::close_answer_of(request.target_node)
                .filter(|_| request.target_tree == TreeId::ROOT);
            return match (request.action, answer) {
                (AccessAction::Click, Some(answer)) => self.answer_close_question(answer),
                (AccessAction::Focus, Some(answer)) => {
                    self.close_question = Some(answer);
                    Task::none()
                },
                _ => Task::none(),
            };
        }
        if request.target_tree != TreeId::ROOT {
            return self.page_action(request);
        }
        // What an item of a page of the window's own is asked: to be pressed, to take the
        // keyboard, or to open or close what it keeps (issue #2706).
        let for_item = matches!(
            request.action,
            AccessAction::Click |
                AccessAction::Focus |
                AccessAction::Expand |
                AccessAction::Collapse
        );
        if for_item &&
            self.settings.is_some() &&
            access::settings_item_of(request.target_node).is_some()
        {
            return self.settings_node_action(&request);
        }
        if for_item &&
            self.tabs.active().content == Content::Bookmarks &&
            access::bookmarks_item_of(request.target_node).is_some()
        {
            return self.bookmarks_node_action(&request);
        }
        if for_item &&
            self.tabs.active().content == Content::History &&
            access::history_item_of(request.target_node).is_some()
        {
            return self.history_node_action(&request);
        }
        // The menu button keeps a state, as the site button does, and the controls of the menu do
        // what a press does.
        if request.target_node == access::MENU_BUTTON &&
            matches!(
                request.action,
                AccessAction::Click | AccessAction::Expand | AccessAction::Collapse
            )
        {
            let open = self.menu_is_open();
            return match request.action {
                AccessAction::Expand if open => Task::none(),
                AccessAction::Collapse if !open => Task::none(),
                _ => {
                    note!("preck-shell: an assistive tool pressed the menu button");
                    self.toggle_menu(true)
                },
            };
        }
        if request.action == AccessAction::Click &&
            let Some(stop) = access::menu_stop_of(request.target_node)
        {
            note!("preck-shell: an assistive tool pressed {stop:?} of the menu");
            return self.menu_press(stop);
        }
        if request.action == AccessAction::Click &&
            let Some(stop) = access::group_menu_stop_of(request.target_node)
        {
            note!("preck-shell: an assistive tool pressed {stop:?} of the menu of a group");
            return self.group_menu_press(stop);
        }
        if request.action == AccessAction::SetValue &&
            access::group_menu_stop_of(request.target_node) ==
                Some(crate::group_menu::Stop::Name)
        {
            return match request.data {
                Some(ActionData::Value(value)) => self.group_named(&value),
                _ => Task::none(),
            };
        }
        if let Some(stop) = access::page_message_stop_of(request.target_node) {
            match (request.action, stop, &request.data) {
                (AccessAction::Click, crate::page_message::Stop::Accept, _) => {
                    return self.answer_shown_message(true);
                },
                (AccessAction::Click, crate::page_message::Stop::Cancel, _) => {
                    return self.answer_shown_message(false);
                },
                (AccessAction::Click, crate::page_message::Stop::Tick, _) => {
                    return self.message_ticked();
                },
                (AccessAction::Click, crate::page_message::Stop::Swatch(at), _) => {
                    return self.message_swatch(at);
                },
                (
                    AccessAction::SetValue,
                    crate::page_message::Stop::Field,
                    Some(ActionData::Value(value)),
                ) => return self.message_value_set(value),
                _ => {},
            }
        }
        // Before the menu of a tab, whose numbers have no upper end.
        if request.action == AccessAction::Click &&
            let Some(option) = access::select_option_of(request.target_node)
        {
            note!("preck-shell: an assistive tool pressed option {option} of a list");
            return self.select_press(option);
        }
        if request.action == AccessAction::Click &&
            let Some(stop) = access::tab_menu_stop_of(request.target_node)
        {
            note!("preck-shell: an assistive tool pressed {stop:?} of the menu of a tab");
            return self.tab_menu_press(stop);
        }
        match request.action {
            AccessAction::Click if request.target_node == access::SYSTEM_MENU => {
                self.chrome_message(ChromeMessage::Menu)
            },
            AccessAction::Click if access::window_button_of(request.target_node).is_some() => {
                access::window_button_of(request.target_node)
                    .map_or_else(Task::none, |button| self.window_button(button))
            },
            AccessAction::Click if request.target_node == access::STAR => {
                note!("preck-shell: an assistive tool pressed the star");
                self.bookmark_this_page()
            },
            AccessAction::Click if request.target_node == access::ENTER_LINE => {
                note!("preck-shell: an assistive tool pressed the Enter line");
                let opened = self.submit_address();
                Task::batch([opened, self.set_focus(Focus::Page)])
            },
            AccessAction::Click if access::suggestion_of(request.target_node).is_some() => {
                match access::suggestion_of(request.target_node) {
                    Some(index) => self.open_suggestion(index),
                    None => Task::none(),
                }
            },
            // The three answers and the label after a blocked request, as an assistive tool
            // presses them (section 12 of the specification).
            AccessAction::Click if access::answer_of(request.target_node).is_some() => {
                match access::answer_of(request.target_node) {
                    Some(answer) => {
                        note!("preck-shell: an assistive tool pressed the answer {answer:?}");
                        self.answer_question(answer)
                    },
                    None => Task::none(),
                }
            },
            AccessAction::Click if request.target_node == access::BLOCKED => {
                note!("preck-shell: an assistive tool pressed the label after a blocked request");
                self.blocked_press()
            },
            // The downloads button, and the buttons of its panel and of its page: what a press does
            // is what the pointer and the keyboard do (rules DL5 to DL8).
            AccessAction::Click | AccessAction::Expand | AccessAction::Collapse
                if request.target_node == access::DOWNLOADS_BUTTON =>
            {
                let open = self.downloads_open;
                match request.action {
                    AccessAction::Expand if open => Task::none(),
                    AccessAction::Collapse if !open => Task::none(),
                    _ => {
                        note!("preck-shell: an assistive tool pressed the downloads button");
                        self.handle(Message::DownloadsButton)
                    },
                }
            },
            // The three dots of a row of downloads keep a state: a request that the menu be as
            // it is already does nothing.
            AccessAction::Expand | AccessAction::Collapse
                if access::download_panel_stop_of(request.target_node).is_some() ||
                    (self.tabs.active().content == Content::Downloads &&
                        access::ours_button_of(request.target_node).is_some()) =>
            {
                let (screen, index, message) =
                    match access::download_panel_stop_of(request.target_node) {
                        Some(index) => (
                            self.downloads_bar().and_then(|bar| bar.panel),
                            index,
                            Message::DownloadsPanelPressed(index),
                        ),
                        None => {
                            let index =
                                access::ours_button_of(request.target_node).unwrap_or_default();
                            (
                                self.downloads_screen(),
                                index,
                                Message::DownloadsPagePressed(index),
                            )
                        },
                    };
                match screen.and_then(|screen| screen.press_of(index)) {
                    Some(crate::download_page::Press::More(id))
                        if (request.action == AccessAction::Expand) !=
                            (self.downloads_menu == Some(id)) =>
                    {
                        note!("preck-shell: an assistive tool pressed the menu of a download");
                        self.handle(message)
                    },
                    _ => Task::none(),
                }
            },
            AccessAction::Click
                if access::download_panel_stop_of(request.target_node).is_some() =>
            {
                let index = access::download_panel_stop_of(request.target_node).unwrap_or_default();
                note!(
                    "preck-shell: an assistive tool pressed button {index} of the downloads panel"
                );
                self.handle(Message::DownloadsPanelPressed(index))
            },
            AccessAction::Click
                if self.tabs.active().content == Content::Downloads &&
                    access::ours_button_of(request.target_node).is_some() =>
            {
                let index = access::ours_button_of(request.target_node).unwrap_or_default();
                note!(
                    "preck-shell: an assistive tool pressed button {index} of the downloads page"
                );
                self.handle(Message::DownloadsPagePressed(index))
            },
            AccessAction::Click if request.target_node == access::NOTIFICATION_CLOSE => {
                note!("preck-shell: an assistive tool pressed Close on a notification");
                self.close_notification()
            },
            AccessAction::Click if request.target_node == access::SITE_BUTTON => {
                note!("preck-shell: an assistive tool pressed the site button");
                self.toggle_site_panel()
            },
            // The button keeps a state (its panel is open or not), so UI Automation gives it
            // Expand and Collapse and no Invoke: a request that the panel be in the state it is
            // in already does nothing.
            AccessAction::Expand | AccessAction::Collapse
                if request.target_node == access::SITE_BUTTON =>
            {
                let wanted = request.action == AccessAction::Expand;
                if wanted == self.site.is_open() {
                    return Task::none();
                }
                note!(
                    "preck-shell: an assistive tool {} the site panel",
                    if wanted { "opened" } else { "closed" }
                );
                self.toggle_site_panel()
            },
            // A row of the list of what was blocked opens and closes its addresses the same way.
            AccessAction::Expand | AccessAction::Collapse
                if access::control_of(request.target_node).is_some() =>
            {
                let Some(control) = access::control_of(request.target_node) else {
                    return Task::none();
                };
                let wanted = request.action == AccessAction::Expand;
                if self.panel_row_expanded(control) == Some(wanted) {
                    return Task::none();
                }
                self.panel_press(control)
            },
            AccessAction::Click
                if self.site.is_open() && access::control_of(request.target_node).is_some() =>
            {
                let control = access::control_of(request.target_node);
                match control {
                    Some(control)
                        if self
                            .access_state()
                            .panel
                            .is_some_and(|panel| panel.controls().contains(&control)) =>
                    {
                        note!(
                            "preck-shell: an assistive tool pressed {:?} of the panel",
                            control.id()
                        );
                        self.panel_press(control)
                    },
                    _ => Task::none(),
                }
            },
            AccessAction::Click if access::line_button_of(request.target_node).is_some() => {
                let Some(index) = access::line_button_of(request.target_node) else {
                    return Task::none();
                };
                note!("preck-shell: an assistive tool pressed button {index} of the line");
                self.line_press(index)
            },
            // The controls of the report page. A choice of "What goes wrong?" is a node of its
            // own; every other control is a stop of the page, numbered as the keyboard numbers
            // them. Pressing one does what the keyboard and the pointer do.
            AccessAction::Click
                if self.tabs.active().content == Content::Report &&
                    access::report_radio_of(request.target_node).is_some() =>
            {
                let at = access::report_radio_of(request.target_node).unwrap_or_default();
                let kind = self.tabs.active().report.as_ref().map(ReportPage::kind);
                let problem = kind.and_then(|kind| Problem::of(kind).get(at).copied());
                match problem {
                    Some(problem) => {
                        note!("preck-shell: an assistive tool chose {problem:?} on the report");
                        self.handle(Message::ReportChoose(problem))
                    },
                    None => Task::none(),
                }
            },
            AccessAction::SetValue
                if self.tabs.active().content == Content::Report &&
                    access::ours_button_of(request.target_node)
                        .and_then(|index| self.report_stop_at(index)) ==
                        Some(ReportStop::Describe) =>
            {
                match request.data {
                    Some(ActionData::Value(value)) => {
                        note!(
                            "preck-shell: an assistive tool wrote {} characters in the report's \
                             description",
                            value.chars().count()
                        );
                        self.handle(Message::ReportDescribe(value.to_string()))
                    },
                    _ => Task::none(),
                }
            },
            AccessAction::Click | AccessAction::Expand | AccessAction::Collapse
                if self.tabs.active().content == Content::Report &&
                    access::ours_button_of(request.target_node).is_some() =>
            {
                let Some(index) = access::ours_button_of(request.target_node) else {
                    return Task::none();
                };
                if request.action != AccessAction::Click {
                    return Task::none();
                }
                note!("preck-shell: an assistive tool pressed stop {index} of the report");
                self.handle(Message::ReportPressed(index))
            },
            // The stops of the new tab page: a button is pressed, and a field of its form takes
            // what an assistive tool writes in it.
            AccessAction::Click | AccessAction::SetValue
                if matches!(self.tabs.active().content, Content::Start(_)) &&
                    self.ours().is_none() &&
                    access::ours_button_of(request.target_node).is_some() =>
            {
                let index = access::ours_button_of(request.target_node).unwrap_or_default();
                match (request.action, request.data) {
                    (AccessAction::Click, _) => {
                        note!("preck-shell: an assistive tool pressed stop {index} of the page");
                        self.activate(index)
                    },
                    (_, Some(ActionData::Value(value))) if self.in_search(Focus::Stop(index)) => {
                        self.type_search(value.to_string())
                    },
                    (_, Some(ActionData::Value(value))) => {
                        if let Some(field) = self.tile_controls().get(index).copied() {
                            self.write_in_tile_field(field, value.to_string());
                        }
                        Task::none()
                    },
                    _ => Task::none(),
                }
            },
            // "Customise this page" keeps a state: a request that it be as it is does nothing.
            AccessAction::Expand | AccessAction::Collapse
                if self.shows_new_tab() &&
                    access::ours_button_of(request.target_node).is_some_and(|index| {
                        self.page_stops().get(index) == Some(&crate::start_page::Stop::Customise)
                    }) =>
            {
                if (request.action == AccessAction::Expand) == self.customising() {
                    return Task::none();
                }
                self.toggle_customise()
            },
            // The buttons of a page of ours: "Details" and "More" keep a state, so that
            // UI Automation gives them Expand and Collapse as well as Invoke.
            AccessAction::Click | AccessAction::Expand | AccessAction::Collapse
                if access::ours_button_of(request.target_node).is_some() =>
            {
                let Some(index) = access::ours_button_of(request.target_node) else {
                    return Task::none();
                };
                let Some(screen) = self.ours() else {
                    return Task::none();
                };
                let toggle = screen
                    .buttons
                    .get(index)
                    .is_some_and(notice::Action::is_toggle);
                match request.action {
                    AccessAction::Click => {},
                    // A request that the page be in the state it is in already does nothing.
                    _ if !toggle || (request.action == AccessAction::Expand) == screen.open => {
                        return Task::none();
                    },
                    _ => {},
                }
                note!("preck-shell: an assistive tool pressed button {index} of the page");
                self.notice_press(index)
            },
            // A label folds or opens its group (rule GR13).
            AccessAction::Click | AccessAction::Expand | AccessAction::Collapse
                if access::group_of(request.target_node).is_some() =>
            {
                let Some(id) = access::group_of(request.target_node) else {
                    return Task::none();
                };
                // A request that the group be as it is already does nothing.
                match self.tabs.group(id) {
                    Some(group)
                        if request.action == AccessAction::Click ||
                            (request.action == AccessAction::Expand) == group.folded =>
                    {
                        note!("preck-shell: an assistive tool pressed a group of tabs");
                        self.toggle_group(id)
                    },
                    _ => Task::none(),
                }
            },
            AccessAction::Click
                if matches!(
                    access::focus_of(request.target_node, self.tabs.len()),
                    Some(Focus::Tab(_))
                ) =>
            {
                // A tab is chosen, as a screen reader's user chooses it (rule TB6).
                match access::focus_of(request.target_node, self.tabs.len()) {
                    Some(Focus::Tab(index)) => {
                        note!("preck-shell: an assistive tool chose tab {}", index + 1);
                        self.show_tab(index)
                    },
                    _ => Task::none(),
                }
            },
            AccessAction::Click if access::side_entry_of(request.target_node).is_some() => {
                match access::side_entry_of(request.target_node) {
                    Some(entry) if self.sidebar().is_some() => {
                        note!(
                            "preck-shell: an assistive tool pressed {:?} of the sidebar",
                            entry
                        );
                        self.press_side(entry)
                    },
                    _ => Task::none(),
                }
            },
            AccessAction::Click => match access::command_of(request.target_node) {
                Some(command) if self.access_state().enabled(command) => {
                    note!(
                        "preck-shell: an assistive tool pressed {:?}",
                        command.name()
                    );
                    self.run(command)
                },
                _ => Task::none(),
            },
            AccessAction::Focus => {
                let state = self.access_state();
                match access::focus_of(request.target_node, state.tabs.len()) {
                    // A control that Tab would skip (a disabled button) cannot be given the
                    // keyboard from outside either.
                    Some(focus)
                        if Focus::order(&state).contains(&focus) ||
                            (matches!(focus, Focus::Question(_)) &&
                                state.question.is_some()) =>
                    {
                        note!("preck-shell: an assistive tool moved the keyboard to {focus:?}");
                        self.set_focus(focus)
                    },
                    _ => Task::none(),
                }
            },
            AccessAction::SetValue if request.target_node == access::ADDRESS => {
                match request.data {
                    Some(ActionData::Value(value)) => self.set_address_from_outside(&value),
                    _ => Task::none(),
                }
            },
            AccessAction::SetTextSelection if request.target_node == access::ADDRESS => {
                match request.data {
                    Some(ActionData::SetTextSelection(selection)) => {
                        self.select_from_outside(selection)
                    },
                    _ => Task::none(),
                }
            },
            _ => Task::none(),
        }
    }
}
